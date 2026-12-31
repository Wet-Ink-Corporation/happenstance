// What one push holds in memory (#591), measured as the growth of the wasm
// instance's own memory; src/push_memory.rs says why that is the number.
//
// A write group can't be halved, so a group whose encoding is over the
// request's byte cap stops the edge that sent it. The allowance beside the
// payload used to be 1 MiB, which five events at the Durable Object's own tag
// ceiling pass.
//
// The two bodies are the largest write of 128 events a SQLite device sends, and
// tags of one byte at the cap, the most memory for its size that events took. A
// body built by hand can take more: one guard of 2.6 million parts took 143 MB.
// Nothing here bounds that; the route is behind the caller's authentication.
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

// Tags of one byte take about 16 times it, because the batch is decoded before
// anything counts its tags. This is what bounds the allowance: at 8 MiB such a
// body took 142 MB. An under-count, as for a pull: what JavaScript holds is not
// in it (src/pull_memory.rs), and neither is a second request.
const SHORT_TAGS_BOUND = 100 * MIB;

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

// In this order, in one isolate, because its memory never shrinks: the second
// push's growth is what it took past the first's.
it("a SQLite device's most heavily tagged write lands, and so do short tags", async () => {
  // A group of no events ends in its event count, a zero. Every group of one
  // starts with the same bytes, then a one, then its event.
  const head = (await one(0, 0, 0)).slice(0, -1);
  const parts: BlobPart[] = [head, new Uint8Array(varint(EVENTS))];
  for (let position = 1; position <= EVENTS; position += 1) {
    parts.push((await one(position, TAGS, TAG_LEN)).slice(head.length + 1));
  }
  const write = await push(await new Blob(parts).arrayBuffer());
  expect(write.status, write.text).toBe(200);
  expect(write.grew).toBeGreaterThan(4 * MIB);
  expect(write.grew).toBeLessThan(WRITE_BOUND);
  // Every event landed: the log's own answer, not the acknowledgement's.
  const again = await push(await new Blob(parts).arrayBuffer());
  expect(again.status, again.text).toBe(200);
  expect(again.text, "a re-delivery is not a first delivery").not.toBe(write.text);

  // One event's one tag, "0": a count of one, a length of one and the byte.
  // Repeated until the body is at the cap, which no honest client sends.
  const single = await one(EVENTS + 1, 1, 1);
  const at = single.findIndex(
    (byte, i) => byte === 1 && single[i + 1] === 1 && single[i + 2] === 0x30,
  );
  expect(at).toBeGreaterThan(0);
  const tags = Math.floor((ALLOWANCE + BATCH - single.length - 8) / 2);
  const run = new Uint8Array(tags * 2).map((_, i) => (i % 2 === 0 ? 1 : 0x30));
  const short = await push(
    await new Blob([
      single.slice(0, at),
      new Uint8Array(varint(tags)),
      run,
      single.slice(at + 3),
    ]).arrayBuffer(),
  );
  // Read whole and answered, so it was decoded and is not the cap's refusal.
  expect(short.status, short.text).toBe(200);
  expect(short.grew).toBeGreaterThan(write.grew);
  expect(write.grew + again.grew + short.grew).toBeLessThan(SHORT_TAGS_BOUND);
});
