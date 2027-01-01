// What the week-long run (#559) wrote, what was acknowledged, and whether the
// object's log agrees. No I/O here: run.mjs reads and writes the ledger file,
// and test/soak.test.ts drives all of this without a deployment.
//
// The ledger is lines of JSON, only ever added to. A batch is recorded as
// `sent` BEFORE its request leaves, so a round that dies between the two leaves
// a batch in doubt. The ledger itself can be lost with the runner, so a round
// also `begin`s, and the workflow stores that before anything is sent. A begin
// with no `end` tells the next round that batches it never heard of may be in
// the log, and from which number on.

export const DAY_MS = 24 * 60 * 60 * 1000;

// The terms the owner agreed (#559, ADR-0133). A test passes smaller ones.
export const TERMS = {
  durationMs: 7 * DAY_MS,
  events: 300_000,
  // The run stops for good before it could pass this.
  maxRowsWritten: 10_000_000,
  // The most one round appends, so a round that follows a gap catches up over
  // several hours instead of in one burst.
  eventsPerRound: 12_000,
  // Twelve hours with no request at all, in the fourth day.
  quietFromMs: 3 * DAY_MS,
  quietToMs: 3.5 * DAY_MS,
  // How long after one deployment of the same code the next one is due.
  deployEveryMs: DAY_MS / 2,
  lanes: 50,
  // What one batch in every forty holds.
  bigBatch: 1_000,
  page: 5_000,
  // What a week has to have done before it may be called finished. With less,
  // no problem was found because too little was tried, and it is inconclusive.
  least: {
    events: 285_000,
    rounds: 80,
    // Over the running object, not counting the first.
    deployments: 8,
    // Rounds that met two instances of the object: it was reset under them.
    resets: 8,
  },
  // The largest share of appends whose answer may be missing.
  mostInDoubt: 0.05,
  // The same for each size of batch and each kind of guard by itself: an object
  // that refuses only the big ones stays under the share of all.
  mostInDoubtOfAKind: 0.2,
};

// The most rows an append writes for one event with two tags, which
// test/write-cost.test.ts holds, and a little for the call itself. Charged for
// a batch whose answer never came.
export const ROWS_PER_EVENT = 8;
export const ROWS_PER_APPEND = 16;

export const worstRows = (events) => events * ROWS_PER_EVENT + ROWS_PER_APPEND;

// The guard and the number of events of each batch in turn. `tip`: nothing in its
// lane since the newest event just read, so it must land. `stale`: nothing since
// the one before that, so it must be refused. `race`: sent together with the
// `rival` after it, the same size and in the same lane behind the same tip, so
// at most one of the two lands.
const PLAN = [
  { guard: "none", events: 100 },
  { guard: "tip", events: 1 },
  { guard: "none", events: 5 },
  { guard: "stale", events: 1 },
  { guard: "tip", events: 20 },
  { guard: "race", events: 5 },
  { guard: "rival" },
  { guard: "tip", events: 1 },
];

const planned = (batch) => PLAN[batch % PLAN.length];

// Everything about a batch but its guard's position follows from its number.
export function shapeOf(batch, terms) {
  const { guard, events } = planned(batch);
  if (guard === "rival") {
    return shapeOf(batch - 1, terms);
  }
  return { guard, lane: batch % terms.lanes, events: batch % 40 === 12 ? terms.bigBatch : events };
}

// The number to use after `batch`. A race uses up its rival's with its own.
const following = (batch) => batch + (planned(batch + 1).guard === "rival" ? 2 : 1);

// The other number of the race that `batch` is half of.
const rivalOf = (batch) => (planned(batch).guard === "rival" ? batch - 1 : batch + 1);

export const laneTag = (lane) => `lane:${lane}`;
export const batchTag = (batch) => `batch:${batch}`;
export const typeOf = (batch) => (batch % 2 === 0 ? "Opened" : "Closed");

// Event `index` of `batch`, whole: the log is compared with this text, so a
// payload that was cut short or swapped for another shows.
export function payload(batch, index, events) {
  const filler = `${batch}.${index};`.repeat(20).slice(0, 80);
  return JSON.stringify({ batch, index, events, filler });
}

export function payloads(batch, events) {
  return Array.from({ length: events }, (_, index) => payload(batch, index, events)).join("\n");
}

// One line of `/soak/page`.
export function parseLine(line) {
  const [position, type, tags, ...data] = line.split("\t");
  return { position: Number(position), type, tags: tags.split(","), data: data.join("\t") };
}

// Everything the ledger says, in one pass.
export function fold(entries) {
  const state = {
    start: null,
    stop: null,
    batches: new Map(),
    nextBatch: 1,
    rowsWritten: 0,
    rowsRead: 0,
    rounds: [],
    failures: [],
    shortfalls: [],
    deployments: [],
    retries: 0,
    deleted: false,
    // The first batch number of a round that began and has not ended.
    begun: null,
    // The first batch number that a lost round may have sent, or null.
    lostFrom: null,
  };
  for (const entry of entries) {
    switch (entry.kind) {
      case "start":
        state.start = entry;
        break;
      case "sent":
        state.batches.set(entry.batch, { ...entry, outcome: "unknown", last: null, doubted: false });
        state.nextBatch = Math.max(state.nextBatch, following(entry.batch));
        state.rowsWritten += worstRows(entry.events);
        break;
      case "landed":
      case "refused": {
        const sent = state.batches.get(entry.batch);
        if (sent === undefined) {
          throw new Error(`the ledger answers batch ${entry.batch}, which it never sent`);
        }
        sent.outcome = entry.kind;
        sent.last = entry.last ?? null;
        // The real figure in place of the worst case `sent` charged.
        state.rowsWritten += entry.rowsWritten - worstRows(sent.events);
        state.rowsRead += entry.rowsRead;
        break;
      }
      case "doubt":
        state.batches.get(entry.batch).doubted = true;
        break;
      // A batch in doubt that a read returned. It is in the log from then on.
      case "observed": {
        const sent = state.batches.get(entry.batch);
        sent.outcome = "observed";
        sent.last = entry.last;
        break;
      }
      // A batch in the log that only a lost ledger knew about.
      case "adopted":
        state.batches.set(entry.batch, { ...entry, outcome: "observed", adopted: true, doubted: false });
        state.nextBatch = Math.max(state.nextBatch, following(entry.batch));
        state.rowsWritten += worstRows(entry.events);
        break;
      case "begin":
        // The one before this never ended.
        if (state.begun !== null) {
          state.lostFrom = Math.min(state.lostFrom ?? state.begun, state.begun);
        }
        state.begun = state.nextBatch;
        break;
      case "end":
        state.begun = null;
        break;
      // Everything a lost round left in the log has been adopted.
      case "reconciled":
        state.lostFrom = null;
        break;
      case "deploy":
        state.deployments.push(entry);
        break;
      case "retry":
        state.retries += 1;
        break;
      case "deleted":
        state.deleted = true;
        break;
      case "shortfall":
        state.shortfalls.push(entry.what);
        break;
      case "round":
        state.rounds.push(entry);
        state.rowsRead += entry.checkRowsRead;
        break;
      case "failure":
        state.failures.push(entry.what);
        break;
      case "stop":
        state.stop = entry;
        break;
      // `quiet` and `unavailable` are for a reader, not for the fold.
      default:
        break;
    }
  }
  return state;
}

// Whether `batch` is known to be in the log: it was acknowledged, or read back.
const isIn = (batch) => batch.outcome === "landed" || batch.outcome === "observed";

// Events known to be in the log. Batches still in doubt are not counted.
export function landedEvents(state) {
  let events = 0;
  for (const batch of state.batches.values()) {
    if (isIn(batch)) {
      events += batch.events;
    }
  }
  return events;
}

// The newest position known in `lane`, or null.
export function laneTip(state, lane) {
  let tip = null;
  for (const batch of state.batches.values()) {
    if (batch.lane === lane && isIn(batch) && (tip === null || batch.last > tip)) {
      tip = batch.last;
    }
  }
  return tip;
}

// How many events the log should hold by `elapsedMs`: a straight line that gets
// there a quarter of a day early, so that the last rounds only read.
export function targetAt(elapsedMs, terms) {
  return Math.min(terms.events, Math.ceil((terms.events * elapsedMs) / growingMs(terms)));
}

const growingMs = (terms) => terms.durationMs - DAY_MS / 4;

export const isQuiet = (elapsedMs, terms) => elapsedMs >= terms.quietFromMs && elapsedMs < terms.quietToMs;

// Whether the next round should deploy the same code again. Not in the quiet
// hours, nor once the log has stopped growing: it is meant to land under a
// write. By the clock and not by the round, since GitHub drops some rounds.
export function deployDue(state, now, terms) {
  if (state.start === null || state.stop !== null) {
    return false;
  }
  const elapsed = now - Date.parse(state.start.at);
  const last = state.deployments.filter((one) => one.ok).at(-1) ?? state.start;
  // Half an hour early, so that a late round does not push it back by one.
  const due = now - Date.parse(last.at) >= terms.deployEveryMs - DAY_MS / 48;
  return due && !isQuiet(elapsed, terms) && elapsed < growingMs(terms);
}

// What the week did too little of to be called finished, or [].
export function shortfalls(state, terms) {
  const { least } = terms;
  const appends = [...state.batches.values()];
  const doubted = appends.filter((batch) => batch.doubted).length;
  const ats = state.rounds.map((round) => Date.parse(round.at));
  const idle = Math.max(0, ...ats.slice(1).map((at, index) => at - ats[index]));
  const short = [];
  const want = (what, got, least) => {
    if (!(got >= least)) {
      short.push(`${what}: ${got}, and a finished week has ${least}`);
    }
  };
  want("events in the log", landedEvents(state), least.events);
  want("rounds", state.rounds.length, least.rounds);
  want("deployments over the running object", state.deployments.filter((one) => one.ok).length, least.deployments);
  want("rounds in which the object was reset", state.rounds.filter((round) => round.instances > 1).length, least.resets);
  want("longest idle time, in ms", idle, (terms.quietToMs - terms.quietFromMs) * 0.9);
  if (doubted > appends.length * terms.mostInDoubt) {
    short.push(`appends with no answer: ${doubted} of ${appends.length}, and a finished week has at most ${terms.mostInDoubt * 100}%`);
  }
  const kinds = [
    ...new Set([...PLAN.flatMap(({ events }) => events ?? []), terms.bigBatch]),
  ].map((events) => [`appends of ${events} events`, (batch) => batch.events === events]);
  for (const guard of ["none", "tip", "stale", "race"]) {
    kinds.push([`appends with the guard "${guard}"`, (batch) => batch.guard === guard]);
  }
  for (const [what, belongs] of kinds) {
    const all = appends.filter(belongs);
    const silent = all.filter((batch) => batch.doubted).length;
    if (all.length === 0 || silent > all.length * terms.mostInDoubtOfAKind) {
      short.push(`${what}: ${silent} of ${all.length} had no answer, and a finished week has some and at most ${terms.mostInDoubtOfAKind * 100}%`);
    }
  }
  return short;
}

const MAX_PROBLEMS = 20;

// Compares the whole log with the ledger, one event at a time and in log order.
// `see` each event, then `finish`, which answers what is wrong, or [].
export class Judge {
  constructor(state, terms) {
    this.state = state;
    this.terms = terms;
    // Batches in the log that were in doubt, and those only a lost ledger knew,
    // each with its last position.
    this.observed = [];
    this.adopted = new Map();
    // The newest position and the number of events seen in each lane.
    this.lanes = new Map();
    this.problems = [];
    this.position = 0;
    this.seen = new Set();
    this.open = null;
    this.events = 0;
  }

  problem(text) {
    if (this.problems.length < MAX_PROBLEMS) {
      this.problems.push(text);
    }
  }

  see(event) {
    this.events += 1;
    if (!(event.position > this.position)) {
      this.problem(`reordered: position ${event.position} came after ${this.position}`);
    }
    this.position = event.position;

    const tag = event.tags.find((one) => one.startsWith("batch:"));
    const batch = Number(tag?.slice("batch:".length));
    const sent = this.sent(batch) ?? this.adopt(batch, event);
    if (sent === undefined) {
      this.problem(`foreign: position ${event.position} holds an event no batch sent`);
      return;
    }
    // A batch that is whole and goes on is that batch a second time.
    if (this.open === null || this.open.batch !== batch || this.open.next === sent.events) {
      this.close();
      if (this.seen.has(batch)) {
        this.problem(`duplicated: batch ${batch} is in the log again at ${event.position}`);
      }
      if (sent.outcome === "refused") {
        this.problem(`admitted: batch ${batch} was refused, and is at ${event.position}`);
      }
      // An append that got past its guard without an answer shows only here.
      const { last: newest = 0, events: before = 0 } = this.lanes.get(sent.lane) ?? {};
      // Where the guard stood was lost with the ledger of an adopted batch. What
      // can still be told: a stale one is always refused once its lane holds two
      // events, and of a race only one may land.
      if (
        sent.adopted &&
        ((sent.guard === "stale" && before >= 2) || (sent.guard === "race" && this.seen.has(rivalOf(batch))))
      ) {
        this.problem(`unguarded: batch ${batch}, from a lost round, is at ${event.position} and should have been refused`);
      }
      if (sent.guard !== "none" && !sent.adopted && newest > (sent.after ?? 0)) {
        this.problem(
          `unguarded: batch ${batch} is at ${event.position} behind a guard at ${sent.after ?? "the start"}, with ${newest} between them`,
        );
      }
      this.seen.add(batch);
      this.open = { batch, next: 0, last: 0 };
    }
    const lane = this.lanes.get(sent.lane) ?? { last: 0, events: 0 };
    this.lanes.set(sent.lane, { last: event.position, events: lane.events + 1 });
    const index = this.open.next;
    const tags = [batchTag(batch), laneTag(sent.lane)];
    if (
      event.data !== payload(batch, index, sent.events) ||
      event.type !== typeOf(batch) ||
      event.tags.length !== tags.length ||
      !tags.every((one) => event.tags.includes(one))
    ) {
      this.problem(`altered: position ${event.position} is not event ${index} of batch ${batch}`);
    }
    this.open.next += 1;
    this.open.last = event.position;
  }

  sent(batch) {
    return this.state.batches.get(batch) ?? this.adopted.get(batch);
  }

  // A batch the ledger never heard of is right only if a lost round may have
  // sent it, and it has the size that round would have given it. Everything
  // else about it is then checked as for any other batch.
  adopt(batch, event) {
    if (this.state.lostFrom === null || !(batch >= this.state.lostFrom)) {
      return undefined;
    }
    const shape = shapeOf(batch, this.terms);
    const size = /"events":(\d+),/.exec(event.data)?.[1];
    const events = Number(size);
    // The last batch of a run is cut to what the run may still append.
    const cut = events > 0 && events < shape.events && this.events - 1 + events >= this.terms.events;
    if (events !== shape.events && !cut) {
      return undefined;
    }
    const sent = { ...shape, batch, events, outcome: "unknown", adopted: true };
    this.adopted.set(batch, sent);
    return sent;
  }

  // The batch being read has no more events.
  close() {
    if (this.open === null) {
      return;
    }
    const { batch, next, last } = this.open;
    const sent = this.sent(batch);
    if (next !== sent.events) {
      this.problem(`torn: batch ${batch} has ${next} of its ${sent.events} events`);
    } else if (isIn(sent) && sent.last !== last) {
      this.problem(`moved: batch ${batch} ended at ${last}, and was known at ${sent.last}`);
    } else if (sent.outcome === "unknown") {
      this.observed.push({ ...sent, last });
    }
    this.open = null;
  }

  finish() {
    this.close();
    let previous = 0;
    for (const sent of this.state.batches.values()) {
      if (!isIn(sent)) {
        continue;
      }
      if (!this.seen.has(sent.batch)) {
        const how = sent.outcome === "landed" ? "acknowledged" : "read back";
        this.problem(`lost: batch ${sent.batch} was ${how} at ${sent.last} and is not in the log`);
      }
      // One in doubt may have landed long after it was sent.
      if (sent.outcome !== "landed") {
        continue;
      }
      // The runner waits for each answer, so acknowledgements move forwards.
      if (sent.last <= previous) {
        this.problem(`reordered: batch ${sent.batch} was acknowledged at ${sent.last}, after ${previous}`);
      }
      previous = sent.last;
    }
    return this.problems;
  }
}

export function median(values) {
  if (values.length === 0) {
    return null;
  }
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.floor(sorted.length / 2)];
}

// The results, as the page a person commits.
export function report(state) {
  const ms = (value) => (value === null || value === undefined ? "" : value.toFixed(0));
  const count = (held) => [...state.batches.values()].filter(held).length;
  const doubt = count((batch) => batch.doubted);
  const found = count((batch) => batch.doubted && isIn(batch));
  const deployed = state.deployments.filter((one) => one.ok).length;
  const lines = [
    "# A week on one deployed Durable Object (#559)",
    "",
    `- Started: ${state.start?.at ?? "not started"}`,
    `- Candidate: ${state.start?.candidate ?? ""}, harness at ${state.start?.harness ?? ""}`,
    `- Stopped: ${state.stop === null ? "still running" : `${state.stop.at}, ${state.stop.why}`}`,
    `- Events in the log: ${landedEvents(state)}`,
    `- Appends refused by their guard, as they should be: ${count((batch) => batch.outcome === "refused")}`,
    `- Appends whose answer never came: ${doubt}, of which ${found} are in the log`,
    `- Batches taken over from a round whose ledger was lost, where a guard at the newest event could not be checked: ${count((batch) => batch.adopted)}`,
    `- Rounds: ${state.rounds.length}. Reads that had to be tried again: ${state.retries}`,
    `- Deployments over the running object: ${deployed}, and ${state.deployments.length - deployed} that failed`,
    `- Rounds in which the object was reset: ${state.rounds.filter((round) => round.instances > 1).length}`,
    `- Rows written: ${state.rowsWritten}. Rows read: ${state.rowsRead}`,
    `- Problems: ${state.failures.length === 0 ? "none" : ""}`,
    ...state.failures.map((what) => `  - ${what}`),
    ...(state.shortfalls.length === 0 ? [] : ["- Too little was tried to conclude anything:"]),
    ...state.shortfalls.map((what) => `  - ${what}`),
    "",
    "Times are from a GitHub runner, in ms, and include the round trip, which the first column gives.",
    "",
    "| Round | At | Round trip | First request | Events held | Append, one event | Guarded append, one event | Whole read | One lane | Rows written by an event | Size, MB |",
    "|---|---|---|---|---|---|---|---|---|---|---|",
    ...state.rounds.map(
      (round) =>
        `| ${round.round} | ${round.at} | ${ms(round.tripMs)} | ${ms(round.coldMs)} | ${round.events} | ${ms(round.appendMs)} | ${ms(round.guardedMs)} | ${ms(round.readMs)} | ${ms(round.laneMs)} | ${round.rowsPerEvent === null ? "" : round.rowsPerEvent.toFixed(2)} | ${(round.databaseSize / 1e6).toFixed(1)} |`,
    ),
  ];
  return `${lines.join("\n")}\n`;
}
