// An append inside the caller's own `transactionSync`
// (#555, src/append_in_transaction.rs), on the real primitive.
//
// The rule appends inside a transaction that then fails, and requires the
// events to be gone and the store usable. It runs twice: over
// `CloudflareEventStore::append_sync`, which it must accept, and over the
// wrong bridge an async port invites, which it must reject for the reason it
// names. The second is what shows the first can fail.
import { env } from "cloudflare:workers";
import { describe, expect, it } from "vitest";

async function run(subject: string) {
  const stub = env.CONFORMANCE.get(env.CONFORMANCE.idFromName(`append-in-transaction-${subject}`));
  const response = await stub.fetch(`https://harness/append-in-transaction/${subject}`);
  return { status: response.status, body: await response.text() };
}

describe("an append inside the caller's transaction under local workerd", () => {
  it("append_sync: a later error removes the events and leaves the store usable", async () => {
    const { status, body } = await run("append-sync");
    expect(status, body).toBe(200);
    expect(body).toBe("holds");
  });

  it("a spawned append writes outside the transaction, and is rejected", async () => {
    const { status, body } = await run("spawned-append");
    expect(status, body).toBe(422);
    // The 26 events survived a rollback that took the application's row with it.
    expect(body).toContain("after a rollback the object holds Held { events: 52, tags: 52, balance: 7 }");
  });

  it("names a subject it does not know", async () => {
    const { status, body } = await run("no-such-subject");
    expect(status).toBe(404);
    expect(body).toContain("no-such-subject");
  });
});
