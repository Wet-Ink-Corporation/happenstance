// The failure path. A failing event-store rule panics, which kills the wasm
// instance, and the runner must still get the assertion's text and then a
// working Worker. No green run exercises that, so this one fails a rule on
// purpose (`/failing-rule/<name>` in worker.mjs).
//
// Rejects a harness that leaves `worker` 0.10's own panic hook or abort handler
// in place: either calls `abortIsolate`, which ends the local `workerd` process
// before the response leaves, and every later test with it. And one that
// suppresses both without rebuilding the instance, where every later call
// answers "Module terminated".

import { env } from "cloudflare:workers";
import { describe, expect, it } from "vitest";

const RULE = "append_returns_last_written_position";

function object(name: string) {
  return env.CONFORMANCE.get(env.CONFORMANCE.idFromName(name));
}

describe("a failing rule under local workerd", () => {
  it("reports its assertion, and the next object still runs", async () => {
    // Twice: a rebuilt instance must report its own failure too.
    for (const round of [1, 2]) {
      await expect(
        object(`failing-rule-${round}`).fetch(`https://harness/failing-rule/${RULE}`),
      ).rejects.toThrow(/Rust panic: panicked at .*suite.*the failing rule's storage/s);

      const healthy = await object(`after-failure-${round}`).fetch(`https://harness/rule/${RULE}`);
      expect(await healthy.text()).toBe("ran");
      expect(healthy.status).toBe(200);
    }
  });
});
