import assert from "node:assert/strict";
import test from "node:test";
import { resolve } from "node:path";
import { runBrowserEnvironment } from "../harness/browser.js";
import { invoke } from "../harness/page-calls.js";

test("WebGPU orders mesh, sprite and Surface draws across Worlds and selects a shared shadow fallback", {
  timeout: 60_000,
}, async (context) => {
  await runBrowserEnvironment(
    "WebGPU ordered draws",
    {
      workspace: resolve(process.cwd()),
      build: {
        name: "webgpu",
        generatedModule: resolve("target/browser-build/webgpu/generated.js"),
        runtimeWasm: resolve("target/browser-build/webgpu/runtime.wasm"),
        contractArtifact: resolve("target/browser-build/webgpu/contract.bin"),
      },
      operationTimeoutMs: 30_000,
    },
    context.signal,
    async (environment) => {
      const result = await invoke(
        environment.page,
        `${environment.urls.origin}/dist/tests/rendering/pages/webgpu-camera.js`,
        "exercise",
        [
          {
            generatedModuleUrl: environment.urls.generated,
            workerScriptUrl: environment.urls.workerScript,
            wasmUrl: environment.urls.wasm,
          },
        ],
      );
      assert.ok(result);
      await environment.evidence.record("webgpu-camera", result);
    },
  );
});
