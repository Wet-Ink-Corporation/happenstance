// What an event costs on disk (#564): the object's own `databaseSize` after
// 25,600 events of 100 bytes and two tags, written through the adapter.
//
// `experiments/durable-object-footprint` splits the same log by table and says
// what each saving would cost. The bound here is loose on purpose: it is there
// to notice a new index or a column on every row, not a page more or less.
import { env } from "cloudflare:workers";
import { expect, it } from "vitest";

const BATCHES = 25;
const EVENTS = 1_024;

it("stores an event of 100 bytes and two tags in under 300 bytes", async () => {
  const stub = env.CONFORMANCE.get(env.CONFORMANCE.idFromName("footprint"));
  const send = async (route: string) => {
    const response = await stub.fetch(`https://harness/read-cost/${route}`);
    const body = await response.text();
    expect(response.status, body).toBe(200);
    return body;
  };
  await send("migrate");
  let size = 0;
  for (let batch = 0; batch < BATCHES; batch += 1) {
    size = JSON.parse(await send(`batch?events=${EVENTS}&tags=2`)).databaseSize;
  }
  const each = size / (BATCHES * EVENTS);
  console.log(`${BATCHES * EVENTS} events, ${size} bytes, ${each.toFixed(1)} an event`);
  expect(each).toBeGreaterThan(100);
  expect(each).toBeLessThan(300);
});
