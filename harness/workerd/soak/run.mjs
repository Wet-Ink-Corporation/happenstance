// The week-long run's command line (#559). README.md says how it is started.
//
//   node soak/run.mjs token                         prints the Worker's bearer token
//   node soak/run.mjs start  <base-url> <ledger>    creates the tables, opens the ledger
//   node soak/run.mjs round  <base-url> <ledger>    one round
//   node soak/run.mjs stop   <ledger>               ends the run by hand
//   node soak/run.mjs state  <ledger>               name=value lines, for the workflow
//   node soak/run.mjs report <ledger>               the results, as Markdown
//
// Environment: CLOUDFLARE_API_TOKEN for `token`; SOAK_TOKEN for `start` and
// `round`; CANDIDATE and HARNESS, recorded by `start`; PACE_MS for `round`.
//
// Exits 1 when a check failed or the object could not be reached, and 2 on a
// wrong command line.
import { createHmac } from "node:crypto";
import { appendFileSync, existsSync, readFileSync } from "node:fs";
import { TERMS, fold, report } from "./ledger.mjs";
import { runRound } from "./round.mjs";

// One object for the whole run.
const OBJECT = "week";
// Longer than the platform's 30 s of CPU, so a slow answer is not taken for a
// missing one.
const TIMEOUT_MS = 90_000;

const [command, ...args] = process.argv.slice(2);

function usage(message) {
  console.error(`${message}\nsee the top of soak/run.mjs`);
  process.exit(2);
}

function readLedger(path) {
  if (!existsSync(path)) {
    return [];
  }
  return readFileSync(path, "utf8").split("\n").filter((line) => line !== "").map((line) => JSON.parse(line));
}

// Written before this returns, so that a runner killed next still knows.
const recorder = (path) => (entry) => appendFileSync(path, `${JSON.stringify(entry)}\n`);

function caller(base) {
  const token = process.env.SOAK_TOKEN;
  if (!token) {
    usage("SOAK_TOKEN is not set");
  }
  return async (route, init = {}) => {
    const response = await fetch(`${base}/do/${OBJECT}/${route}`, {
      ...init,
      headers: { authorization: `Bearer ${token}` },
      signal: AbortSignal.timeout(TIMEOUT_MS),
    });
    return { status: response.status, body: await response.text() };
  };
}

const clock = {
  now: () => Date.now(),
  pause: (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
};

// How many rounds pass between two deployments of the same code over the
// running object.
const ROUNDS_PER_DEPLOY = 12;

function state(path) {
  const { start, stop, rounds } = fold(readLedger(path));
  const deploy = rounds.length % ROUNDS_PER_DEPLOY === ROUNDS_PER_DEPLOY - 1;
  return [
    `state=${stop?.why ?? (start === null ? "not started" : "running")}`,
    `candidate=${start?.candidate ?? ""}`,
    `harness=${start?.harness ?? ""}`,
    `redeploy=${start !== null && stop === null && deploy}`,
  ].join("\n");
}

async function start(base, path) {
  if (readLedger(path).length > 0) {
    usage("this ledger already holds a run");
  }
  const call = caller(base);
  // A new Worker takes a moment to answer everywhere.
  let last;
  for (let attempt = 1; attempt <= 20; attempt += 1) {
    last = await call("soak/migrate", { method: "POST" }).catch((error) => ({ status: 0, body: String(error) }));
    if (last.status === 200) {
      break;
    }
    await clock.pause(5_000);
  }
  if (last.status !== 200) {
    throw new Error(`the Worker never answered 200; last: [${last.status}] ${last.body.slice(0, 200)}`);
  }
  const count = JSON.parse((await call("soak/count")).body).answer;
  if (count !== "0") {
    throw new Error(`the object already holds ${count} events; delete the Worker first`);
  }
  recorder(path)({
    kind: "start",
    at: new Date().toISOString(),
    candidate: process.env.CANDIDATE ?? "",
    harness: process.env.HARNESS ?? "",
  });
}

switch (command) {
  case "token": {
    // The same in every run of the workflow without a second secret to keep:
    // it comes from one the repository already has, and does not reveal it.
    const key = process.env.CLOUDFLARE_API_TOKEN;
    if (!key) {
      usage("CLOUDFLARE_API_TOKEN is not set");
    }
    console.log(createHmac("sha256", key).update("happenstance soak #559").digest("hex"));
    break;
  }
  case "start": {
    const [base, path] = args;
    if (!base || !path) {
      usage("start <base-url> <ledger>");
    }
    await start(base, path);
    break;
  }
  case "round": {
    const [base, path] = args;
    if (!base || !path) {
      usage("round <base-url> <ledger>");
    }
    const outcome = await runRound({
      call: caller(base),
      ledger: readLedger(path),
      record: recorder(path),
      clock,
      terms: TERMS,
      pace: Number(process.env.PACE_MS ?? 0),
    });
    console.log(outcome);
    if (outcome === "a check failed") {
      for (const what of fold(readLedger(path)).failures) {
        console.log(`::error::${what}`);
      }
      process.exitCode = 1;
    }
    break;
  }
  case "stop": {
    const [path] = args;
    if (!path) {
      usage("stop <ledger>");
    }
    recorder(path)({ kind: "stop", why: "stopped by hand", at: new Date().toISOString() });
    break;
  }
  case "state":
  case "report": {
    const [path] = args;
    if (!path) {
      usage(`${command} <ledger>`);
    }
    process.stdout.write(command === "state" ? `${state(path)}\n` : report(fold(readLedger(path))));
    break;
  }
  default:
    usage(`no command ${command ?? ""}`);
}
