// The command line of the backup and restore run (#805). README.md says how it
// is started.
//
//   node backup-run/run.mjs <base-url> <results-directory>
//
// Environment: HARNESS_TOKEN, and CANDIDATE and HARNESS, which the results name.
// EVENTS makes a smaller run.
//
// Writes each file, results.jsonl and results.md there. Exits 1 if a check
// failed or the objects could not be reached, and 2 on a wrong command line.
import { appendFileSync, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { TERMS, drill, report } from "./drill.mjs";

// Well past a restore's minutes at the slowest CPU seen, and under the job's.
const TIMEOUT_MS = 600_000;

const [base, out] = process.argv.slice(2);
const token = process.env.HARNESS_TOKEN;
const events = Number(process.env.EVENTS ?? TERMS.events);
if (!base || !out || !token || !(Number.isSafeInteger(events) && events > 0 && events <= TERMS.events)) {
  console.error("see the top of backup-run/run.mjs");
  process.exit(2);
}
mkdirSync(out, { recursive: true });

const entries = [];
const record = (entry) => {
  entries.push(entry);
  appendFileSync(join(out, "results.jsonl"), `${JSON.stringify(entry)}\n`);
  console.log(JSON.stringify(entry));
};

const clock = {
  now: () => Math.round(performance.now()),
  pause: (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
};

async function call(object, route, body) {
  const response = await fetch(`${base}/do/${object}/${route}`, {
    method: body ? "POST" : "GET",
    body,
    headers: { authorization: `Bearer ${token}` },
    signal: AbortSignal.timeout(TIMEOUT_MS),
  });
  return { status: response.status, bytes: new Uint8Array(await response.arrayBuffer()) };
}

// A new Worker takes a moment to answer everywhere, and answers 404 until then.
async function awake() {
  let last;
  for (let attempt = 1; attempt <= 20; attempt += 1) {
    last = await call("awake", "incarnation").catch((error) => ({ status: 0, why: error.message }));
    if (last.status === 200) {
      return;
    }
    await clock.pause(5_000);
  }
  throw new Error(`the Worker never answered 200; last: [${last.status}] ${last.why ?? ""}`);
}

record({
  step: "about",
  at: new Date().toISOString(),
  candidate: process.env.CANDIDATE ?? "unknown",
  harness: process.env.HARNESS ?? "unknown",
});
try {
  await awake();
  await drill({
    call,
    clock,
    record,
    keep: (name, bytes) => writeFileSync(join(out, `${name.replaceAll(/[^a-z]+/g, "-")}.backup`), bytes),
    terms: { ...TERMS, events },
  });
} catch (error) {
  record({ step: "failed", why: error instanceof Error ? error.message : String(error) });
  process.exitCode = 1;
}
writeFileSync(join(out, "results.md"), report(entries));
