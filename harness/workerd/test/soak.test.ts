// The week-long run's own code (#559, soak/), before anything is deployed: a
// short week on local `workerd`, and the same week with one thing broken at a
// time. A check that cannot fail would make seven green days worthless, so
// every kind of problem the judge names has a case here that produces it.
import { env } from "cloudflare:workers";
import { evictDurableObject } from "cloudflare:test";
import { describe, expect, it } from "vitest";
// @ts-expect-error: plain JavaScript, run by node as it is.
import { DAY_MS, Judge, deployDue, fold, landedEvents, laneTag, batchTag, payload, report, shapeOf, typeOf, TERMS as TERMS_AGREED } from "../soak/ledger.mjs";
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
  deployEveryMs: DAY_MS / 2,
  // Nothing is deployed here, so nothing is reset.
  least: { events: 1_500, rounds: 4, deployments: 0, resets: 0 },
  mostInDoubt: 0.5,
  mostInDoubtOfAKind: 0.75,
};

function object(name: string) {
  return env.CONFORMANCE.get(env.CONFORMANCE.idFromName(`soak-${name}`));
}

async function week(name: string, days: number[], { broken = (call: Call) => call, terms = TERMS, awaitReset = 0, between = (_ledger: Entry[], _day: number) => {} } = {}) {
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
    outcomes.push(await runRound({ call, ledger, record: () => {}, clock, terms, awaitReset }));
    between(ledger, day);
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
    const { outcomes, state } = await week("clean", [0.5, 2, 3.2, 4, 5, 6.8, 7]);
    expect(state.failures).toEqual([]);
    expect(outcomes).toEqual(["running", "running", "quiet", "running", "running", "running", "finished"]);
    expect(landedEvents(state)).toBe(1_500);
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
    const { outcomes, state } = await week("doubt", [0.5, 2, 4, 5, 6.8, 7], {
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
    const doubt = [...state.batches.values()].filter((batch: any) => batch.doubted);
    expect(doubt.length).toBeGreaterThan(5);
    // Those that were read back are in the log from then on, and both occur.
    expect(doubt.map((batch: any) => batch.outcome)).toContain("observed");
    expect(doubt.map((batch: any) => batch.outcome)).toContain("unknown");
  });

  it.each(["first", "second"])("takes over a round whose ledger was lost, when the %s of each race wins", async (winner) => {
    let lost: Entry[] = [];
    const { outcomes, state } = await week(`lost-${winner}`, [0.5, 2, 4, 5, 6.8, 7], {
      broken: (call) => async (route, init) => {
        // The first half of a race, by its number, and the other one overtakes it.
        const batch = Number(appending(route)?.getAll("tag").find((tag) => tag.startsWith("batch:"))?.slice(6));
        if (winner === "second" && batch % 8 === 5) await new Promise((resolve) => setTimeout(resolve, 50));
        return call(route, init);
      },
      between: (ledger, day) => {
        // What the workflow stores before a round is all that is left of it.
        if (day === 0.5) ledger.push({ kind: "begin" });
        if (day === 2) lost = ledger.splice(ledger.findLastIndex((entry) => entry.kind === "begin") + 1);
        ledger.push({ kind: "begin" });
      },
    });
    expect(lost.some((entry) => entry.kind === "landed")).toBe(true);
    expect(state.failures).toEqual([]);
    expect(outcomes.at(-1)).toBe("finished");
    const races = lost.filter((entry) => entry.kind === "landed" && shapeOf(entry.batch, TERMS).guard === "race");
    expect(races.length).toBeGreaterThan(0);
    expect(races.every((entry) => Number(entry.batch) % 8 === (winner === "first" ? 5 : 6))).toBe(true);
    const adopted = [...state.batches.values()].filter((batch: any) => batch.adopted).map((batch: any) => batch.batch);
    expect(adopted).toEqual(lost.filter((entry) => entry.kind === "landed").map((entry) => entry.batch));
    expect(report(state)).toContain(`could not be checked: ${adopted.length}`);
  });

  it("is inconclusive when the object refuses every batch of one size", async () => {
    const { outcomes, state } = await week("big", [0.5, 2, 4, 5, 6.8, 7], {
      broken: (call) => async (route, init) =>
        appending(route) !== null && String(init?.body).includes(`"events":${TERMS.bigBatch},`)
          ? { status: 500, body: "SQLITE_TOOBIG" }
          : call(route, init),
    });
    expect(outcomes.at(-1)).toBe("inconclusive");
    expect(state.shortfalls).toEqual([expect.stringMatching(/^appends of 60 events: (\d+) of \1 had no answer/)]);
  });

  it("waits for the new instance in a round that is deployed over, and not for ever", async () => {
    let reads = 0;
    const { outcomes, state } = await week("reset", [1, 2], {
      awaitReset: 300_000,
      broken: (call) => async (route, init) => {
        const answer = await call(route, init);
        if (route !== "soak/page?limit=1&backwards") return answer;
        reads += 1;
        // Two reads open each round, so this is the eighth of the first wait.
        return reads < 10 ? answer : { ...answer, body: JSON.stringify({ ...JSON.parse(answer.body), instance: "new" }) };
      },
    });
    expect(outcomes).toEqual(["running", "running"]);
    expect(reads).toBe(12);
    expect(state.rounds.map((round: any) => round.instances)).toEqual([2, 2]);
    reads = -1_000;
    await week("no-reset", [1], {
      awaitReset: 300_000,
      broken: (call) => async (route, init) => {
        if (route === "soak/page?limit=1&backwards") reads += 1;
        return call(route, init);
      },
    });
    expect(reads).toBe(-1_000 + 2 + 60);
  });

  it("is inconclusive when nothing was tried", async () => {
    const { outcomes, state } = await week("idle", [7]);
    expect(outcomes).toEqual(["inconclusive"]);
    expect(state.shortfalls.join("; ")).toMatch(/events in the log: 0.*rounds: 1.*longest idle time/);
    expect(report(state)).toContain("Too little was tried");
  });

  it("is not finished by an object that refuses every append", async () => {
    const { outcomes, state } = await week("refusing", [1, 2], {
      broken: (call) => async (route, init) => (appending(route) === null ? call(route, init) : { status: 500, body: "no" }),
    });
    expect(outcomes).toEqual(["a check failed", "a check failed"]);
    expect(state.failures.join("; ")).toMatch(/appends in a row had no good answer, and reads work/);
    expect(state.batches.size).toBeLessThan(15);
  });

  it("is out of reach, and not wrong, when nothing answers", async () => {
    const away = week("away", [1], { broken: () => async () => ({ status: 403, body: "no" }) });
    await expect(away).rejects.toThrow(/\[403\]/);
  });

  it("stops before it could write more rows than it may", async () => {
    const { outcomes, state } = await week("rows", [4, 5], { terms: { ...TERMS, maxRowsWritten: 4_000 } });
    expect(outcomes).toEqual(["the row limit", "the row limit"]);
    expect(state.rowsWritten).toBeLessThanOrEqual(4_000);
    // It looked at the log once more before it stopped.
    expect(state.failures).toEqual([]);
  });
});

describe("a broken week is caught", () => {
  const breaks: Record<string, { how: (call: Call) => Call; says: RegExp; days?: number[] }> = {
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
      // Long enough for a lane to be used twice.
      days: [1, 2],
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
      days: [1, 2],
    },
    "a count that misses an event": {
      how: (call) => async (route, init) => {
        const answer = await call(route, init);
        if (!route.startsWith("soak/count?tag=")) return answer;
        const metered = JSON.parse(answer.body);
        return { ...answer, body: JSON.stringify({ ...metered, answer: String(Number(metered.answer) - 1) }) };
      },
      says: /^miscounted/,
    },
    "a request the harness cannot read": {
      how: (call) => async (route, init) => call(appending(route) === null ? route : route.replace("type=", "typo="), init),
      says: /^append: \[400\]/,
    },
  };
  for (const [name, { how, says, days = [0.5, 1] }] of Object.entries(breaks)) {
    it(name, async () => {
      const { outcomes, state } = await week(`broken-${name.replaceAll(" ", "-")}`, days, { broken: how });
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
    const judge = new Judge(state, TERMS);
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

  it("misses a batch in doubt once it has been read back", () => {
    const answers = sent.map((one): Entry => one.batch === 2
      ? { kind: "observed", batch: 2, last: 3 }
      : { kind: "landed", batch: one.batch, last: one.last, rowsRead: 0, rowsWritten: 0 });
    const state = ledger((one) => answers[one.batch - 1]!);
    expect(judged(log(), state)).toBe("");
    expect(judged(log().filter((event) => event.position !== 3), state)).toMatch(/^lost: batch 2 was read back at 3/);
  });

  // Two events of one lane, the second behind a guard and never answered.
  it.each([
    ["race", 0, /^unguarded: batch 2 is at 2/],
    ["stale", 0, /^unguarded: batch 2 is at 2/],
    ["tip", 1, /^$/],
  ])("looks behind the guard of an unanswered %s", (guard, after, says) => {
    const state = fold([
      { kind: "sent", batch: 1, events: 1, lane: 1, guard: "none", after: null },
      { kind: "landed", batch: 1, last: 1, rowsRead: 0, rowsWritten: 0 },
      { kind: "sent", batch: 2, events: 1, lane: 1, guard, after: after === 0 ? null : after },
      { kind: "doubt", batch: 2 },
    ]);
    const events = [1, 2].map((batch) => ({ position: batch, type: typeOf(batch), tags: [batchTag(batch), laneTag(1)], data: payload(batch, 0, 1) }));
    expect(judged(events, state)).toMatch(says);
  });

  it("takes from a lost round only what that round would have sent", () => {
    const state = () => fold([{ kind: "begin" }, { kind: "begin" }]);
    const event = (batch: number, events: number) => ({
      position: 1, type: typeOf(batch), tags: [batchTag(batch), laneTag(batch % TERMS.lanes)], data: payload(batch, 0, events),
    });
    expect(shapeOf(1, TERMS).events).toBe(1);
    expect(judged([event(1, 1)], state())).toBe("");
    expect(judged([event(1, 2)], state())).toMatch(/^foreign/);
    expect(judged([{ ...event(1, 1), type: "Opened" }], state())).toMatch(/^altered/);
    expect(judged([event(2, 5)], state())).toMatch(/^torn: batch 2 has 1 of its 5/);
    const two = (first: number, second: number) => [
      ...Array.from({ length: 5 }, (_, index) => ({ ...event(first, 5), position: 1 + index, data: payload(first, index, 5) })),
      ...Array.from({ length: 5 }, (_, index) => ({ ...event(second, 5), position: 6 + index, data: payload(second, index, 5) })),
    ].map((one) => ({ ...one, tags: [one.tags[0]!, laneTag(5)] }));
    expect(judged(two(5, 6), state())).toMatch(/^unguarded: batch 6, from a lost round/);
    const stale = { ...event(3, 1), position: 9, tags: [batchTag(3), laneTag(3)] };
    expect(judged([stale], state())).toBe("");
    const filled = fold([
      { kind: "sent", batch: 2, events: 5, lane: 3, guard: "none", after: null },
      { kind: "landed", batch: 2, last: 5, rowsRead: 0, rowsWritten: 0 },
      { kind: "begin" }, { kind: "begin" },
    ]);
    const five = Array.from({ length: 5 }, (_, index) => ({ position: 1 + index, type: typeOf(2), tags: [batchTag(2), laneTag(3)], data: payload(2, index, 5) }));
    expect(judged([...five, stale], filled)).toMatch(/^unguarded: batch 3, from a lost round/);
    // A round that ended has told the ledger everything.
    expect(judged([event(1, 1)], fold([{ kind: "begin" }, { kind: "end" }, { kind: "begin" }]))).toMatch(/^foreign/);
  });

  it("plans a week inside the row limit, with every size of batch", () => {
    let events = 0;
    let rows = 0;
    const sizes = new Set<number>();
    // As round.mjs steps: a race uses two numbers and lands one of them.
    for (let batch = 1; events < 300_000; ) {
      const shape = shapeOf(batch, TERMS_AGREED);
      const race = shape.guard === "race";
      sizes.add(shape.events);
      events += shape.guard === "stale" ? 0 : shape.events;
      rows += (shape.events * 8 + 16) * (race ? 2 : 1);
      batch += race ? 2 : 1;
    }
    expect(rows).toBeLessThan(3_000_000);
    expect([...sizes].sort((a, b) => a - b)).toEqual([1, 5, 20, 100, 1_000]);
  });

  it("is due a deployment twice a day, but not in the quiet hours or after the last append", () => {
    const at = (days: number) => new Date(START + days * DAY_MS).toISOString();
    const due = (days: number, ...more: Entry[]) =>
      deployDue(fold([{ kind: "start", at: at(0) }, ...more]), START + days * DAY_MS, TERMS);
    expect(due(0.25)).toBe(false);
    expect(due(0.5)).toBe(true);
    expect(due(0.75, { kind: "deploy", ok: true, at: at(0.5) })).toBe(false);
    expect(due(0.75, { kind: "deploy", ok: false, at: at(0.5) })).toBe(true);
    expect(due(3.2)).toBe(false);
    expect(due(3.6)).toBe(true);
    expect(due(6.8)).toBe(false);
    expect(due(1, { kind: "stop", why: "finished", at: at(0.9) })).toBe(false);
  });
});
