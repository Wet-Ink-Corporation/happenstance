// The command line of the backup and restore run (#805). README.md says how it
// is started.
//
//   node backup-run/run.mjs <base-url> <results-directory>
//
// Environment: HARNESS_TOKEN, and CANDIDATE and HARNESS, which the results name.
// EVENTS makes a smaller run.
//
// Writes each file, results.jsonl and results.md there, as each step ends. Exits 1 if a check
// failed or the objects could not be reached, and 2 on a wrong command line.
import { appendFileSync, mkdirSync, writeFileSync } from "node:fs";
import http from "node:http";
import https from "node:https";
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
  writeFileSync(join(out, "results.md"), report(entries));
  console.log(JSON.stringify(entry));
};

const clock = {
  now: () => Math.round(performance.now()),
  pause: (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
};

// Not `fetch`: node's gives up after five minutes without headers, whatever
// signal it is handed, and a restore answers nothing until it has finished.
function call(object, route, body) {
  const url = new URL(`${base}/do/${object}/${route}`);
  return new Promise((resolve, reject) => {
    const request = (url.protocol === "https:" ? https : http).request(url, {
      method: body ? "POST" : "GET",
      headers: { authorization: `Bearer ${token}`, ...(body ? { "content-length": body.length } : {}) },
      signal: AbortSignal.timeout(TIMEOUT_MS),
    });
    request.on("error", reject);
    request.on("response", (response) => {
      const pieces = [];
      response.on("data", (piece) => pieces.push(piece));
      // A body that breaks off ends here and not at `end`.
      response.on("error", reject);
      response.on("end", () =>
        resolve({
          status: response.statusCode,
          objectFailed: response.headers["x-object-failed"] !== undefined,
          bytes: new Uint8Array(Buffer.concat(pieces)),
        }));
    });
    request.end(body);
  });
}

// A new Worker takes a moment to answer everywhere, and answers 404 until then.
// Three in a row, because one comes from a single edge node.
async function awake() {
  let last;
  let streak = 0;
  for (let attempt = 1; attempt <= 20; attempt += 1) {
    last = await call("awake", "incarnation").catch((error) => ({ status: 0, why: error.message }));
    streak = last.status === 200 ? streak + 1 : 0;
    if (streak === 3) {
      return;
    }
    await clock.pause(streak > 0 ? 500 : 5_000);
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
