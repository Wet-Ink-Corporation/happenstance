// The code of the backup and restore run (#805, backup-run/), before anything is
// deployed: a small run on local `workerd`, and the same run with one thing
// broken at a time, because a check that cannot fail would make its pass
// worthless.
import { env } from "cloudflare:workers";
import { evictDurableObject } from "cloudflare:test";
import { expect, it } from "vitest";
// @ts-expect-error: plain JavaScript, run by node as it is.
import { TERMS as TERMS_AGREED, drill, report } from "../backup-run/drill.mjs";

type Answer = { status: number; refused?: boolean; bytes: Uint8Array };
type Call = (object: string, route: string, body?: Uint8Array) => Promise<Answer>;
type Entry = Record<string, unknown> & { step: string };

const TERMS = { ...TERMS_AGREED, events: 2_500, more: 300, idleSaves: 3, gapMs: 1, page: 1_000, retryMs: 0 };

const stub = (run: string, object: string) =>
  env.CONFORMANCE.get(env.CONFORMANCE.idFromName(`backup-run-${run}-${object}`));

async function run(name: string, broken: (call: Call) => Call = (call) => call) {
  const call = broken(async (object, route, body) => {
    const init = body ? { method: "POST", body } : undefined;
    const response = await stub(name, object).fetch(`https://harness/${route}`, init);
    // No Worker stands between, so every answer is the object's own.
    return { status: response.status, refused: response.status !== 200, bytes: new Uint8Array(await response.arrayBuffer()) };
  });
  const clock = {
    now: () => Date.now(),
    pause: (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms)),
  };
  const entries: Entry[] = [];
  const files: Record<string, Uint8Array> = {};
  const record = (entry: Entry) => entries.push(entry);
  const keep = (file: string, bytes: Uint8Array) => {
    files[file] = bytes;
  };
  try {
    await drill({ call, clock, record, keep, terms: TERMS });
  } catch (error) {
    record({ step: "failed", why: (error as Error).message });
  }
  return { entries, files, last: entries.at(-1) as Entry, cuts: entries.filter(({ step }) => step === "cut short") };
}

// Breaks the answer to the first request whose object and route start as given.
const once = (object: string, route: string, breaking: (call: () => Promise<Answer>) => Promise<Answer>) =>
  (call: Call): Call => {
    let done = false;
    return (to, asked, body) => {
      if (done || to !== object || !asked.startsWith(route)) return call(to, asked, body);
      done = true;
      return breaking(() => call(to, asked, body));
    };
  };

const lost = async (call: () => Promise<Answer>): Promise<Answer> => {
  await call();
  throw new Error("the answer was lost");
};

it("a log filled, backed up under saves and restored is found whole by both judges", async () => {
  const { entries, files, last, cuts } = await run("whole");
  expect(last.step, String(last.why)).toBe("passed");
  expect(cuts).toEqual([]);
  expect(Object.keys(files)).toEqual(["full export, no pause", "full export, paused", "incremental export"]);
  const paused = entries.find(({ step }) => step === "full export, paused");
  expect((paused?.saves as { count: number }).count).toBeGreaterThan(0);
  expect(report(entries)).toContain("**Passed.**");
});

it("an append whose answer was lost is not sent twice", async () => {
  const { last, cuts } = await run("append-lost", once("live", "soak/append", lost));
  expect(last.step, String(last.why)).toBe("passed");
  expect(cuts.length).toBe(1);
});

it("a save given up in doubt is settled before the next one, and nothing is miscounted", async () => {
  let left = -1;
  const { last, cuts } = await run("doubt", (call) => async (object, route, body) => {
    // The first save during an export lands and loses its answer, and so do the
    // two attempts to find out.
    if (left === -1 && route.startsWith("backup/stream")) left = 3;
    if (left > 0 && route.startsWith("soak/")) {
      left -= 1;
      if (left === 2) await call(object, route, body);
      throw new Error("the answer was lost");
    }
    return call(object, route, body);
  });
  expect(last.step, String(last.why)).toBe("passed");
  expect(cuts.length).toBe(4);
});

it("a file from the export without a pause that breaks off is found", async () => {
  const { last } = await run("truncated", once("live", "backup/stream", async (call) => {
    const answer = await call();
    return { ...answer, bytes: answer.bytes.slice(0, 1_000) };
  }));
  expect(last).toMatchObject({ step: "failed" });
  expect(last.why).toContain("[409]");
});

it("a failure of the library's own is not taken for the platform's", async () => {
  const { last, cuts } = await run("store-failed", once("live", "soak/append", async () => ({
    status: 500,
    refused: true,
    bytes: new TextEncoder().encode("the store failed"),
  })));
  expect(last.why).toContain("the store failed");
  expect(cuts).toEqual([]);
  const panicked = await run("panicked", once("live", "soak/append", async () => {
    throw new Error("Rust panic: in the store");
  }));
  expect(panicked.last.why).toContain("Rust panic");
  expect(panicked.cuts).toEqual([]);
});

it("a 500 that is not the object's own is tried again", async () => {
  const { last, cuts } = await run("platform", once("live", "soak/append", async () => ({
    status: 500,
    bytes: new TextEncoder().encode("Network connection lost."),
  })));
  expect(last.step, String(last.why)).toBe("passed");
  expect(cuts.length).toBe(1);
});

it("an export that cannot begin says why, before any of the file is sent", async () => {
  const ask = async (object: string, route: string, body?: Uint8Array) => {
    const response = await stub("foreign", object).fetch(`https://harness/${route}`, body ? { method: "POST", body } : undefined);
    return { status: response.status, text: await response.clone().text(), bytes: new Uint8Array(await response.arrayBuffer()) };
  };
  const file = await ask("one", "backup/stream");
  const end = await ask("other", "backup/check?file=1", file.bytes);
  expect(end.status, end.text).toBe(200);
  const refused = await ask("other", `backup/stream?after=${end.text}`);
  expect(refused.status).toBe(409);
  expect(refused.text).not.toBe("");
});

// An answer sent before then resets the connection over a real network, and the
// runner never sees why.
it("a refused upload is read to its end before the refusal", async () => {
  const PIECES = 40;
  let sent = 0;
  const body = new ReadableStream({
    pull(controller) {
      if (sent === PIECES) return controller.close();
      sent += 1;
      controller.enqueue(new Uint8Array(64 * 1024));
    },
  });
  const response = await stub("refused", "one").fetch("https://harness/backup/check?file=1", { method: "POST", body });
  expect(response.status).toBe(409);
  expect(sent).toBe(PIECES);
});

it("a restore that was cut short and an object that forgot its files go on, and are reported", async () => {
  const { entries, last, cuts } = await run("restore-lost", once("restored", "backup/restore", async (call) => {
    await call();
    await evictDurableObject(stub("restore-lost", "restored"));
    throw new Error("the answer was lost");
  }));
  expect(last.step, String(last.why)).toBe("passed");
  expect(cuts.map(({ during }) => during)).toEqual(["the restore"]);
  const restored = entries.find(({ step }) => step === "restored");
  expect(restored).toMatchObject({ appended: 0, already_held: last.events });
  expect(report(entries)).toContain("- the restore, attempt 1: restored backup/restore");
});

it("an object that never answers ends the run", async () => {
  const { last, cuts } = await run("dead", (call) => (object, route, body) => {
    if (route.startsWith("backup/stream")) throw new Error("exceeded its CPU limit");
    return call(object, route, body);
  });
  expect(last).toMatchObject({ step: "failed" });
  expect(last.why).toContain("exceeded its CPU limit");
  expect(cuts.length).toBe(TERMS.attempts);
});

it("a damaged file is refused, and a refusal is not tried again", async () => {
  const { last, cuts } = await run("damaged", (call) => (object, route, body) => {
    if (body && route.startsWith("backup/restore")) body[body.length - 200] ^= 1;
    return call(object, route, body);
  });
  expect(last).toMatchObject({ step: "failed" });
  expect(last.why).toContain("[409]");
  expect(cuts).toEqual([]);
});

it("an event the live log did not acknowledge is found in the restored one", async () => {
  const { last } = await run("extra", (call) => async (object, route, body) => {
    const answer = await call(object, route, body);
    if (route.startsWith("backup/restore")) {
      await call(object, "soak/append?type=Stray&tag=a", new TextEncoder().encode("stray"));
    }
    return answer;
  });
  expect(last.why).toContain('"store_goes_on":true');
});

// The library's comparison is told that all is well, so only the other judge can
// find it.
it("an event that reads back changed is found without the library's comparison", async () => {
  const { last } = await run("changed", once("restored", "soak/page", async (call) => {
    const { status, bytes } = await call();
    const page = JSON.parse(new TextDecoder().decode(bytes));
    page.answer = page.answer.replace("\t3:", "\t4:");
    return { status, bytes: new TextEncoder().encode(JSON.stringify(page)) };
  }));
  expect(last.why).toMatch(/^event 4 of restored is /);
});
