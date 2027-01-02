// One backup and restore between two objects, at the size of a real log (#805).
// No I/O of its own: run.mjs hands it a `call` that reaches a deployed Worker,
// and test/backup-run.test.ts one that reaches local objects.
//
// Two judges. The library's own comparison reads the files against each object,
// and `readBack` reads each object as text against the list kept here of what was
// acknowledged, so a mistake in the library cannot agree with itself.

export const TERMS = {
  // About the log the trial of 1.0.0-rc.1 used. src/soak.rs refuses to go past
  // 320,000 whatever is asked here.
  events: 232_000,
  batch: 1_000,
  // Appended between the full file and the incremental one.
  more: 2_000,
  idleSaves: 100,
  // Between two saves while an export runs, and the most of them.
  gapMs: 20,
  maxSaves: 3_000,
  pauseMs: 1,
  page: 5_000,
  // For a request the platform cut short. A wrong answer is never tried again.
  attempts: 3,
  retryMs: 5_000,
};

const LIVE = "live";
const RESTORED = "restored";

// What the run found wrong. Anything else that throws is a fault of the run.
export class CheckFailed extends Error {}

// The request did not get an answer from the object's own code. A panic in it is
// one: that is the library's failure and not the platform's.
class Unanswered extends Error {}
const PANIC = "Rust panic";

const LETTERS = "abcdefghijklmnopqrstuvwxyz0123456789";

// The payload of event `n`: different for every event, the same in every run,
// and about the size that made the trial's file 197 bytes an event.
export function payload(n) {
  let seed = n + 1;
  let text = `${n}:`;
  while (text.length < 130) {
    seed = (Math.imul(seed, 48_271) + 11) >>> 0;
    text += LETTERS[(seed >>> 8) % LETTERS.length];
  }
  return text;
}

export function spread(times) {
  const sorted = [...times].sort((a, b) => a - b);
  const at = (share) => sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * share))];
  return sorted.length === 0
    ? { count: 0 }
    : { count: sorted.length, median: at(0.5), p95: at(0.95), max: sorted.at(-1) };
}

const joined = (files) => {
  const all = new Uint8Array(files.reduce((length, file) => length + file.length, 0));
  let at = 0;
  for (const file of files) {
    all.set(file, at);
    at += file.length;
  }
  return all;
};

// Runs the whole drill. `call(object, route, body?)` answers `{ status, bytes }`,
// with `objectFailed` if the object gave no answer and the Worker said so, or
// throws; `record(entry)` is told each step as it ends; `keep(name, bytes)` is
// handed each file.
export async function drill({ call, clock, record, keep, terms }) {
  // Every acknowledged event of the live log, oldest first: type, tags, payload.
  const log = [];
  // The append whose answer has not come. It is settled before another is sent,
  // whoever gave up on it, or the list would no longer be what was acknowledged.
  let doubt;
  let next = 0;
  let rowsWritten = 0;

  const timed = async (work) => {
    const from = clock.now();
    const value = await work();
    return { ms: clock.now() - from, value };
  };

  async function ask(object, route, body) {
    let answer;
    try {
      answer = await call(object, route, body);
    } catch (error) {
      const why = error instanceof Error ? error.message : String(error);
      throw new (why.startsWith(PANIC) ? CheckFailed : Unanswered)(`${object} ${route}: ${why}`);
    }
    if (answer.status === 200) {
      return answer.bytes;
    }
    const text = new TextDecoder().decode(answer.bytes).slice(0, 300);
    const what = `${object} ${route}: [${answer.status}] ${text}`;
    // 500 is also how the object's own routes say that the store failed.
    const cutShort = answer.status === 429 || answer.status > 500 || (answer.objectFailed && !text.startsWith(PANIC));
    throw new (cutShort ? Unanswered : CheckFailed)(what);
  }
  const askText = async (...args) => new TextDecoder().decode(await ask(...args));
  const askJson = async (...args) => JSON.parse(await askText(...args));

  // `work`, again if the platform cut it short. Each time it did is recorded:
  // that a real object needed a second try is what the run is for.
  async function insist(step, work) {
    for (let attempt = 1; ; attempt += 1) {
      try {
        return await work();
      } catch (error) {
        if (!(error instanceof Unanswered)) {
          throw error;
        }
        record({ step: "cut short", during: step, attempt, why: error.message });
        if (attempt === terms.attempts) {
          throw error;
        }
        await clock.pause(terms.retryMs);
      }
    }
  }

  const count = async (object) => Number((await askJson(object, "soak/count")).answer);

  const acknowledged = (append) => {
    log.push(...append.lines);
    append.landed = true;
    doubt = undefined;
  };

  async function settle() {
    if (doubt === undefined) {
      return;
    }
    const held = await count(LIVE);
    if (held === log.length + doubt.lines.length) {
      acknowledged(doubt);
    } else if (held === log.length) {
      doubt = undefined;
    } else {
      throw new CheckFailed(`${held} events after an append of ${doubt.lines.length} to ${log.length}: it landed in part`);
    }
  }

  // Appends `events` and waits for the acknowledgement. One whose answer never
  // came is looked for before it is sent again, so nothing lands twice.
  async function append(events, kind) {
    const tags = [`course:${next % 500}`, `student:${next % 7_000}`];
    const texts = Array.from({ length: events }, () => payload(next++));
    const query = [`type=${kind}`, ...tags.map((tag) => `tag=${encodeURIComponent(tag)}`)].join("&");
    const body = new TextEncoder().encode(texts.join("\n"));
    const sending = { lines: texts.map((text) => `${kind}\t${tags.join(",")}\t${text}`), landed: false };
    await insist(`an append of ${events}`, async () => {
      await settle();
      if (sending.landed) {
        return;
      }
      doubt = sending;
      const answer = await askJson(LIVE, `soak/append?${query}`, body);
      rowsWritten += answer.rowsWritten;
      if (!answer.answer.startsWith("landed ")) {
        throw new CheckFailed(`an append with no guard was answered '${answer.answer}'`);
      }
      acknowledged(sending);
    });
  }

  const saves = async (most, going) => {
    const times = [];
    while (times.length < most && going()) {
      times.push((await timed(() => append(1, "Saved"))).ms);
      await clock.pause(terms.gapMs);
    }
    return spread(times);
  };

  // Exports while saves go on, and says how long the saves waited.
  async function exportFile(name, query, saving) {
    const done = await insist(name, async () => {
      let going = true;
      const before = log.length;
      const writing = timed(() => ask(LIVE, `backup/stream?${query}`)).finally(() => {
        going = false;
      });
      // Both are waited for, so that neither outlives a failure of the other.
      const [file, waited] = await Promise.allSettled([
        writing,
        saving ? saves(terms.maxSaves, () => going) : undefined,
      ]);
      for (const half of [waited, file]) {
        if (half.status === "rejected") {
          throw half.reason;
        }
      }
      return { ...file.value, saves: waited.value, before };
    });
    record({ step: name, ms: done.ms, bytes: done.value.length, events: done.before, saves: done.saves });
    await keep(name, done.value);
    return done.value;
  }

  // Sends each file to be checked, and answers the end of the last one.
  async function check(files) {
    let end;
    for (const [at, file] of files.entries()) {
      end = await askText(RESTORED, `backup/check?file=${at + 1}`, file);
    }
    return end;
  }

  // Each object as text, page by page, against the log kept here.
  async function readBack(object) {
    let after = "";
    let at = 0;
    for (;;) {
      const page = (await insist(`reading ${object} back`, () =>
        askJson(object, `soak/page?limit=${terms.page}${after}`))).answer;
      const lines = page.split("\n").slice(0, -1);
      for (const line of lines) {
        const tab = line.indexOf("\t");
        if (at >= log.length || line.slice(tab + 1) !== log[at]) {
          throw new CheckFailed(`event ${at + 1} of ${object} is '${line.slice(0, 200)}', not '${log[at] ?? "the end"}'`);
        }
        after = `&after=${line.slice(0, tab)}`;
        at += 1;
      }
      if (lines.length === 0) {
        break;
      }
    }
    if (at !== log.length) {
      throw new CheckFailed(`${object} holds ${at} events and ${log.length} were acknowledged`);
    }
  }

  // The answer of a restore or a comparison that took every event there is.
  function whole(what, done) {
    if (done.appended + done.already_held !== log.length || done.store_goes_on) {
      throw new CheckFailed(`${what} answered ${JSON.stringify(done)} for a log of ${log.length}`);
    }
    return done;
  }

  for (const object of [LIVE, RESTORED]) {
    await insist(`creating ${object}`, () => ask(object, "soak/migrate", new Uint8Array()));
    const held = await insist(`counting ${object}`, () => count(object));
    if (held !== 0) {
      throw new Error(`${object} already holds ${held} events; this run needs new objects`);
    }
  }

  const filled = await timed(async () => {
    while (log.length < terms.events) {
      await append(Math.min(terms.batch, terms.events - log.length), log.length % 3_000 === 0 ? "Opened" : "Joined");
    }
  });
  record({ step: "filled", ms: filled.ms, events: log.length, rowsWritten });
  record({ step: "idle saves", saves: await saves(terms.idleSaves, () => true) });

  // Both are checked: the one without a pause is the likelier to be cut short,
  // and a file can also arrive short with no error.
  const unpaused = await exportFile("full export, no pause", "", true);
  await insist("checking the file made without a pause", () => check([unpaused]));
  const weekly = await exportFile("full export, paused", `pause_ms=${terms.pauseMs}`, true);
  const end = await insist("checking the full file", () => check([weekly]));

  for (let left = terms.more; left > 0; left -= terms.batch) {
    await append(Math.min(terms.batch, left), "Left");
  }
  const nightly = await exportFile("incremental export", `after=${end}&pause_ms=${terms.pauseMs}`, false);
  const files = [weekly, nightly];
  const chain = joined(files);

  // A restore the platform cuts short starts again over what landed, which is
  // what the library says an application does. The files are checked again too:
  // an object that was reset has forgotten them.
  let checking;
  const restored = await insist("the restore", async () => {
    checking = await timed(() => check(files));
    return timed(() => askJson(RESTORED, "backup/restore?checked", chain));
  });
  whole("the restore", restored.value);
  record({ step: "checked", ms: checking.ms, bytes: chain.length });
  record({ step: "restored", ms: restored.ms, events: log.length, ...restored.value });

  const compared = await insist("comparing the restored object", async () => {
    await check(files);
    return timed(() => askJson(RESTORED, "backup/compare?checked", chain));
  });
  whole("the comparison", compared.value);
  record({ step: "compared", ms: compared.ms });

  for (const object of [LIVE, RESTORED]) {
    const read = await timed(() => readBack(object));
    record({ step: `read ${object} back`, ms: read.ms, events: log.length });
  }
  record({ step: "passed", events: log.length, rowsWrittenByAppends: rowsWritten });
}

const seconds = (ms) => `${(ms / 1_000).toFixed(1)} s`;
const saved = ({ count, median, p95, max }) =>
  count === 0 ? "none" : `${count} saves: median ${median} ms, p95 ${p95} ms, longest ${max} ms`;

// The results as Markdown, from what was recorded, whether it passed or not.
export function report(entries) {
  const passed = entries.some(({ step }) => step === "passed");
  const failed = entries.find(({ step }) => step === "failed");
  const rows = entries
    .filter(({ step }) => !["about", "passed", "failed", "cut short"].includes(step))
    .map((entry) => [
      entry.step,
      entry.ms === undefined ? "" : seconds(entry.ms),
      entry.events ?? "",
      entry.bytes === undefined ? "" : `${(entry.bytes / 1e6).toFixed(1)} MB`,
      entry.saves === undefined ? "" : saved(entry.saves),
    ]);
  const cuts = entries.filter(({ step }) => step === "cut short");
  const about = entries.find(({ step }) => step === "about");
  return [
    "# A backup and a restore on a deployed Durable Object",
    "",
    passed ? "**Passed.**" : `**Did not pass:** ${failed?.why ?? "the run ended early"}`,
    "",
    ...(about ? [`Library: ${about.candidate}. Harness: ${about.harness}. Began ${about.at}.`, ""] : []),
    "Every time is seen from the machine that ran this, so it includes the network.",
    "",
    "| Step | Time | Events in the log | File | Saves while it ran |",
    "|---|---|---|---|---|",
    ...rows.map((row) => `| ${row.join(" | ")} |`),
    "",
    cuts.length === 0
      ? "No request was cut short."
      : `Cut short by the platform or the network, ${cuts.length} times. Each step gets ${TERMS.attempts} attempts:`,
    ...cuts.map(({ during, attempt, why }) => `- ${during}, attempt ${attempt}: ${why.replaceAll("\n", " ")}`),
    "",
  ].join("\n");
}
