// What one push holds in memory (#591), measured as the growth of the wasm
// instance's own memory; src/push_memory.rs says why that is the number.
//
// A write group can't be halved, so a group whose encoding is over the
// request's byte cap stops the edge that sent it. The allowance beside the
// payload used to be 1 MiB, which five events at the Durable Object's own tag
// ceiling pass.
//
// One object and one push, because the memory never shrinks: a second push in
// this isolate would measure nothing.
import { env } from "cloudflare:workers";
import { expect, it } from "vitest";

const MIB = 1024 * 1024;

// `PeerLimits::minimum`: the events a push may carry, and its payload bytes.
const EVENTS = 128;
const BATCH = 65_536;

// The most tags of the longest length that many events can carry and still fit
// the allowance: a body of 8.4 MB, just under the cap.
const TAGS = 255;
const TAG_LEN = 255;

// Serving a push takes about four times its body: 17 MB for one of 4.2 MB,
// 34 MB for this one, 67 MB for one of 16.8 MB, and 134 MB for the 33.7 MB that
// 128 events at 1,024 tags would be, when an isolate has 128 MB. That is why the
// allowance is not sized for the store's own tag ceiling. An under-count, as
// for a pull: what JavaScript holds is not in it (src/pull_memory.rs).
const BOUND = 48 * MIB;

// A postcard length: seven bits a byte, the low ones first.
function varint(value: number): number[] {
  const bytes: number[] = [];
  for (; value > 127; value = Math.floor(value / 128)) {
    bytes.push((value % 128) + 128);
  }
  return [...bytes, value];
}

it("a push of one heavily tagged group lands and holds a bounded amount", async () => {
  const stub = env.CONFORMANCE.get(env.CONFORMANCE.idFromName("push-memory"));
  const one = async (position: number) => {
    const response = await stub.fetch(
      `https://harness/push-memory/one/${position}/${TAGS}/${TAG_LEN}`,
    );
    const body = new Uint8Array(await response.arrayBuffer());
    expect(response.status, new TextDecoder().decode(body.slice(0, 200))).toBe(200);
    return body;
  };
  // A group of no events ends in its event count, a zero. Every group of one
  // starts with the same bytes, then a one, then its event.
  const head = (await one(0)).slice(0, -1);
  const parts: BlobPart[] = [head, new Uint8Array(varint(EVENTS))];
  for (let position = 1; position <= EVENTS; position += 1) {
    parts.push((await one(position)).slice(head.length + 1));
  }
  const body = await new Blob(parts).arrayBuffer();

  const response = await stub.fetch(`https://harness/push-memory/push/${BATCH}`, {
    method: "POST",
    body,
  });
  const answer = await response.text();
  const grew = Number(response.headers.get("x-grew"));
  console.log(
    `${EVENTS} events of ${TAGS} tags of ${TAG_LEN}: ${body.byteLength} bytes, ${response.status}, grew ${grew}`,
  );
  expect(response.status, answer).toBe(200);
  expect(grew).toBeGreaterThan(body.byteLength);
  expect(grew).toBeLessThan(BOUND);
});
