// The week-long run's own code (#559, soak/), before anything is deployed: a
// short week on local `workerd`, and the same week with one thing broken at a
// time. A check that cannot fail would make seven green days worthless, so
// every kind of problem the judge names has a case here that produces it.
import { env } from "cloudflare:workers";
import { evictDurableObject } from "cloudflare:test";
import { describe, expect, it } from "vitest";
// @ts-expect-error: plain JavaScript, run by node as it is.
import { DAY_MS, Judge, fold, landedEvents, laneTag, batchTag, payload, report, shapeOf, typeOf, TERMS as TERMS_AGREED } from "../soak/ledger.mjs";
// @ts-expect-error: as above.
import { runRound } from "../soak/round.mjs";

type Call = (route: string, init?: RequestInit) => Promise<{ status: number; body: string }>;
type Entry = Record<string, unknown> & { kind: string };

const START = Date.parse("2027-01-10T00:00:00Z");

const TERMS = {
  durationMs: 7 * DAY_MS,
  events: 1_500,
  maxRowsWritten: 10_000_000,
  eventsPerRound: 700,
  quietFromMs: 3 * DAY_MS,
  quietToMs: 3.5 * DAY_MS,
  lanes: 7,
  bigBatch: 60,
  // Smaller than the log, so a check reads several pages.
  page: 400,
};

function object(name: string) {
  return env.CONFORMANCE.get(env.CONFORMANCE.idFromName(`soak-${name}`));
}

async function week(name: string, days: number[], { broken = (call: Call) => call, terms = TERMS } = {}) {
  const stub = object(name);
  const direct: Call = async (route, init) => {
    const response = await stub.fetch(`https://harness/${route}`, init);
    return { status: response.status, body: await response.text() };
  };
  expect((await direct("soak/migrate", { method: "POST" })).status).toBe(200);
  const ledger: Entry[] = [{ kind: "start", at: new Date(START).toISOString() }];
  const call = broken(direct);
  const outcomes: string[] = [];
  for (const day of days) {
    const from = Date.now();
    const clock = {
      now: () => START + day * DAY_MS + (Date.now() - from),
      pause: async () => {},
    };
    outcomes.push(await runRound({ call, ledger, record: () => {}, clock, terms }));
    // A quiet or a stopped round sends nothing, so nothing is running.
    if (["running", "finished"].includes(outcomes.at(-1) ?? "")) await evictDurableObject(stub);
  }
  return { outcomes, state: fold(ledger), ledger };
}

// The query of an append, or null for any other request.
function appending(route: string) {
  return route.startsWith("soak/append?") ? new URLSearchParams(route.slice("soak/append?".length)) : null;
}

describe("a week on local workerd", () => {
  it("finishes, with every acknowledged event in the log once", async () => {
    const { outcomes, state } = await week("clean", [0.5, 2, 3.2, 4, 5, 7]);
    expect(state.failures).toEqual([]);
    expect(outcomes).toEqual(["running", "running", "quiet", "running", "running", "finished"]);
    expect(landedEvents(state)).toBeGreaterThanOrEqual(1_000);
    const kinds = [...state.batches.values()].map((batch: any) => `${batch.guard} ${batch.outcome}`);
    for (const kind of ["none landed", "tip landed", "stale refused", "race landed", "race refused"]) {
      expect(kinds, kind).toContain(kind);
    }
    const last = state.rounds.at(-1);
    expect(last.events).toBe(landedEvents(state));
    // Each round met an object that had been evicted.
    expect(state.rounds.every((round: any) => round.instances === 1)).toBe(true);
    // What the row limit is reckoned from.
    for (const round of state.rounds.slice(0, -1)) {
      expect(round.rowsPerEvent).toBeGreaterThan(5);
      expect(round.rowsPerEvent).toBeLessThanOrEqual(8);
    }
    expect(report(state)).toContain("- Problems: none");
    console.log(report(state));
  });

  it("is in doubt, and not wrong, when answers never arrive", async () => {
    let appends = 0;
    const { outcomes, state } = await week("doubt", [0.5, 2, 7], {
      broken: (call) => async (route, init) => {
        if (appending(route) === null) return call(route, init);
        appends += 1;
        // One lost on the way there, and one on the way back.
        if (appends % 11 === 0) throw new Error("the connection closed");
        const answer = await call(route, init);
        if (appends % 7 === 0) throw new Error("the connection closed");
        return answer;
      },
    });
    expect(state.failures).toEqual([]);
    expect(outcomes.at(-1)).toBe("finished");
    const doubt = [...state.batches.values()].filter((batch: any) => batch.outcome === "unknown");
    expect(doubt.length).toBeGreaterThan(5);
  });

  it("stops before it could write more rows than it may", async () => {
    const { outcomes, state } = await week("rows", [4, 5], { terms: { ...TERMS, maxRowsWritten: 4_000 } });
    expect(outcomes).toEqual(["the row limit", "the row limit"]);
    expect(state.rowsWritten).toBeLessThanOrEqual(4_000);
  });
});

describe("a broken week is caught", () => {
  const breaks: Record<string, { how: (call: Call) => Call; says: RegExp }> = {
    "an acknowledged append that never happened": {
      how: (call) => async (route, init) => {
        const query = appending(route);
        if (query?.get("tag") === undefined || !query.getAll("tag").includes(batchTag(8))) return call(route, init);
        const { answer, ...rest } = JSON.parse((await call("soak/page?limit=1&backwards")).body);
        const head = Number(answer.split("\t")[0]);
        return { status: 200, body: JSON.stringify({ ...rest, answer: `landed ${head + 1_000}` }) };
      },
      says: /lost: batch 8/,
    },
    "an append delivered twice": {
      how: (call) => async (route, init) => {
        const answer = await call(route, init);
        if (appending(route)?.getAll("tag").includes(batchTag(8))) await call(route, init);
        return answer;
      },
      says: /^duplicated: batch 8/,
    },
    "a guard that is ignored": {
      how: (call) => async (route, init) => {
        const query = appending(route);
        query?.delete("guard");
        return call(query === null ? route : `soak/append?${query}`, init);
      },
      says: /landed behind a guard|both landed behind one guard/,
    },
    "a guard that refuses everything": {
      how: (call) => async (route, init) => {
        const query = appending(route);
        query?.delete("after");
        return call(query === null ? route : `soak/append?${query}`, init);
      },
      says: /was refused behind a guard/,
    },
    "a read that misses the newest event": {
      how: (call) => async (route, init) => {
        const answer = await call(route, init);
        if (!route.includes("limit=2&backwards")) return answer;
        const metered = JSON.parse(answer.body);
        metered.answer = metered.answer.split("\n").slice(1).join("\n");
        return { ...answer, body: JSON.stringify(metered) };
      },
      says: /as its newest event/,
    },
  };
  for (const [name, { how, says }] of Object.entries(breaks)) {
    it(name, async () => {
      const { outcomes, state } = await week(`broken-${name.replaceAll(" ", "-")}`, [0.5, 1], { broken: how });
      expect(outcomes[0]).toBe("a check failed");
      // And it stays stopped.
      expect(outcomes[1]).toBe("a check failed");
      expect(state.failures.join("; ")).toMatch(says);
    });
  }
});

describe("the judge", () => {
  // Three batches, of 2, 1 and 2 events, at positions 1 to 5.
  const sent = [
    { batch: 1, events: 2, lane: 1, last: 2 },
    { batch: 2, events: 1, lane: 2, last: 3 },
    { batch: 3, events: 2, lane: 3, last: 5 },
  ];
  const ledger = (answer = (one: (typeof sent)[number]): Entry => ({ kind: "landed", batch: one.batch, last: one.last, rowsRead: 0, rowsWritten: 0 })) =>
    fold(sent.flatMap((one) => [{ kind: "sent", batch: one.batch, events: one.events, lane: one.lane, guard: "none" }, answer(one)]));
  const log = () =>
    sent.flatMap((one) =>
      Array.from({ length: one.events }, (_, index) => ({
        position: one.last - one.events + 1 + index,
        type: typeOf(one.batch),
        tags: [batchTag(one.batch), laneTag(one.lane)],
        data: payload(one.batch, index, one.events),
      })),
    );
  const judged = (events: ReturnType<typeof log>, state = ledger()) => {
    const judge = new Judge(state);
    events.forEach((event) => judge.see(event));
    return judge.finish().join("; ");
  };

  it("accepts the log it was told about", () => {
    expect(judged(log())).toBe("");
  });

  it.each([
    ["a missing batch", (events: any[]) => events.filter((event) => event.position !== 3), /^lost: batch 2/],
    ["a missing event", (events: any[]) => events.filter((event) => event.position !== 5), /^torn: batch 3 has 1 of its 2/],
    ["a repeated batch", (events: any[]) => [...events, { ...events[2], position: 6 }], /^duplicated: batch 2/],
    ["an event out of order", (events: any[]) => [events[1], events[0], ...events.slice(2)], /reordered: position 1/],
    ["a changed payload", (events: any[]) => events.map((event, at) => (at === 0 ? { ...event, data: `${event.data} ` } : event)), /^altered: position 1/],
    ["a changed tag", (events: any[]) => events.map((event, at) => (at === 2 ? { ...event, tags: [event.tags[0], laneTag(9)] } : event)), /^altered: position 3/],
    ["an event nobody sent", (events: any[]) => [...events, { position: 6, type: "Opened", tags: ["batch:9"], data: "" }], /^foreign: position 6/],
    ["a batch somewhere else", (events: any[]) => events.map((event) => (event.position > 3 ? { ...event, position: event.position + 1 } : event)), /^moved: batch 3/],
  ])("names %s", (_, damage, says) => {
    expect(judged(damage(log()))).toMatch(says);
  });

  it("names a refused batch that is in the log", () => {
    const state = ledger((one) => one.batch === 2
      ? { kind: "refused", batch: 2, rowsRead: 0, rowsWritten: 0 }
      : { kind: "landed", batch: one.batch, last: one.last, rowsRead: 0, rowsWritten: 0 });
    expect(judged(log(), state)).toMatch(/^admitted: batch 2/);
  });

  it("accepts a batch in doubt whether it is there or not", () => {
    const state = ledger((one) => one.batch === 2
      ? { kind: "doubt", batch: 2 }
      : { kind: "landed", batch: one.batch, last: one.last, rowsRead: 0, rowsWritten: 0 });
    expect(judged(log(), state)).toBe("");
    expect(judged(log().filter((event) => event.position !== 3), state)).toBe("");
  });

  it("plans a week inside the row limit", () => {
    let events = 0;
    let rows = 0;
    for (let batch = 1; events < 300_000; batch += 1) {
      const shape = shapeOf(batch, TERMS_AGREED);
      events += shape.events;
      rows += shape.events * 8 + 16;
    }
    expect(rows).toBeLessThan(3_000_000);
  });
});
