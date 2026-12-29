/** Run paired gallery windows on independently owned native Hosts. */
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { mkdir, readFile, readdir, writeFile } from "node:fs/promises";
import { cpus, loadavg, release } from "node:os";
import { join, resolve } from "node:path";
import { promisify } from "node:util";
import {
  galleryReadSources,
  galleryAssetProducts,
} from "../../tools/shared-host/gallery-assets.js";
import { inputBox } from "./fixtures/gui-input.js";
import {
  guiCases,
  isPacedInput,
  isScheduledInput,
} from "./scenarios/gui-cases.js";
import { runNativeEnvironment } from "../harness/native.js";
import {
  compareGuiRuns,
  type GuiComparisonRun,
} from "./scenarios/gui-comparison.js";
import type { GalleryBenchmarkConfig } from "./scenarios/gallery.js";

const config: Omit<GalleryBenchmarkConfig, "backend" | "repeat"> & {
  scene?: string;
  themes?: string[] | null;
  projections?: string[] | null;
  metal: string;
  gles: string;
  webgpu?: string;
  repetitions: number;
  renderer?: "metal" | "gles" | "webgpu" | "all";
} = JSON.parse(process.argv[2]!);
const output = resolve(config.output);
await mkdir(output, { recursive: true });

const hash = async (file: string) =>
  createHash("sha256")
    .update(await readFile(file))
    .digest("hex");
const assets: Record<string, string> = {};
const gui = config.scene === "gui-rendering";
for (const directory of gui
  ? ["target/font-assets", "target/gui-benchmark-drawings"]
  : galleryAssetProducts.map((name) => join("target", name))) {
  const entries = await readdir(directory, {
    recursive: true,
    withFileTypes: true,
  });
  for (const entry of entries.filter((entry) => entry.isFile())) {
    const path = join(entry.parentPath, entry.name);
    assets[path] = await hash(path);
  }
}
const ioRead = gui ? [] : galleryReadSources(resolve("target"));

const controller = new AbortController();
const interrupt = () => controller.abort();
process.once("SIGTERM", interrupt);
process.once("SIGINT", interrupt);
const failures: { backend: string; repeat: number; error: string }[] = [];
const runs: GuiComparisonRun[] = [];
const report = {
  config,
  assets,
  machine: { cpu: cpus()[0]?.model, os: release() },
  runs,
  failures,
  pipelineRun: process.env.IPP_PIPELINE_RUN,
};
const save = () =>
  writeFile(join(output, "report.json"), JSON.stringify(report, null, 2));

const cases = gui ? guiCases(config) : [undefined];
try {
  for (let repeat = 0; repeat < config.repetitions; repeat++) {
    const available: GalleryBenchmarkConfig["backend"][] = config.webgpu
      ? ["metal", "gles", "webgpu"]
      : ["metal", "gles"];
    const offset = repeat % available.length;
    const order = [...available.slice(offset), ...available.slice(0, offset)];
    for (const boardCase of repeat % 2 ? cases.toReversed() : cases) {
      for (const backend of order) {
        if (
          config.renderer &&
          config.renderer !== "all" &&
          backend !== config.renderer
        )
          continue;
        controller.signal.throwIfAborted();
        const product = resolve(config[backend]!);
        const executable = join(
          product,
          backend === "gles" ? "gles_host" : `ipp-${backend}-host`,
        );
        const schemaArtifact = join(product, "contract.bin");
        const finish = join(output, `${backend}-${repeat}`);
        await mkdir(finish, { recursive: true });
        const paced = !!boardCase && isPacedInput(boardCase.name);
        const production = paced || boardCase?.name === "world-orbit";
        const scheduled = !!boardCase && isScheduledInput(boardCase.name);
        const skipTrace =
          scheduled && process.env.IPP_GUI_SKIP_INPUT_TRACE === "1";
        const reactEdits =
          scheduled && process.env.IPP_GUI_INPUT_CLICKS
            ? Number(process.env.IPP_GUI_INPUT_CLICKS)
            : undefined;
        const inputTrace =
          paced && !skipTrace && boardCase?.projection === "canvas"
            ? join(
                finish,
                boardCase.theme +
                  "-" +
                  boardCase.name +
                  "-" +
                  randomUUID() +
                  "-pixels.csv",
              )
            : undefined;
        const identity = {
          executable: await hash(executable),
          contract: await hash(schemaArtifact),
          client: await hash(join(product, "generated.js")),
        };
        const before = loadavg();
        try {
          const run = await runNativeEnvironment(
            `${backend}-${repeat}`,
            {
              executable,
              schemaArtifact,
              workingDirectory: process.cwd(),
              evidenceParent: finish,
              readinessTimeoutMs: 30_000,
              operationTimeoutMs: 300_000,
              ...(gui ? { closeTimeoutMs: 15000 } : {}),
              environment: {
                IPP_LOG: "info",
                ...(inputTrace
                  ? {
                      IPP_PIXEL_TRACE: inputTrace,
                      IPP_PIXEL_ORIGIN: [inputBox.x + 6, inputBox.y + 6].join(
                        ",",
                      ),
                    }
                  : {}),
              },
              extraArguments: [
                ...(paced ? [] : ["--uncapped"]),
                ...(backend === "gles"
                  ? ["--egl-dir", config.eglDirectory]
                  : []),
                ...ioRead.flatMap(({ prefix, directory }) => [
                  "--io-read",
                  prefix,
                  directory,
                ]),
              ],
            },
            controller.signal,
            async (environment) => {
              const hostDirectory = join(
                environment.evidence.directory,
                "host-state",
              );
              await mkdir(hostDirectory);
              await writeFile(
                join(hostDirectory, "host.json"),
                JSON.stringify({
                  pid: environment.processId,
                  url: environment.url,
                  presentationUrl: environment.presentationUrl,
                  worktree: process.cwd(),
                  commit: config.source.revision,
                  contract: identity.contract,
                  client: product,
                  font: resolve("target/font-assets/shure-tech-mono.ippf"),
                  eglDirectory: config.eglDirectory,
                  log: join(
                    environment.evidence.directory,
                    "server-stderr.log",
                  ),
                  startedAt: new Date().toISOString(),
                  ioRead,
                }),
              );
              const { stdout, stderr } = await promisify(execFile)(
                process.execPath,
                [
                  production
                    ? import.meta.filename + ".client.mjs"
                    : resolve("tools/shared-host/shared-host.mjs"),
                  "run",
                  gui
                    ? "tests/performance/drivers/native-gui-rendering.ts"
                    : "tests/performance/drivers/native-gallery.ts",
                  JSON.stringify({
                    ...config,
                    boardCase,
                    inputTrace,
                    reactEdits,
                    presentedPointerEdges: paced,
                    backend,
                    repeat,
                    output: finish,
                    url: environment.url,
                    presentationUrl: environment.presentationUrl,
                  }),
                  "--host",
                  hostDirectory,
                  "--name",
                  `gallery-${backend}-${repeat}`,
                  "--out",
                  finish,
                  "--json",
                ],
                { signal: environment.signal, maxBuffer: 4 << 20 },
              );
              await writeFile(
                join(
                  gui ? environment.evidence.directory : finish,
                  "client-stderr.log",
                ),
                stderr,
              );
              const result = JSON.parse(stdout).report;
              const device =
                result.device?.renderer ?? result.device?.unmaskedRenderer;
              if (result.failures?.length && !device)
                throw new Error(JSON.stringify(result.failures));
              assert.ok(device, "No hardware renderer identity");
              if (backend === "webgpu") assert.match(device, /^Metal .+/);
              assert.doesNotMatch(
                device,
                /llvmpipe|softpipe|swiftshader|lavapipe|software/i,
              );
              return {
                backend,
                repeat,
                before,
                after: loadavg(),
                identity,
                ...(production && { reactMode: "production", inputTrace }),
                device,
                result,
                evidence: environment.evidence.directory,
              };
            },
          );
          runs.push(run.value);
          for (const failure of run.value.result.failures)
            failures.push({
              backend,
              repeat,
              error: `${failure.name}: ${failure.error}`,
            });
        } catch (error) {
          failures.push({ backend, repeat, error: String(error) });
        }
        await save();
      }
    }
  }
} finally {
  await save();
  if (gui)
    await writeFile(
      join(output, "comparison.csv"),
      compareGuiRuns(runs, config.instrumented),
    );
  process.removeListener("SIGTERM", interrupt);
  process.removeListener("SIGINT", interrupt);
}
assert.equal(
  failures.length,
  0,
  `Benchmark cases with missing evidence: ${JSON.stringify(failures)}`,
);
