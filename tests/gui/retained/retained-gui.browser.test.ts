import test from "node:test";
import { resolve } from "node:path";
import { runBrowserEnvironment } from "../../harness/browser.js";
import { invoke } from "../../harness/page-calls.js";
import { exerciseGlyphReuse } from "./scenarios/retained-gui.js";
import {
  retainedPixels,
  runRetainedGui,
} from "./support/retained-gui-environment.js";

test("retained text and GUI shapes stay bounded, evict under atlas pressure and match analytic frames", {
  timeout: 600000,
}, async (context) => {
  await runRetainedGui(
    context.signal,
    4,
    resolve("target/integration-artifacts/retained-gui"),
  );
});

test("WebGPU reuses printable glyphs across completed terminal frames", {
  timeout: 60_000,
}, async (context) => {
  const directory = resolve("target/browser-build/webgpu");
  await runBrowserEnvironment(
    "WebGPU glyphs",
    {
      workspace: process.cwd(),
      rendering: true,
      deviceScaleFactor: 1,
      crossOriginIsolation: true,
      build: {
        name: "webgpu",
        generatedModule: resolve(directory, "generated.js"),
        runtimeWasm: resolve(directory, "runtime.wasm"),
        contractArtifact: resolve(directory, "contract.bin"),
      },
    },
    context.signal,
    async ({ page, urls, evidence }) => {
      const module = urls.origin + "/target/surface-build/fixture.js";
      const call = <T>(name: string, args: readonly unknown[] = []) =>
        invoke<T>(page, module, name, args);
      try {
        await call("initialize", [
          {
            generatedModuleUrl: urls.generated,
            workerScriptUrl: urls.workerScript,
            wasmUrl: urls.wasm,
          },
        ]);
        await evidence.record(
          "glyphs",
          await exerciseGlyphReuse(call, (label) =>
            retainedPixels(page, module, label),
          ),
        );
      } finally {
        await call("close");
      }
    },
  );
});
