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
  for (const name of [
    "with-the-append",
    "wrong-arity",
    "large-positions",
    "save-and-project",
    "read-in-transaction",
  ]) {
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
