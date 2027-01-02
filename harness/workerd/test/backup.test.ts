// The restore drill (#557): one object's log, exported as a full file and an
// incremental one, restored into a second object and compared event by event.
//
// The files cross between the objects as bytes, the way they would through
// object storage. The in-memory tests in crates/happenstance-sync/tests/backup/
// try every damaged byte; this shows the same code over the store and the
// runtime an application has.
import { env } from "cloudflare:workers";
import { expect, it } from "vitest";

// More than the 256 events an export reads at a time and the 128 a restore
// writes at a time, so both take several pages.
const EVENTS = 300;
// A seed's other writes: one of three events, and one ingested with its answer.
const EXTRA = 5;

const object = (name: string) => env.CONFORMANCE.get(env.CONFORMANCE.idFromName(`backup-${name}`));

async function send(name: string, route: string, body?: Uint8Array) {
  const response = await object(name).fetch(
    `https://harness/backup/${route}`,
    body ? { method: "POST", body } : undefined,
  );
  const bytes = new Uint8Array(await response.arrayBuffer());
  return {
    status: response.status,
    end: response.headers.get("x-backup-end"),
    bytes,
    text: new TextDecoder().decode(bytes),
  };
}

const joined = (files: Uint8Array[]) => {
  const all = new Uint8Array(files.reduce((length, file) => length + file.length, 0));
  let at = 0;
  for (const file of files) {
    all.set(file, at);
    at += file.length;
  }
  return all;
};

const lengths = (files: Uint8Array[]) => files.map((file) => file.length).join(",");

it("a log exported from one object restores into another, whole and equal", async () => {
  expect((await send("live", `seed?events=${EVENTS}`)).text).toBe("seeded");
  const weekly = await send("live", "export");
  expect(weekly.status, weekly.text).toBe(200);
  expect((await send("live", "seed?events=10")).text).toBe("seeded");
  const nightly = await send("live", `export?after=${weekly.end}`);
  expect(nightly.status, nightly.text).toBe(200);
  expect(nightly.bytes.length).toBeLessThan(weekly.bytes.length / 10);

  const files = [weekly.bytes, nightly.bytes];
  const chain = `lengths=${lengths(files)}`;
  const total = EVENTS + EXTRA + 10 + EXTRA;

  // A chain without its first file, then a damaged one: refused, and the next
  // restore still finds the object empty.
  const partial = await send("restored", `restore?lengths=${nightly.bytes.length}`, nightly.bytes);
  expect(partial.status, partial.text).toBe(409);
  expect(partial.text).toContain("follows an earlier one");
  const damaged = joined(files);
  damaged[damaged.length - 200] ^= 1;
  const refused = await send("restored", `restore?${chain}`, damaged);
  expect(refused.status, refused.text).toBe(409);
  expect(refused.text).toContain("damaged");

  const restored = await send("restored", `restore?${chain}`, joined(files));
  expect(restored.status, restored.text).toBe(200);
  expect(JSON.parse(restored.text)).toEqual({ appended: total, already_held: 0, store_goes_on: false });

  // Both objects hold what the files hold.
  for (const name of ["live", "restored"]) {
    const compared = await send(name, `compare?${chain}`, joined(files));
    expect(compared.status, compared.text).toBe(200);
    expect(JSON.parse(compared.text)).toEqual({ appended: 0, already_held: total, store_goes_on: false });
  }

  // And so does a file exported from the restored object, to the event: the two
  // logs differ in their identity and so in nothing but who minted what.
  const again = await send("restored", "export");
  expect(again.status).toBe(200);
  const third = await send("third", `restore?lengths=${again.bytes.length}`, again.bytes);
  expect(JSON.parse(third.text).appended).toBe(total);
  const same = await send("third", `compare?${chain}`, joined(files));
  expect(same.status, same.text).toBe(200);
});

it("an object that holds other events is refused, and a restore does not touch it", async () => {
  await send("source", "seed?events=2");
  const file = await send("source", "export");
  await send("other", "seed?events=2");
  const before = await send("other", "export");

  const refused = await send("other", `restore?lengths=${file.bytes.length}`, file.bytes);
  expect(refused.status).toBe(409);
  expect(refused.text).toContain("does not hold the write");
  expect((await send("other", "export")).bytes).toEqual(before.bytes);
});

// A store on a Durable Object never waits, so without a pause the whole export
// is one turn of the event loop and every other request queues behind it. The
// guide tells an application to sleep between chunks, and this shows that it has
// to and that it is enough. The saves are sent once the export has begun, and the order in which
// the object finishes things says whether one got a turn. No clock is read.
it.each([
  { pause: "", during: false },
  { pause: "&pause_ms=1", during: true },
])("saves get a turn during an export only if it pauses: $during", async ({ pause, during }) => {
  const name = `turns${during}`;
  expect((await send(name, "seed?events=2000")).text).toBe("seeded");
  const order: string[] = [];
  const exported = send(name, `export?${pause}`).then((file) => {
    order.push("export");
    return file;
  });
  const saved = send(name, "seed?events=0").then((save) => {
    order.push("save");
    return save;
  });
  const [file, save] = await Promise.all([exported, saved]);
  expect(file.status, file.text).toBe(200);
  expect(save.text).toBe("seeded");
  expect(order[0]).toBe(during ? "save" : "export");
});
