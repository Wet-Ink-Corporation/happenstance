// How long saves take while a projection replays 100,000 events in the same
// object (#806). Prints one line of JSON for each pause and chunk size, twice.
//
//   cd harness/workerd && npm run build
//   npx wrangler dev --port 8798 --persist-to /tmp/replay --var HARNESS_TOKEN:local
//   node ../../experiments/durable-object-limits/replay-saves.mjs
//
// It needs empty objects, so give a second run another `--persist-to`. The saves
// are sent one after another, 5 ms apart, from 20 ms after the replay is asked for.
const BASE = "http://127.0.0.1:8798/do";
const EVENTS = 100_000;
const CASES = [
  { chunk: 500 },
  { chunk: 500, pause_every: 100 },
  { chunk: 500, pause_every: 250 },
  { chunk: 500, pause_every: 500 },
  { chunk: 500, pause_every: 1000 },
  { chunk: 500, pause_every: 5000 },
  { chunk: 100, pause_every: 500 },
  { chunk: 5000, pause_every: 500 },
  { chunk: 5000, pause_every: 5000 },
];

async function call(object, route) {
  const response = await fetch(`${BASE}/${object}/replay/${route}`, {
    headers: { authorization: "Bearer local" },
  });
  const text = await response.text();
  if (response.status !== 200) throw new Error(`${route}: [${response.status}] ${text}`);
  return text;
}

const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

async function save(object) {
  const began = performance.now();
  await call(object, "save");
  return performance.now() - began;
}

function summary(times) {
  times.sort((a, b) => a - b);
  const at = (share) => Math.round(times[Math.floor(times.length * share)]);
  return { saves: times.length, median: at(0.5), p95: at(0.95), longest: Math.round(times.at(-1)) };
}

for (const round of [1, 2]) {
  for (const { chunk, pause_every } of CASES) {
    const object = `replay-${round}-${chunk}-${pause_every ?? "none"}`;
    await call(object, `seed?events=${EVENTS}`);
    if (!pause_every) {
      const idle = [];
      for (let count = 0; count < 100; count += 1) idle.push(await save(object));
      console.log(JSON.stringify({ round, step: "idle", ...summary(idle) }));
    }
    const pause = pause_every ? `&pause_every=${pause_every}` : "";
    const began = performance.now();
    let ms;
    const replay = call(object, `run?chunk=${chunk}${pause}`).then((applied) => {
      ms = Math.round(performance.now() - began);
      return Number(applied);
    });
    const times = [];
    await wait(20);
    while (ms === undefined) {
      times.push(await save(object));
      await wait(5);
    }
    const applied = await replay;
    console.log(
      JSON.stringify({ round, chunk, pause_every: pause_every ?? null, applied, ms, ...summary(times) }),
    );
  }
}
