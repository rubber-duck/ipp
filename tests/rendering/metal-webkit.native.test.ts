import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { copyFile, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import test from "node:test";
import { pathToFileURL } from "node:url";
import { encodePng } from "../harness/images.js";
import { runNativeEnvironment } from "../harness/native.js";
import { assertWebKit } from "./scenarios/metal-webkit.js";

for (const recovery of [false, true]) {
  const product = resolve(
    "target",
    recovery ? "metal-host-instrumentation" : "metal-host",
  );
  test(`WKWebView renders into Metal with ${recovery ? "device recovery" : "the production Host"}`, {
    timeout: 90_000,
  }, async (context) => {
    // Keep both fixture files inside a single, narrowly scoped read root.
    const root = await mkdtemp(join(tmpdir(), "ipp-metal-webkit-"));
    context.after(() => rm(root, { recursive: true, force: true }));
    await copyFile(
      "examples/ios-gallery/web/signal.html",
      join(root, "signal.html"),
    );
    await copyFile(
      "tests/rendering/fixtures/metal-webkit/animation.html",
      join(root, "animation.html"),
    );
    const contract = (await import(
      pathToFileURL(join(product, "generated.js")).href
    )) as typeof import("@ipp/host-contract");
    await runNativeEnvironment(
      "metal-webkit",
      {
        executable: join(product, "ipp-metal-host"),
        schemaArtifact: join(product, "contract.bin"),
        workingDirectory: process.cwd(),
        extraArguments: [
          "--webkit",
          root,
          "--webkit-page",
          "gallery:signal",
          "signal.html",
          "--webkit-page",
          "test:animation",
          "animation.html",
          ...(recovery
            ? [
                "--webkit-fps",
                "60",
                "--simulate-device-recovery-after-frame",
                "240",
              ]
            : []),
        ],
        environment: { IPP_LOG: "info" },
        operationTimeoutMs: 40_000,
      },
      context.signal,
      async (environment) => {
        const host = await contract.IppHostClient.connectWebSocket(
          environment.url,
        );
        try {
          await assertWebKit(
            host as unknown as Parameters<typeof assertWebKit>[0],
            (name, frame) =>
              writeFile(
                join(environment.evidence.directory, `${name}.png`),
                encodePng(frame),
              ),
            { recovery, platform: "macos" },
          );
        } finally {
          await host.close();
        }
      },
    );
  });
}

test("WebKit rejects ambiguous selection and files outside the page root", async () => {
  const run = promisify(execFile);
  const executable = resolve("target/metal-host/ipp-metal-host");
  const root = resolve("examples/ios-gallery/web");
  const settings = { timeout: 10_000 };
  await assert.rejects(
    run(executable, ["--webkit-input"], settings),
    /--webkit-input requires --webkit/,
  );
  await assert.rejects(
    run(
      executable,
      [
        "--webkit",
        root,
        "--webkit-input",
        "--webkit-page",
        "webkit:input:1",
        "signal.html",
      ],
      settings,
    ),
    /Reserved WebKit input source prefix/,
  );
  for (const rate of ["0", "61", "1.5"]) {
    await assert.rejects(
      run(executable, ["--webkit-fps", rate], settings),
      /--webkit-fps requires an integer from 1 to 60/,
    );
  }
  await assert.rejects(
    run(executable, ["--webkit-fps", "60"], settings),
    /--webkit-fps requires --webkit/,
  );
  await assert.rejects(
    run(executable, ["--webkit", root, "--cef", ".", "."], settings),
    /choose one browser provider/,
  );
  await assert.rejects(
    run(
      executable,
      [
        "--webkit",
        root,
        "--webkit-page",
        "escape",
        "../../../tests/rendering/fixtures/native-cef/page.html",
      ],
      settings,
    ),
    /within the configured directory/,
  );
});
