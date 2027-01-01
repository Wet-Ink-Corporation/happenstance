// What the week-long run (#559) wrote, what was acknowledged, and whether the
// object's log agrees. No I/O here: run.mjs reads and writes the ledger file,
// and test/soak.test.ts drives all of this without a deployment.
//
// The ledger is lines of JSON, only ever added to. A batch is recorded as
// `sent` BEFORE its request leaves, so a runner that dies between the two
// leaves a batch in doubt and never a batch nobody knows about.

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
  lanes: 50,
  // What one batch in every fifty holds.
  bigBatch: 1_000,
  page: 5_000,
};

// The most rows an append writes for one event with two tags, which
// test/write-cost.test.ts holds, and a little for the call itself. Charged for
// a batch whose answer never came.
export const ROWS_PER_EVENT = 8;
export const ROWS_PER_APPEND = 16;

export const worstRows = (events) => events * ROWS_PER_EVENT + ROWS_PER_APPEND;

// How many events each batch in turn holds.
const SIZES = [1, 1, 5, 1, 20, 1, 100, 1];

// What each batch in turn is guarded by. `tip`: nothing in its lane since the
// newest event just read, so it must land. `stale`: nothing since the one
// before that, so it must be refused. `race`: two appends sent together behind
// one tip, so exactly one lands.
const GUARDS = ["none", "tip", "none", "stale", "tip", "race", "none", "tip"];

export function shapeOf(batch, terms) {
  const guard = GUARDS[batch % GUARDS.length];
  const size = batch % 50 === 8 ? terms.bigBatch : SIZES[batch % SIZES.length];
  return { guard, lane: batch % terms.lanes, events: size };
}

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
  };
  for (const entry of entries) {
    switch (entry.kind) {
      case "start":
        state.start = entry;
        break;
      case "sent":
        state.batches.set(entry.batch, { ...entry, outcome: "unknown", last: null });
        state.nextBatch = Math.max(state.nextBatch, entry.batch + 1);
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
      // `doubt`, `quiet` and `unavailable` are for a reader, not for the fold.
      default:
        break;
    }
  }
  return state;
}

// Acknowledged events. Batches in doubt are not counted.
export function landedEvents(state) {
  let events = 0;
  for (const batch of state.batches.values()) {
    if (batch.outcome === "landed") {
      events += batch.events;
    }
  }
  return events;
}

// The newest position acknowledged in `lane`, or null.
export function laneTip(state, lane) {
  let tip = null;
  for (const batch of state.batches.values()) {
    if (batch.lane === lane && batch.outcome === "landed" && (tip === null || batch.last > tip)) {
      tip = batch.last;
    }
  }
  return tip;
}

// How many events the log should hold by `elapsedMs`: a straight line that gets
// there a quarter of a day early, so that the last rounds only read.
export function targetAt(elapsedMs, terms) {
  const growing = terms.durationMs - DAY_MS / 4;
  return Math.min(terms.events, Math.ceil((terms.events * elapsedMs) / growing));
}

const MAX_PROBLEMS = 20;

// Compares the whole log with the ledger, one event at a time and in log order.
// `see` each event, then `finish`, which answers what is wrong, or [].
export class Judge {
  constructor(state) {
    this.state = state;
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
    const sent = this.state.batches.get(batch);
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
      this.seen.add(batch);
      this.open = { batch, next: 0, last: 0 };
    }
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

  // The batch being read has no more events.
  close() {
    if (this.open === null) {
      return;
    }
    const { batch, next, last } = this.open;
    const sent = this.state.batches.get(batch);
    if (next !== sent.events) {
      this.problem(`torn: batch ${batch} has ${next} of its ${sent.events} events`);
    } else if (sent.outcome === "landed" && sent.last !== last) {
      this.problem(`moved: batch ${batch} ended at ${last}, and was acknowledged at ${sent.last}`);
    }
    this.open = null;
  }

  finish() {
    this.close();
    let previous = 0;
    for (const sent of this.state.batches.values()) {
      if (sent.outcome !== "landed") {
        continue;
      }
      if (!this.seen.has(sent.batch)) {
        this.problem(`lost: batch ${sent.batch} was acknowledged at ${sent.last} and is not in the log`);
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
  const doubt = [...state.batches.values()].filter((batch) => batch.outcome === "unknown").length;
  const refused = [...state.batches.values()].filter((batch) => batch.outcome === "refused").length;
  const instances = state.rounds.reduce((sum, round) => sum + round.instances, 0);
  const lines = [
    "# A week on one deployed Durable Object (#559)",
    "",
    `- Started: ${state.start?.at ?? "not started"}`,
    `- Candidate: ${state.start?.candidate ?? ""}, harness at ${state.start?.harness ?? ""}`,
    `- Stopped: ${state.stop === null ? "still running" : `${state.stop.at}, ${state.stop.why}`}`,
    `- Events acknowledged: ${landedEvents(state)}`,
    `- Appends refused by their guard, as they should be: ${refused}`,
    `- Appends whose answer never came: ${doubt}`,
    `- Instances of the object seen, added up over the rounds: ${instances}`,
    `- Rows written: ${state.rowsWritten}. Rows read: ${state.rowsRead}`,
    `- Problems: ${state.failures.length === 0 ? "none" : ""}`,
    ...state.failures.map((what) => `  - ${what}`),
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
