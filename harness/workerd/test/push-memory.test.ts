// What one push holds in memory (#591), measured as the growth of the wasm
// instance's own memory; src/push_memory.rs says why that is the number.
//
// A write group can't be halved, so a group whose encoding is over the
// request's byte cap stops the edge that sent it. The allowance beside the
// payload used to be 1 MiB, which five events at the Durable Object's own tag
// ceiling pass.
//
// The first body is the largest write of 128 events a SQLite device sends. The
// rest are built by hand around what takes the most memory for its bytes: tags
// of one byte, a guard of many query items, a guard of many conditions, empty
// write groups, and events of nothing. Each is sent at the most parts a server
// decodes, where it lands, and at the cap, where it is refused before it is
// decoded (#707). Decoded, all but the empty groups took from 84 MB to 196 MB at
// the cap. Empty groups are dropped as they are read, and are here because they
// are parts like any other. Two more bodies are at both limits at once: one guard
// of as many parts as a server decodes, long enough to fill the cap.
import { env } from "cloudflare:workers";
import { expect, it } from "vitest";

const MIB = 1024 * 1024;

// `PeerLimits::minimum`: the events a push may carry, and its payload bytes.
const EVENTS = 128;
const BATCH = 65_536;

// `sync_http::ENVELOPE_ALLOWANCE`.
const ALLOWANCE = 5 * MIB;

// A SQLite device's most heavily tagged event: 128 tags of the longest length.
const TAGS = 128;
const TAG_LEN = 255;

// Long tags take about four times the body: 17 MB for the write below, and
// 134 MB for the 33.7 MB that 128 events at 1,024 tags would be, when an isolate
// has 128 MB. So the allowance is not sized for the store's own tag ceiling.
const WRITE_BOUND = 32 * MIB;

// `PeerLimits::max_batch_parts` under the limits above: 4,096 for each event.
const PARTS = EVENTS * 4096;

// Half of an isolate's 128 MB, for everything here together, since the memory
// of one isolate never shrinks. An under-count, as for a pull: what JavaScript
// holds is not in it (src/pull_memory.rs), and neither is a second request.
const BOUND = 64 * MIB;

// A postcard length: seven bits a byte, the low ones first.
function varint(value: number): number[] {
  const bytes: number[] = [];
  for (; value > 127; value = Math.floor(value / 128)) {
    bytes.push((value % 128) + 128);
  }
  return [...bytes, value];
}

const stub = env.CONFORMANCE.get(env.CONFORMANCE.idFromName("push-memory"));

// A push of one event, or of a group of none at position 0.
async function one(position: number, tags: number, tagLen: number) {
  const response = await stub.fetch(
    `https://harness/push-memory/one/${position}/${tags}/${tagLen}`,
  );
  const body = new Uint8Array(await response.arrayBuffer());
  expect(response.status, new TextDecoder().decode(body.slice(0, 200))).toBe(200);
  return body;
}

async function push(body: ArrayBuffer) {
  const response = await stub.fetch(`https://harness/push-memory/push/${BATCH}`, {
    method: "POST",
    body,
  });
  const answer = new Uint8Array(await response.arrayBuffer());
  const grew = Number(response.headers.get("x-grew"));
  console.log(`a push of ${body.byteLength} bytes: ${response.status}, grew ${grew}`);
  return { status: response.status, text: new TextDecoder().decode(answer), grew };
}

const bytes = (...values: number[]) => new Uint8Array(values);

// `unit` over and over.
const repeated = (unit: number[], times: number) =>
  new Uint8Array(unit.length * times).map((_, i) => unit[i % unit.length]);

// In this order, in one isolate, because its memory never shrinks: each push's
// growth is what it took past the most any before it did.
it("no push under the cap takes half an isolate, and a SQLite device's largest lands", async () => {
  let grown = 0;
  const join = async (...parts: BlobPart[]) => await new Blob(parts).arrayBuffer();
  const send = async (name: string, body: ArrayBuffer) => {
    const answer = await push(body);
    grown += answer.grew;
    expect(grown, name).toBeLessThan(BOUND);
    return answer;
  };

  // A group of no events ends in its event count, a zero. Every group of one
  // starts with the same bytes, then a one, then its event.
  const head = (await one(0, 0, 0)).slice(0, -1);
  const parts: BlobPart[] = [head, new Uint8Array(varint(EVENTS))];
  for (let position = 1; position <= EVENTS; position += 1) {
    parts.push((await one(position, TAGS, TAG_LEN)).slice(head.length + 1));
  }
  const write = await send("the largest write", await join(...parts));
  expect(write.status, write.text).toBe(200);
  expect(write.grew).toBeGreaterThan(4 * MIB);
  expect(write.grew).toBeLessThan(WRITE_BOUND);
  // Every event landed: the log's own answer, not the acknowledgement's.
  const again = await send("the largest write again", await join(...parts));
  expect(again.status, again.text).toBe(200);
  expect(again.text, "a re-delivery is not a first delivery").not.toBe(write.text);

  // The envelope's version, then the count of groups, one, then no guard.
  const version = head.slice(0, -2);
  expect([...head.slice(-2)]).toEqual([1, 0]);

  // One event's one tag, "0": a count of one, a length of one and the byte.
  const single = await one(EVENTS + 1, 1, 1);
  const at = single.findIndex(
    (byte, i) => byte === 1 && single[i + 1] === 1 && single[i + 2] === 0x30,
  );
  expect(at).toBeGreaterThan(0);
  // The group's events, after its guard: one event, of one tag.
  const event = (position: number) => one(position, 1, 1).then((body) => body.slice(head.length));
  const guarded = [await event(EVENTS + 2), await event(EVENTS + 3)];
  const full = [await event(EVENTS + 5), await event(EVENTS + 6)];
  // An event of no tags, without the count before it.
  const bare = (await one(EVENTS + 4, 0, 1)).slice(head.length + 1);

  // Each body at `n` of its unit, how many parts one unit is, and the unit's
  // bytes. The last has more events than a push may carry, so it never lands.
  const shapes: [string, number, number, (n: number) => Promise<ArrayBuffer>][] = [
    ["tags of one byte", 1, 2, (n) =>
      join(single.slice(0, at), bytes(...varint(n)), repeated([1, 0x30], n), single.slice(at + 3))],
    // A guard, one condition, a list; then items of one type and no tags; then
    // no boundary.
    ["a guard of many query items", 2, 4, (n) =>
      join(version, bytes(1, 1, 1, 1, ...varint(n)), repeated([1, 1, 0x54, 0], n), bytes(0), guarded[0])],
    // A guard; then conditions that match every event and have no boundary.
    ["a guard of many conditions", 1, 2, (n) =>
      join(version, bytes(1, 1, ...varint(n)), repeated([0, 0], n), guarded[1])],
    ["empty write groups", 1, 2, (n) =>
      join(version, bytes(...varint(n)), repeated([0, 0], n))],
  ];
  // The few parts beside the repeated one: a group, an event, its tag, a guard.
  const BESIDE = 8;
  for (const [name, each, , body] of shapes) {
    const most = await send(name, await body(Math.floor((PARTS - BESIDE) / each)));
    expect(most.status, `${name}: ${most.text}`).toBe(200);
  }
  for (const [name, , size, body] of shapes) {
    const cap = await send(name, await body(Math.floor((ALLOWANCE + BATCH - 400) / size)));
    expect(cap.status, `${name}: ${cap.text}`).toBe(413);
    // The count's refusal and not the cap's.
    expect(cap.text, name).toContain("parts exceeds");
  }

  // Both limits at once. No two parts are the same, because a repeated tag is
  // kept once. SQLite holds no row over 2 MB, so the store refuses each guard
  // after all of it has been decoded and encoded again: a `Stop`, a 400.
  const count = PARTS - BESIDE;
  const width = Math.floor((ALLOWANCE + BATCH - 400) / count) - 1;
  const distinct = new Uint8Array(count * (width + 1));
  for (let i = 0; i < count; i += 1) {
    distinct[i * (width + 1)] = width;
    let rest = i;
    for (let at = width; at > 0; at -= 1) {
      distinct[i * (width + 1) + at] = 0x30 + (rest % 10);
      rest = Math.floor(rest / 10);
    }
  }
  // A guard, one condition, a list of one item: its types, its tags. Then no
  // boundary.
  const list = bytes(...varint(count));
  const both: [string, ArrayBuffer][] = [
    ["one item of many tags", await join(version, bytes(1, 1, 1, 1, 1, 0), list, distinct, bytes(0), full[0])],
    ["one item of many types", await join(version, bytes(1, 1, 1, 1, 1), list, distinct, bytes(0, 0), full[1])],
  ];
  for (const [name, body] of both) {
    const answer = await send(name, body);
    expect(answer.status, `${name}: ${answer.text}`).toBe(400);
    expect(answer.text, name).toContain("too big");
  }

  const events = Math.floor((ALLOWANCE + BATCH - 400) / bare.length);
  const many = await send(
    "events of nothing",
    await join(head, bytes(...varint(events)), repeated([...bare], events)),
  );
  expect(many.status, many.text).toBe(413);
  expect(many.text).toContain("max_batch_events");
  console.log(`every push together grew ${grown}`);
});
