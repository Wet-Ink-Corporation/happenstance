// What an append costs in statements and rows (#563), counted by the runtime's
// own cursors.
//
// The adapter used to issue one INSERT for every tag of every event. That
// changed no answer, so no conformance rule can see it; the statement count
// can. The bounds are on what the issue is about: tags add no statements, and
// the rows written, which is what the platform bills, stay where they were.
import { env } from "cloudflare:workers";
import { describe, expect, it } from "vitest";

interface Cost {
  answer: string;
  statements: number;
  rowsRead: number;
  rowsWritten: number;
}

// One append of `events` events carrying `tags` tags each, on an object of its
// own. `rounds` repeats it, for a time long enough to read.
async function appended(events: number, tags: number, rounds = 1) {
  const stub = env.CONFORMANCE.get(
    env.CONFORMANCE.idFromName(`write-cost-${events}-${tags}-${rounds}`),
  );
  const send = async (route: string) => {
    const response = await stub.fetch(`https://harness/read-cost/${route}`);
    const body = await response.text();
    expect(response.status, body).toBe(200);
    return body;
  };
  await send("migrate");
  const started = performance.now();
  let cost: Cost | undefined;
  for (let round = 0; round < rounds; round += 1) {
    cost = JSON.parse(await send(`batch?events=${events}&tags=${tags}`));
  }
  if (cost === undefined) {
    throw new Error("no round ran");
  }
  return { ...cost, ms: performance.now() - started };
}

describe("an append", () => {
  it("issues no statement per event, and none per tag", async () => {
    const one = await appended(64, 1);
    const eight = await appended(64, 8);
    expect(Number(eight.answer)).toBe(64);
    expect(eight.statements, `${one.statements} at one tag an event`).toBe(one.statements);
    // Below 64 events, or each still has a statement of its own.
    expect(one.statements).toBeLessThan(16);
  });

  it("writes one row per event and tag, and the indexes over them", async () => {
    const cost = await appended(64, 2);
    // `event` and its two indexes at the insert, the row and the origin index
    // again at the stamp, and one `event_tag` row per tag.
    expect(cost.rowsWritten / 64, JSON.stringify(cost)).toBeLessThanOrEqual(8);
  });

  it("reports the time of 25,600 events with two tags each", async () => {
    // A report, not a bound: the figure is the machine's as much as the code's.
    const cost = await appended(1_024, 2, 25);
    console.log(`25 appends of 1,024 events, two tags each: ${cost.ms.toFixed(0)} ms, ${JSON.stringify(cost)}`);
    expect(Number(cost.answer)).toBe(1_024);
  });

  it("reports the time of the largest batch of tags an append takes", async () => {
    // 262,144 tags, the declared ceiling. Reading each event's JSON once per tag
    // instead of once made this shape twice as slow as a statement per tag.
    const cost = await appended(256, 1_024, 3);
    console.log(`3 appends of 256 events, 1,024 tags each: ${cost.ms.toFixed(0)} ms, ${JSON.stringify(cost)}`);
    expect(Number(cost.answer)).toBe(256);
  }, 60_000);
});
