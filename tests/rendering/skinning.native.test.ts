import { resolve } from "node:path";
import test from "node:test";
import { runNativeEnvironment } from "../harness/native.js";
import { runBrowserEnvironment } from "../harness/browser.js";
import { invoke } from "../harness/page-calls.js";
import { exerciseSkeletonPalettes } from "./scenarios/skeleton-palettes.js";
import { recordCapture } from "../harness/evidence.js";

test("high skeleton ordinals deform through generated native client, WebSocket and GLES", {
  timeout: 120_000,
}, async (context) => {
  const workspace = process.cwd();
  const profile = resolve(workspace, "target/gles-host-instrumentation");
  await runNativeEnvironment(
    "skinning-high-ordinals",
    {
      executable: resolve(profile, "gles_host"),
      schemaArtifact: resolve(profile, "contract.bin"),
      workingDirectory: workspace,
      extraArguments: [
        "--egl-dir",
        process.env.IPP_EGL_LIBRARY_DIR ?? "/lib64",
      ],
      readinessTimeoutMs: 30_000,
      operationTimeoutMs: 90_000,
    },
    context.signal,
    async (native) => {
      await runBrowserEnvironment(
        "skinning-native-client",
        {
          workspace,
          build: {
            name: "render-instrumentation",
            generatedModule: resolve(profile, "generated.js"),
            contractArtifact: resolve(profile, "contract.bin"),
            runtimeWasm: resolve(
              workspace,
              "target/browser-build/render-instrumentation/runtime.wasm",
            ),
          },
        },
        context.signal,
        async (environment) => {
          const module = `${environment.urls.origin}/dist/tests/rendering/pages/skinning.js`;
          const call = <T>(name: string, args: readonly unknown[] = []) =>
            environment.execute(name, args, () =>
              invoke<T>(environment.page, module, name, args),
            );
          try {
            await call("initialize", [
              {
                generatedModuleUrl: environment.urls.generated,
                workerScriptUrl: environment.urls.workerScript,
                wasmUrl: environment.urls.wasm,
                nativeUrl: native.url,
                nativePresentationUrl: native.presentationUrl,
              },
            ]);
            await exerciseSkeletonPalettes(call, async (label) => {
              await call("capture", [label, 2]);
              await recordCapture(
                environment.page,
                module,
                environment.evidence.directory,
                new Set(),
                label,
                { canvasSelector: "#skinning-canvas" },
              );
            });
          } finally {
            await call("close");
          }
        },
      );
    },
  );
});
