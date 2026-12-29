import assert from "node:assert/strict";
import test from "node:test";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import type { HostContract, HostState } from "../../tools/shared-host/host.js";
import { runNativeEnvironment } from "../harness/native.js";

const execute = promisify(execFile);

for (const [part, command, minimumFrames] of [
  ["spatial", "spatial", 3],
  ["camera", "camera", 4],
  ["framing", "framing", 5],
  ["carousel", "carousel", 13],
  ["quality", "quality", 8],
  ["presentation", "exercise", 17],
  ["wheel", "wheel", 3],
  ["forms", "forms", 6],
  ["browser-webkit", "browser", 6],
  ["browser-cef", "browser", 6],
] as const) {
  const webkit = part === "browser-webkit";
  for (const [label, args] of [
    ["wide", []],
    ...(part === "framing" || command === "browser"
      ? []
      : [["narrow", ["narrow"]] as const]),
    ...(part === "spatial"
      ? ([
          ["ultrawide", ["ultrawide"]],
          ["portrait", ["portrait"]],
        ] as const)
      : []),
    ...(part === "quality" ? [["hidpi", ["hidpi"]] as const] : []),
  ] as const) {
    // Each viewport owns its Host, budget and cleanup; one slow layout fails alone.
    test(`native cockpit ${part} ${label} routes projected controls and releases its Worlds`, {
      skip: command === "browser" && process.platform !== "darwin",
      timeout: 420_000,
    }, async (context) => {
      const workspace = process.cwd();
      const product = resolve(
        webkit ? "target/metal-host" : "target/gles-host",
      );
      const eglDirectory = process.env.IPP_EGL_LIBRARY_DIR ?? "/lib64";
      const ioRead = [
        { prefix: "ipp-gallery://assets/", directory: resolve("target") },
      ];
      await runNativeEnvironment(
        `native-cockpit-${part}-${label}`,
        {
          executable: join(product, webkit ? "ipp-metal-host" : "gles_host"),
          schemaArtifact: join(product, "contract.bin"),
          workingDirectory: workspace,
          readinessTimeoutMs: 30_000,
          operationTimeoutMs: 360_000,
          closeTimeoutMs: 5_000,
          extraArguments: [
            ...(webkit
              ? [
                  "--webkit",
                  resolve("target/cef-demo-pages"),
                  "--webkit-input",
                  "--webkit-https",
                  "--webkit-fps",
                  "60",
                ]
              : ["--egl-dir", eglDirectory]),
            ...(part === "browser-cef"
              ? [
                  "--cef",
                  resolve("target/cef-engine"),
                  resolve("target/cef-demo-pages"),
                ]
              : []),
            ...ioRead.flatMap(({ prefix, directory }) => [
              "--io-read",
              prefix,
              directory,
            ]),
          ],
        },
        context.signal,
        async (environment) => {
          const directory = environment.evidence.directory;
          const stateDirectory = join(directory, "shared-host");
          await mkdir(stateDirectory);
          const contract = (await import(
            pathToFileURL(join(product, "generated.js")).href
          )) as HostContract;
          const host: HostState = {
            pid: process.pid,
            ...(command === "browser"
              ? { nativeHtml: webkit ? "webkit" : "cef" }
              : {}),
            url: environment.url,
            presentationUrl: environment.presentationUrl!,
            worktree: workspace,
            commit: "integration-harness",
            contract: contract.SCHEMA_HASH.toString(16),
            client: product,
            font: resolve("target/font-assets/shure-tech-mono.ippf"),
            eglDirectory,
            log: join(directory, "server-stderr.log"),
            startedAt: new Date().toISOString(),
            ioRead,
          };
          await writeFile(
            join(stateDirectory, "host.json"),
            JSON.stringify(host),
          );
          const observer = await environment.track(
            contract.IppHostClient.connectWebSocket(environment.url),
          );
          const reply = await execute(
            process.execPath,
            [
              resolve("tools/shared-host/shared-host.mjs"),
              "run",
              "tests/gallery/drivers/native-cockpit.ts",
              command,
              ...args,
              ...(part === "quality"
                ? ["diagnostics", environment.url, environment.presentationUrl!]
                : []),
              "--name",
              `native-cockpit-${part}-${label}`,
              "--host",
              stateDirectory,
              "--out",
              join(directory, label),
              "--json",
            ],
            { cwd: workspace, signal: environment.signal, maxBuffer: 16 << 20 },
          );
          await writeFile(
            join(directory, `cockpit-${label}.json`),
            reply.stdout,
          );
          const result = JSON.parse(reply.stdout) as {
            report: { failure?: string; frames: string[] };
            files: string[];
          };
          assert.equal(result.report.failure, undefined, result.report.failure);
          assert.ok(result.report.frames.length >= minimumFrames);
          assert.equal(result.files.length, result.report.frames.length);
          assert.deepEqual(
            await observer.listWorlds(),
            [],
            "the application and all scene Worlds are retired",
          );
        },
      );
    });
  }
}
