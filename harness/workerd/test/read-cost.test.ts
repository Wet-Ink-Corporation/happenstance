// What a read, an append guard (#553, #554) and a watermark (#666) bill for,
// counted by the runtime's own cursors.
//
// A Durable Object bills by rows read. Before #553 a read produced its whole
// matched set again for every page, so four times the events read sixteen times
// the rows; before #554 an anchored guard read every match in the log. Neither
// changed an answer, so no conformance rule can see either. `rowsRead` can.
//
// Each read runs over a log and over one four times as long. The bound is on
// rows per event, and it is the same bound for both: a cost that grows with the
// log cannot meet it at the longer one. src/read_cost.rs names the shapes, and
// worker.mjs meters them.
import { env } from "cloudflare:workers";
import { describe, expect, it } from "vitest";

const SHORT = 4_000;
const LONG = 16_000;

interface Cost {
  answer: string;
  statements: number;
  rowsRead: number;
}

type Call = (route: string) => Promise<Cost>;

// An object holding `events` seeded events, and a call metered on it.
async function seeded(name: string, events: number): Promise<Call> {
  const stub = env.CONFORMANCE.get(env.CONFORMANCE.idFromName(`read-cost-${name}-${events}`));
  const send = async (route: string) => {
    const response = await stub.fetch(`https://harness/read-cost/${route}`);
    const body = await response.text();
    expect(response.status, body).toBe(200);
    return body;
  };
  await send("migrate");
  await send(`seed?events=${events}`);
  return async (route) => JSON.parse(await send(route));
}

// `matches` is the share of the log the query answers. `perEvent` is the bound:
// about twice what each shape read when it was written, so that it fails on a
// change of cost and not on a planner's rounding.
const shapes = [
  { shape: "all", matches: 1, perEvent: 2 },
  { shape: "one-type", matches: 1 / 2, perEvent: 12 },
  { shape: "two-types", matches: 999 / 1000, perEvent: 20 },
  { shape: "one-tag", matches: 1, perEvent: 8 },
  { shape: "tagged-type", matches: 1 / 2, perEvent: 10 },
  { shape: "two-tags", matches: 1 / 2, perEvent: 16 },
  { shape: "two-items", matches: 1, perEvent: 15 },
  // An item that searches the log and finds nothing, beside items that fill every
  // page. A store that let it search to the end each time is quadratic again.
  { shape: "barren-item", matches: 1, perEvent: 12 },
  { shape: "barren-chunk", matches: 1, perEvent: 26 },
  // One match in a thousand. The common tag sorts first, so a store that walked
  // it would read hundreds of rows for each event it found.
  { shape: "rare-type", matches: 1 / 1000, perEvent: 20 },
  { shape: "rare-tag", matches: 1 / 1000, perEvent: 40 },
];

describe("a read bills for what it returns", () => {
  for (const { shape, matches, perEvent } of shapes) {
    for (const direction of ["", "?backwards"]) {
      it(`${shape}${direction}`, async () => {
        for (const events of [SHORT, LONG]) {
          const call = await seeded(`${shape}${direction}`, events);
          const cost = await call(`read/${shape}${direction}`);
          expect(Number(cost.answer), "the read must be complete").toBe(events * matches);
          expect(cost.rowsRead / Number(cost.answer), `${events} events: ${JSON.stringify(cost)}`)
            .toBeLessThan(perEvent);
        }
      });
    }
  }
});

describe("an anchored guard bills for what landed after its boundary", () => {
  // Ten events past the boundary, whatever came before it. The guard is
  // violated, so its own statements are all the append issues.
  for (const shape of ["all", "one-type", "two-types", "one-tag", "tagged-type", "two-tags", "two-items", "barren-item", "barren-chunk"]) {
    it(shape, async () => {
      for (const events of [SHORT, LONG]) {
        const call = await seeded(`guard-${shape}`, events);
        const cost = await call(`append/${shape}?after=${events - 10}`);
        expect(cost.answer).toBe("violated");
        expect(cost.rowsRead, `${events} events: ${JSON.stringify(cost)}`).toBeLessThan(120);
      }
    });
  }

  it("and an unanchored guard still finds a match at the start of the log", async () => {
    const call = await seeded("unanchored", SHORT);
    expect((await call("append/rare-tag")).answer).toBe("violated");
    // The control: nothing has landed past the head, so the same guard passes.
    expect((await call(`append/rare-tag?after=${SHORT}`)).answer).toBe("landed");
  });
});

// A sync asks for the watermark every time, and the answer names each origin once.
// Grouping the log by origin reads every event for it.
describe("a watermark bills for the origins it names", () => {
  it("and not for the log", async () => {
    for (const events of [SHORT, LONG]) {
      const call = await seeded("watermark", events);
      const cost = await call("watermark");
      expect(cost.answer).toBe("1");
      expect(cost.rowsRead, `${events} events: ${JSON.stringify(cost)}`).toBeLessThan(12);
    }
  });
});

// A save that brings its view along (#804). The view's share is counted from the
// second save: the first also records the view's query and its source.
describe("a view written beside an append bills for the save", () => {
  it("and not for the log", async () => {
    for (const events of [SHORT, LONG]) {
      const call = await seeded("save", events);
      await call("save?view");
      const bare = await call("save");
      // The bare save left the view one event behind, so start another object.
      const other = await seeded("save-view", events);
      await other("save?view");
      const viewed = await other("save?view");
      const report = `${events} events: ${JSON.stringify({ bare, viewed })}`;
      console.log(report);
      expect(viewed.rowsRead - bare.rowsRead, report).toBeLessThan(40);
    }
  });
});
