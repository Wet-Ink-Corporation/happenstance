// What the deployed leg treats as Cloudflare still propagating a fresh Worker,
// and how long it waits that out. Its own module so that
// test/platform-miss.test.ts can pin both without a deployment.
//
// Cloudflare's own answers while a fresh Worker is still landing. The first
// two are raised before any harness or adapter code runs; the third can cut a
// rule off part way. None of them is a rule's verdict, and a retry goes to a
// fresh object, so no partial state from the cut request is replayed into it:
// - `500 Worker not found.`, which the first deployed run saw on two rules that
//   pass everywhere else;
// - a `404` HTML page headed "There is nothing here yet", which a run on PR #36
//   (37470989256, attempt 1) got on the rule listing one request after the
//   readiness probe had seen a 200;
// - `500 Durable Object reset because its code was updated.`, which the
//   runtime raises when a rolling deploy replaces the object's code under an
//   in-flight request. Runs on PR #44 and PR #46 (37580786041, job
//   112659800922, `nothing_below_an_observed_position_appears_later`) got it
//   on one rule each; the request was cut before the rule's result existed,
//   which is why the retry needs a fresh object rather than the same one;
// - a `500` HTML page carrying Cloudflare's error code 1104, "Script not
//   found", which a run on PR #217 (38076989779, job 114285992747) got on the
//   rule listing after the readiness probe had seen a 200 and one 404 retry.
//   Matched on the code's own element, which only Cloudflare's error page
//   carries.
// Matched exactly. The harness's own 404s (`no such rule`, `no route …`,
// `expected /do/…`) are plain text and never match, so a rule's own failure (a
// panic, an unknown rule, a harness fault) is never retried and the strict
// failure list stays strict.
//
// tests/sqlite_round_trip/http.rs has the Rust twin, and
// platform-miss-samples.txt holds the two together: add a sample there with any
// signature added here.
export function isPlatformMiss(status, body) {
  return (
    (status === 500 && body.trim() === "Worker not found.") ||
    (status === 404 && body.includes("<h1>There is nothing here yet</h1>")) ||
    (status === 500 && body.trim() === "Durable Object reset because its code was updated.") ||
    (status === 500 && body.includes('<span class="cf-error-code">1104</span>'))
  );
}

// The two reset throws the deployed leg recorded (#356, ADR-0100), exact, keyed
// by cause. Each kills the object's isolate with the store inside it, so no
// adapter error is ever built and the adapter's `Classify` never sees one; only
// a stub caller does, as a rejected `stub.fetch()`, which worker.mjs returns as
// `500 <message>`. The owner's reading (wi-021b4f, #369) is `Split`: in both
// cases a smaller batch landed. The label commits no runner to anything. A
// batch of one cannot be split, and a CPU reset can be caused by another
// request on the same object; the crate's README says so.
//
// Not a platform miss: a reset is never retried away. In the strict leg a reset
// on a call at or under the declared ceiling is ADR-0100's falsifier and stays
// red. The code-update reset above is a deploy artefact a smaller batch does not
// fix, so it is not here.
export const OBJECT_RESETS = {
  "storage-timeout": "Durable Object storage operation exceeded timeout which caused object to be reset.",
  "cpu-limit": "Durable Object exceeded its CPU time limit and was reset.",
};

// "storage-timeout" | "cpu-limit" | null. An exact match on a trimmed 500 body,
// as isPlatformMiss's, so an unrecognised text fails closed: it prints as a
// plain `[500]` line, never as a false `Split`.
export function objectReset(status, body) {
  if (status !== 500) {
    return null;
  }
  const text = body.trim();
  for (const [cause, reset] of Object.entries(OBJECT_RESETS)) {
    if (text === reset) {
      return cause;
    }
  }
  return null;
}

// What a recognised reset adds to the line that reports it.
export function resetSuffix(status, body) {
  const cause = objectReset(status, body);
  return cause === null ? "" : `  (object reset: ${cause}, class=Split)`;
}

export const LISTING_ATTEMPTS = 6;
export const LISTING_DELAY_MS = 10_000;

// The listing and the probe touch no rule, so they wait out propagation a little
// longer than a rule does: up to LISTING_ATTEMPTS attempts, LISTING_DELAY_MS
// apart, each retry said so, the last answer returned as it came. `call`,
// `pause` and `log` are the caller's, so a test drives this without a network
// or a clock.
export async function callPastPropagation(call, object, route, { pause, log }) {
  let result = await call(object, route);
  for (
    let attempt = 2;
    attempt <= LISTING_ATTEMPTS && isPlatformMiss(result.status, result.body);
    attempt += 1
  ) {
    log(`retry ${route} (attempt ${attempt})  [${result.status}] platform miss`);
    await pause(LISTING_DELAY_MS);
    result = await call(object, route);
  }
  return result;
}

// How the deployed leg prints a failure it does not retry: the status, then the
// first line of the body, which is how a rule's own failure reports itself. An
// HTML page (a body that opens with markup) is the edge's answer rather than
// the harness's, and its first line is a doctype that says nothing, so it is
// named by its `<title>` instead, whitespace collapsed and entities left as
// sent. PR #51's deployed run met one such 500 and printed only
// `<!DOCTYPE html>`; this is what the next one prints. Naming a page does not
// make it retryable: only `isPlatformMiss` decides that, so the strict failure
// list stays strict. A recognised object reset is labelled with its cause and
// `class=Split` (objectReset), and is still a failure.
export function failureLine(status, body) {
  if (body.trimStart().startsWith("<")) {
    const title = /<title[^>]*>([\s\S]*?)<\/title>/i.exec(body);
    const text = title === null ? "" : title[1].replace(/\s+/g, " ").trim();
    if (text.length > 0) {
      return `[${status}] ${text}  (HTML page)`;
    }
  }
  return `[${status}] ${body.split("\n")[0]}${resetSuffix(status, body)}`;
}
