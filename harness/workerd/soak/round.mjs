// One hourly round of the week-long run (#559): check the log, append, check it
// again. Everything outside it comes in as an argument, so test/soak.test.ts
// runs the same code against local workerd.
//
//   call(route, init)   sends one request; resolves { status, body }, or
//                       rejects when no answer came
//   ledger              the entries so far; `record` adds to it
//   record(entry)       must have written the entry down before it returns
//   clock.now(), clock.pause(ms)
import {
  Judge,
  ROWS_PER_APPEND,
  batchTag,
  fold,
  landedEvents,
  laneTag,
  laneTip,
  median,
  parseLine,
  payloads,
  shapeOf,
  targetAt,
  typeOf,
  worstRows,
} from "./ledger.mjs";

const READ_ATTEMPTS = 6;
const READ_PAUSE_MS = 10_000;

// The log disagrees with the ledger, or a guard answered wrongly.
class Failed extends Error {}
// The run has used what it was allowed.
class Spent extends Error {}

export async function runRound({ call, ledger, record, clock, terms, pace = 0 }) {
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
  if (elapsed >= terms.quietFromMs && elapsed < terms.quietToMs) {
    add({ kind: "quiet" });
    return "quiet";
  }
  const round = new Round({ call, ledger, add, clock, terms, pace });
  try {
    await round.run(elapsed);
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
  }
  if (elapsed >= terms.durationMs) {
    add({ kind: "stop", why: "finished" });
    return "finished";
  }
  return "running";
}

class Round {
  constructor({ call, ledger, add, clock, terms, pace }) {
    Object.assign(this, { call, ledger, add, clock, terms, pace });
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
    const before = this.state;
    const cold = await this.read("page?limit=1&backwards");
    const trip = await this.read("page?limit=1&backwards");
    await this.check();
    if (elapsed < this.terms.durationMs) {
      await this.grow(before, elapsed);
      await this.check();
    }
    const whole = await this.read("count");
    const lane = await this.read(`count?tag=${encodeURIComponent(laneTag(0))}`);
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

  // One request and how long it took. The metered answer, or a throw.
  async send(route, init) {
    const started = this.clock.now();
    const { status, body } = await this.call(`soak/${route}`, init);
    const ms = this.clock.now() - started;
    if (status !== 200) {
      throw new Error(`${route.split("?")[0]}: [${status}] ${body.slice(0, 200)}`);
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
        if (attempt === READ_ATTEMPTS) {
          throw error;
        }
        await this.clock.pause(READ_PAUSE_MS);
      }
    }
  }

  async page(query) {
    const { answer } = await this.read(`page?${query}`);
    return answer.split("\n").filter((line) => line !== "").map(parseLine);
  }

  // Reads the whole log and compares it with the ledger.
  async check() {
    const judge = new Judge(this.state);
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
  }

  async grow(before, elapsed) {
    const held = landedEvents(before);
    const want = Math.min(targetAt(elapsed, this.terms), held + this.terms.eventsPerRound);
    let batch = before.nextBatch;
    for (let landed = held; landed < want; landed = landedEvents(this.state)) {
      batch += await this.step(batch);
      if (this.pace > 0) {
        await this.clock.pause(this.pace);
      }
    }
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
    this.expect(
      seen === tip || this.inDoubt(events[0]),
      `lane ${lane} read ${seen} as its newest event, and ${tip} was acknowledged`,
    );
    return events;
  }

  // A guard at the newest event was refused. That is right only if an append
  // whose answer never came landed in between.
  async excuse(batch, lane, after) {
    const [newest] = await this.page(`limit=1&backwards&tag=${encodeURIComponent(laneTag(lane))}`);
    this.expect(
      newest !== undefined && newest.position !== after && this.inDoubt(newest),
      `batch ${batch} was refused behind a guard at ${after ?? "the start"}, with nothing after it`,
    );
  }

  inDoubt(event) {
    const tag = event?.tags.find((one) => one.startsWith("batch:"));
    const batch = this.state.batches.get(Number(tag?.slice("batch:".length)));
    return batch?.outcome === "unknown";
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
    this.add({ kind: "sent", batch, events, lane, guard });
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
      // Any failure is "in doubt": a reset can come after the commit.
      this.doubts += 1;
      this.add({ kind: "doubt", batch, what: error instanceof Error ? error.message : String(error) });
      return "unknown";
    }
    const { answer, rowsRead, rowsWritten, ms } = metered;
    if (answer === "full") {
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
