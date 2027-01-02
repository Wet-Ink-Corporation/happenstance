// One `it()` per projection rule (#453, src/projection.rs), each against its own
// Durable Object, through `CloudflareProjectionStore`'s published constructor
// over the object's real state, so each commit is one real `transactionSync`.
//
// The names come from the harness itself (`/projection-rules`), which expands the
// testkit's enumeration, so this file names no rule and cannot drop one. Every
// rule must answer `ran`, but for the two PS-12 gates on a batch that can be read,
// which this adapter's cannot: they are named, so a third skip is red.
//
// Then the cases beside the family (src/projection/cases.rs).
import { env } from "cloudflare:workers";
import { evictDurableObject } from "cloudflare:test";
import { describe, expect, it } from "vitest";

function object(name: string) {
  return env.CONFORMANCE.get(env.CONFORMANCE.idFromName(name));
}

const SKIPPED = ["batch_reads_reflect_pending_writes", "rebuild_is_chunk_size_invariant"];

const listing = await object("projection-rules").fetch("https://harness/projection-rules");
const rules = (await listing.text()).split("\n").filter((name) => name.length > 0);

describe("projection conformance under workerd", () => {
  it("enumerates the family", () => {
    // 20 rules and the declension check today; a floor, so the commit that adds a
    // rule stays green.
    expect(rules.length).toBeGreaterThanOrEqual(21);
    expect(rules).toContain("commit_is_atomic_with_the_read_model");
  });

  for (const rule of rules) {
    it(rule, async () => {
      const response = await object(`projection-${rule}`).fetch(
        `https://harness/projection-rule/${rule}`,
      );
      const body = await response.text();
      expect(response.status, body).toBe(200);
      if (SKIPPED.includes(rule)) {
        expect(body).toContain("fixture declines `ProjectionProbe::READS_THROUGH_BATCH`");
      } else {
        expect(body, "the rule runs; it is not skipped").toBe("ran");
      }
    });
  }

  it("names a rule it does not know", async () => {
    const response = await object("projection-unknown").fetch(
      "https://harness/projection-rule/no_such_rule",
    );
    expect(response.status).toBe(404);
    expect(await response.text()).toBe("no such rule");
  });
});

async function run(stub: ReturnType<typeof object>, name: string) {
  const response = await stub.fetch(`https://harness/projection-case/${name}`);
  return {
    status: response.status,
    body: await response.text(),
    instance: response.headers.get("x-incarnation"),
  };
}

describe("the cases beside the projection family, under workerd", () => {
  for (const name of ["with-the-append", "wrong-arity", "large-positions"]) {
    it(name, async () => {
      const { status, body } = await run(object(`projection-case-${name}`), name);
      expect(status, body).toBe(200);
      expect(body).toBe("holds");
    });
  }

  it("a commit is read back by a new instance of the object", async () => {
    const stub = object("projection-case-evicted");
    const before = await run(stub, "seed");
    expect(before.status, before.body).toBe(200);
    expect(before.instance).toMatch(/^[0-9a-f]{16}$/);

    await evictDurableObject(stub);

    const after = await run(stub, "survived");
    expect(after.status, after.body).toBe(200);
    expect(after.instance).toMatch(/^[0-9a-f]{16}$/);
    expect(after.instance, "a new instance answered").not.toBe(before.instance);
  });

  it("the read-back can fail: an object nobody seeded holds nothing", async () => {
    const { status, body } = await run(object("projection-case-unseeded"), "survived");
    expect(status, body).toBe(422);
    expect(body).toContain("after an eviction the object holds");
  });

  it("names a case it does not know", async () => {
    const { status } = await run(object("projection-case-unknown"), "no-such-case");
    expect(status).toBe(404);
  });
});

// A store on a Durable Object never waits, and the runner goes on until the log
// ends, so a replay is one turn of the event loop and every other request queues
// behind it (#806). The guide tells a projection to sleep in `apply` now and then.
// This shows that it has to, and that it is enough. Which request finishes first
// says whether the save got a turn; no clock is read.
describe("a save sent during a replay, under workerd", () => {
  const EVENTS = 5_000;

  // One stub for a test's requests, because only a stub's own keep their order.
  function replaying(name: string) {
    const stub = object(`replay-${name}`);
    return async (route: string, status = 200) => {
      const response = await stub.fetch(`https://harness/replay/${route}`);
      const text = await response.text();
      expect(response.status, text).toBe(status);
      return text;
    };
  }

  it.each([
    { pause: "", first: "replay" },
    { pause: "&pause_every=500", first: "save" },
  ])("the $first finishes first with '$pause'", async ({ pause, first }) => {
    const replay = replaying(first);
    await replay(`seed?events=${EVENTS}`);
    const order: string[] = [];
    const [applied] = await Promise.all([
      replay(`run?chunk=500${pause}`).then((text) => {
        order.push("replay");
        return text;
      }),
      replay("save").then(() => order.push("save")),
    ]);
    expect(order[0]).toBe(first);

    // The run reads the log as it was when it began. The next one has the save.
    expect(applied).toBe(`${EVENTS}`);
    expect(await replay("total")).toBe(`${EVENTS}`);
    expect(await replay(`run?chunk=500${pause}`)).toBe("1");
    expect(await replay("total")).toBe(`${EVENTS + 1}`);
  });

  // The guide's other half: a pause also lets in a second run. Without one the
  // second starts where the first ended, and with the guide's flag (`alone`) it is
  // turned away.
  it.each([
    { pause: "", total: EVENTS, second: "0" },
    { pause: "&pause_every=500", total: 2 * EVENTS, second: `${EVENTS}` },
    { pause: "&pause_every=500&alone", total: EVENTS, second: "busy" },
  ])("two runs at once with '$pause' count to $total", async ({ pause, total, second }) => {
    const replay = replaying(`twice-${pause}`);
    await replay(`seed?events=${EVENTS}`);
    const answers = await Promise.all([1, 2].map(() => replay(`run?chunk=500${pause}`)));
    expect(answers.sort()).toEqual([`${EVENTS}`, second].sort());
    expect(await replay("total")).toBe(`${total}`);
    expect(await replay(`run?chunk=500${pause}`), "the turn ended").toBe("0");
  });

  // And a reset. It lands in the first pause, before the 500th event, when four
  // commits of 100 are done: their rows are gone for good, and the next run finds
  // nothing to do.
  it.each([
    { alone: "", reset: "reset", total: EVENTS - 400 },
    { alone: "&alone", reset: "busy", total: EVENTS },
  ])("a reset during a paused run with '$alone' leaves $total", async ({ alone, reset, total }) => {
    const replay = replaying(`reset-${alone}`);
    await replay(`seed?events=${EVENTS}`);
    const run = `run?chunk=100&pause_every=500${alone}`;
    const [applied, answer] = await Promise.all([replay(run), replay(`reset?${alone}`)]);
    expect(applied).toBe(`${EVENTS}`);
    expect(answer).toBe(reset);
    expect(await replay(run)).toBe("0");
    expect(await replay("total")).toBe(`${total}`);
  });

  it("a run that fails keeps its commits and ends its turn", async () => {
    const replay = replaying("failing");
    await replay(`seed?events=${EVENTS}`);
    const run = "run?chunk=500&pause_every=500&alone";
    expect(await replay(`${run}&fail_at=3200`, 500)).toContain("position");
    expect(await replay("total")).toBe("3000");
    expect(await replay(run)).toBe(`${EVENTS - 3000}`);
    expect(await replay("total")).toBe(`${EVENTS}`);
  });
});
