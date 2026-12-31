import { cloudflareTest } from "@cloudflare/vitest-pool-workers";
import { defineConfig } from "vitest/config";

// `worker-build` 0.10 emits `import source wasmModule from "./index_bg.wasm"`.
// Vite 8.4 rewrites that form into a read of the file through `node:fs`, which
// workerd has no host filesystem to answer, so every test that reaches the Worker
// fails. A plain default import of a `.wasm` file yields the same
// `WebAssembly.Module` here, and is what `worker-build` 0.8.5 wrote. Only the
// tests need this: `wrangler` bundles the build output as it is. `pre` puts it
// ahead of Vite's own transform.
const plainWasmImport = {
  name: "harness:plain-wasm-import",
  enforce: "pre" as const,
  transform(code: string, id: string) {
    if (!id.endsWith("/build/index_bg.js")) return undefined;
    const plain = code.replace(/^import source (?=\w+ from )/m, "import ");
    if (plain === code) {
      this.error("build/index_bg.js has no `import source`; drop this plugin");
    }
    return { code: plain, map: null };
  },
};

export default defineConfig({
  plugins: [
    plainWasmImport,
    cloudflareTest({
      wrangler: { configPath: "./wrangler.toml" },
    }),
  ],
  test: {
    // A rule that panics traps the wasm instance; the shim reinitialises it on
    // the next call, so rules run one at a time and never share an instance
    // mid-flight.
    fileParallelism: false,
    testTimeout: 60_000,
  },
});
