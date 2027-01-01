// One hourly round of the week-long run (#559): check the log, append, check it
// again. Everything outside it comes in as an argument, so test/soak.test.ts
// runs the same code against local workerd.
//
//   call(route, init)   sends one request; resolves { status, body }, or
//                       rejects when no answer came
//   ledger              the entries so far; `record` adds to it
//   record(entry)       must have written the entry down before it returns
//   clock.now(), clock.pause(ms)
//   pace                how long to wait between two appends, in ms
//   awaitReset          how long to wait, after the appends, for another instance
//                       of the object to answer, in ms: for a round that somebody
//                       deploys over
import {
  Judge,
  ROWS_PER_APPEND,
  batchTag,
  fold,
  isQuiet,
  landedEvents,
  laneTag,
  laneTip,
  median,
  parseLine,
  payloads,
  shapeOf,
  shortfalls,
  targetAt,
  typeOf,
  worstRows,
} from "./ledger.mjs";

const READ_ATTEMPTS = 6;
const READ_PAUSE_MS = 10_000;
// After an append with no answer, so that a struggling object is not pressed.
const DOUBT_PAUSE_MS = 10_000;
const RESET_PAUSE_MS = 5_000;
// So many of those in a row, while a read still works, and the object is
// refusing appends rather than being out of reach.
const MOST_DOUBTS_IN_A_ROW = 10;

// The log disagrees with the ledger, or a guard answered wrongly.
class Failed extends Error {}
// The run has used what it was allowed.
class Spent extends Error {}

export async function runRound({ call, ledger, record, clock, terms, pace = 0, awaitReset = 0 }) {
  const add = (entry) => {
    const dated = { ...entry, at: new Date(clock.now()).toISOString() };
    record(dated);
    ledger.push(dated);
  };
  const state = fold(ledger);
  if (state.start === null || state.stop !== null) {
    return state.stop?.why ?? "not started";
  }
  const elapsed = clock.now() - Date.parse(state.start.at);
  try {
    if (isQuiet(elapsed, terms)) {
      add({ kind: "quiet" });
      return "quiet";
    }
    const round = new Round({ call, ledger, add, clock, terms, pace, awaitReset });
    await round.run(elapsed);
    if (elapsed < terms.durationMs) {
      return "running";
    }
    const short = shortfalls(fold(ledger), terms);
    short.forEach((what) => add({ kind: "shortfall", what }));
    const why = short.length === 0 ? "finished" : "inconclusive";
    add({ kind: "stop", why });
    return why;
  } catch (error) {
    if (error instanceof Failed) {
      add({ kind: "failure", what: error.message });
      add({ kind: "stop", why: "a check failed" });
      return "a check failed";
    }
    if (error instanceof Spent) {
      add({ kind: "stop", why: error.message });
      return error.message;
    }
    // The object could not be reached. Nothing is known to be wrong with it, so
    // the next round tries again.
    add({ kind: "unavailable", what: error instanceof Error ? error.message : String(error) });
    throw error;
  } finally {
    add({ kind: "end" });
  }
}

const batchOf = (event) => Number(event?.tags.find((one) => one.startsWith("batch:"))?.slice("batch:".length));

class Round {
  constructor({ call, ledger, add, clock, terms, pace, awaitReset }) {
    Object.assign(this, { call, ledger, add, clock, terms, pace, awaitReset });
    this.instances = new Set();
    this.checkRowsRead = 0;
    this.databaseSize = 0;
    this.appendMs = [];
    this.guardedMs = [];
  }

  get state() {
    return fold(this.ledger);
  }

  async run(elapsed) {
    const cold = await this.read("page?limit=1&backwards");
    const trip = await this.read("page?limit=1&backwards");
    const growing = elapsed < this.terms.durationMs;
    if (growing) {
      await this.check();
    }
    // After the check, which may have adopted batches from a lost round.
    const before = this.state;
    if (growing) {
      try {
        await this.grow(before, elapsed);
        for (let waited = 0; this.instances.size < 2 && waited < this.awaitReset; waited += RESET_PAUSE_MS) {
          await this.clock.pause(RESET_PAUSE_MS);
          await this.read("page?limit=1&backwards");
        }
      } catch (error) {
        // The run ends here, so this is the last look at what it wrote.
        if (error instanceof Spent) {
          await this.check();
        }
        throw error;
      }
    }
    const { whole, lane } = await this.counted();
    const after = this.state;
    const grown = landedEvents(after) - landedEvents(before);
    const written = [...after.batches.values()]
      .filter((batch) => batch.batch >= before.nextBatch && batch.outcome === "landed");
    this.add({
      kind: "round",
      round: before.rounds.length + 1,
      events: Number(whole.answer),
      coldMs: cold.ms,
      tripMs: trip.ms,
      appendMs: median(this.appendMs),
      guardedMs: median(this.guardedMs),
      readMs: whole.ms,
      laneMs: lane.ms,
      // Only when every batch was answered: a batch in doubt is charged at its
      // worst case, which would read as a measurement.
      rowsPerEvent:
        grown > 0 && this.doubts === 0 ? (after.rowsWritten - before.rowsWritten) / grown : null,
      appends: written.length,
      instances: this.instances.size,
      checkRowsRead: this.checkRowsRead,
      databaseSize: this.databaseSize,
    });
  }

  doubts = 0;
  doubtsInARow = 0;
  readable = false;

  // One request and how long it took. The metered answer, or a throw.
  async send(route, init) {
    const started = this.clock.now();
    const { status, body } = await this.call(`soak/${route}`, init);
    const ms = this.clock.now() - started;
    if (status !== 200) {
      const what = `${route.split("?")[0]}: [${status}] ${body.slice(0, 200)}`;
      // Only the harness itself answers 400, and only to a request it cannot
      // read. Anything else can come from in front of it while it is replaced.
      throw status === 400 ? new Failed(what) : new Error(what);
    }
    const metered = JSON.parse(body);
    this.instances.add(metered.instance);
    this.databaseSize = metered.databaseSize;
    return { ...metered, ms };
  }

  // A read changes nothing, so it is tried again until the object answers.
  async read(route) {
    for (let attempt = 1; ; attempt += 1) {
      try {
        const metered = await this.send(route, { method: "GET" });
        this.checkRowsRead += metered.rowsRead;
        return metered;
      } catch (error) {
        if (attempt === READ_ATTEMPTS || error instanceof Failed) {
          throw error;
        }
        this.add({ kind: "retry", what: error instanceof Error ? error.message : String(error) });
        await this.clock.pause(READ_PAUSE_MS);
      }
    }
  }

  async page(query) {
    const { answer } = await this.read(`page?${query}`);
    return answer.split("\n").filter((line) => line !== "").map(parseLine);
  }

  // Reads the whole log and compares it with the ledger. What it finds of the
  // batches in doubt goes into the ledger, so that they may not vanish later.
  async check() {
    const state = this.state;
    const judge = new Judge(state, this.terms);
    let after = "";
    for (;;) {
      const events = await this.page(`limit=${this.terms.page}${after}`);
      events.forEach((event) => judge.see(event));
      if (events.length < this.terms.page) {
        break;
      }
      after = `&after=${events[events.length - 1].position}`;
    }
    const problems = judge.finish();
    if (problems.length > 0) {
      throw new Failed(problems.join("; "));
    }
    for (const { batch, events, lane, guard, last, adopted } of judge.observed) {
      this.add(adopted ? { kind: "adopted", batch, events, lane, guard, last } : { kind: "observed", batch, last });
    }
    if (state.lostFrom !== null) {
      this.add({ kind: "reconciled" });
    }
    return judge;
  }

  // Checks the log, and then that a count of all of it and of one lane, each in
  // one read, agree with the pages. Twice at most: an append in doubt may land
  // between the two.
  async counted() {
    for (let attempt = 1; ; attempt += 1) {
      const judge = await this.check();
      const whole = await this.read("count");
      const lane = await this.read(`count?tag=${encodeURIComponent(laneTag(0))}`);
      const pages = `${judge.events} and ${judge.lanes.get(0)?.events ?? 0}`;
      const counts = `${whole.answer} and ${lane.answer}`;
      if (pages === counts) {
        return { whole, lane };
      }
      this.expect(attempt < 2, `miscounted: the log and lane 0 hold ${pages} events, and a count answered ${counts}`);
    }
  }

  async grow(before, elapsed) {
    const held = landedEvents(before);
    const want = Math.min(targetAt(elapsed, this.terms), held + this.terms.eventsPerRound);
    let batch = before.nextBatch;
    for (let landed = held; landed < want; landed = landedEvents(this.state)) {
      const doubts = this.doubts;
      batch += await this.step(batch);
      if (this.doubts > doubts) {
        await this.doubted();
      }
      if (this.pace > 0) {
        await this.clock.pause(this.pace);
      }
    }
  }

  async doubted() {
    if (this.doubtsInARow >= MOST_DOUBTS_IN_A_ROW) {
      this.expect(!this.readable, `${this.doubtsInARow} appends in a row had no good answer, and reads work`);
      // Throws if the object is out of reach. If it is not, it has just come
      // back or it refuses appends, and the next one tells which.
      await this.read("page?limit=1&backwards");
      this.readable = true;
    }
    await this.clock.pause(DOUBT_PAUSE_MS);
  }

  // Sends batch `batch`, and its rival when it is a race. Answers how many
  // batch numbers it used.
  async step(batch) {
    const shape = shapeOf(batch, this.terms);
    // Never past what the owner agreed to, even by the rest of a batch.
    shape.events = Math.min(shape.events, this.terms.events - landedEvents(this.state));
    if (shape.guard === "none") {
      const outcome = await this.append({ ...shape, batch });
      this.expect(outcome !== "refused", `batch ${batch} had no guard, and was refused`);
      return 1;
    }
    const newest = await this.newest(shape.lane);
    if (shape.guard === "stale") {
      const older = newest[1]?.position;
      const outcome = await this.append({ ...shape, batch, after: older, guard: older === undefined ? "none" : "stale" });
      this.expect(
        older === undefined || outcome !== "landed",
        `batch ${batch} landed behind a guard at ${older}, with ${newest[0]?.position} after it`,
      );
      return 1;
    }
    const after = newest[0]?.position;
    if (shape.guard === "tip") {
      const outcome = await this.append({ ...shape, batch, after });
      if (outcome === "refused") {
        await this.excuse(batch, shape.lane, after);
      }
      return 1;
    }
    const outcomes = await Promise.all(
      [batch, batch + 1].map((one) => this.append({ ...shape, batch: one, after })),
    );
    const landed = outcomes.filter((outcome) => outcome === "landed").length;
    this.expect(landed < 2, `batches ${batch} and ${batch + 1} both landed behind one guard`);
    if (outcomes.every((outcome) => outcome === "refused")) {
      await this.excuse(batch, shape.lane, after);
    }
    return 2;
  }

  // The two newest events of a lane, newest first, once the newest is one the
  // ledger knows: an acknowledged event this read does not show is a stale read.
  async newest(lane) {
    const events = await this.page(`limit=2&backwards&tag=${encodeURIComponent(laneTag(lane))}`);
    const tip = laneTip(this.state, lane);
    const seen = events[0]?.position ?? null;
    if (seen !== tip) {
      this.expect(
        seen > (tip ?? 0) && this.inDoubt(events[0]),
        `lane ${lane} read ${seen} as its newest event, and ${tip} was acknowledged`,
      );
      this.observe(events[0]);
    }
    return events;
  }

  // A guard at the newest event was refused. That is right only if an append
  // whose answer never came landed in between.
  async excuse(batch, lane, after) {
    const [newest] = await this.page(`limit=1&backwards&tag=${encodeURIComponent(laneTag(lane))}`);
    this.expect(
      newest !== undefined && newest.position > (after ?? 0) && this.inDoubt(newest),
      `batch ${batch} was refused behind a guard at ${after ?? "the start"}, with nothing after it`,
    );
    this.observe(newest);
  }

  inDoubt(event) {
    return this.state.batches.get(batchOf(event))?.outcome === "unknown";
  }

  // A batch in doubt is in the log: `event`, the newest of its lane, ends it.
  observe(event) {
    this.add({ kind: "observed", batch: batchOf(event), last: event.position });
  }

  expect(held, what) {
    if (!held) {
      throw new Failed(what);
    }
  }

  // "landed", "refused", or "unknown" when no answer came.
  async append({ batch, events, lane, guard, after }) {
    if (this.state.rowsWritten + worstRows(events) + ROWS_PER_APPEND > this.terms.maxRowsWritten) {
      throw new Spent("the row limit");
    }
    this.add({ kind: "sent", batch, events, lane, guard, after: after ?? null });
    const query = new URLSearchParams([["type", typeOf(batch)], ["tag", laneTag(lane)], ["tag", batchTag(batch)]]);
    if (guard !== "none") {
      query.append("guard", laneTag(lane));
      if (after !== undefined) {
        query.append("after", String(after));
      }
    }
    let metered;
    try {
      metered = await this.send(`append?${query}`, { method: "POST", body: payloads(batch, events) });
    } catch (error) {
      if (error instanceof Failed) {
        throw error;
      }
      // Any other failure is "in doubt": a reset can come after the commit.
      this.doubts += 1;
      this.doubtsInARow += 1;
      this.add({ kind: "doubt", batch, what: error instanceof Error ? error.message : String(error) });
      return "unknown";
    }
    this.doubtsInARow = 0;
    this.readable = false;
    const { answer, rowsRead, rowsWritten, ms } = metered;
    if (answer === "full") {
      this.add({ kind: "refused", batch, rowsRead, rowsWritten });
      throw new Spent("the object's own ceiling");
    }
    if (events === 1) {
      (guard === "none" ? this.appendMs : this.guardedMs).push(ms);
    }
    if (answer === "violated") {
      this.add({ kind: "refused", batch, rowsRead, rowsWritten });
      return "refused";
    }
    const last = Number(/^landed (\d+)$/.exec(answer)?.[1]);
    this.expect(Number.isSafeInteger(last), `batch ${batch} was answered "${answer}"`);
    this.add({ kind: "landed", batch, last, rowsRead, rowsWritten });
    return "landed";
  }
}
