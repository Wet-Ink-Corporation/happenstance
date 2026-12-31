// What one pull holds in memory (#566), measured as the growth of the wasm
// instance's own memory; src/pull_memory.rs says why that is the number.
//
// A pull asks its store for as many events as its limits allow and only then
// counts their bytes. Before #566 the Durable Object's store answered with every
// one, so a log of 1 MiB payloads was read into the isolate a hundred at a time
// to send four. No conformance rule can see that: the answer is the same.
//
// One object and one pull, because the memory never shrinks: a second pull in
// this isolate would measure nothing.
import { env } from "cloudflare:workers";
import { expect, it } from "vitest";

const MIB = 1024 * 1024;

// At the payload ceiling, so 96 MiB. Under the 1,024 events the wide mount
// allows a pull, so the count never stops the read and only the bytes can.
const EVENTS = 96;

// The store's page (8 MiB) and the event that crossed it, with room for what
// growing a vector doubles on the way. An isolate has 128 MB. Measured at
// 7.4 MiB, and at 94.6 MiB before the page had a bound. An under-count: reused
// memory and the encoded reply are not in it (src/pull_memory.rs).
const BOUND = 16 * MIB;

it("a pull over a log of large events holds a bounded page of it", async () => {
  const stub = env.CONFORMANCE.get(env.CONFORMANCE.idFromName("pull-memory"));
  const send = async (route: string) => {
    const response = await stub.fetch(`https://harness/pull-memory/${route}`);
    const body = await response.text();
    expect(response.status, body).toBe(200);
    return body;
  };
  await send(`seed?events=${EVENTS}`);
  const pulled = JSON.parse(await send("pull"));
  console.log(`one pull over ${EVENTS} MiB: ${JSON.stringify(pulled)}`);

  // The wide mount's 4 MiB, filled exactly: the page did not come back short.
  expect(pulled.events).toBe(4);
  expect(pulled.payload).toBe(4 * MIB);
  // It grew at all, or the instrument measured nothing.
  expect(pulled.grew).toBeGreaterThan(4 * MIB);
  expect(pulled.grew, JSON.stringify(pulled)).toBeLessThan(BOUND);
});
