import assert from "node:assert/strict";
import { readFile, writeFile } from "node:fs/promises";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import test, { suite, type TestContext } from "node:test";
import {
  runNativeEnvironment,
  type NativeEnvironmentContext,
} from "../harness/native.js";
import {
  exerciseGuiDensity,
  exerciseGuiLifecycle,
  exerciseGuiTransientRestore,
  type GuiContract,
  type GuiHost,
} from "./scenarios/gui-lifecycle.js";
import { exerciseGuiInput } from "./scenarios/gui-input.js";
import { exerciseGuiVirtualList } from "./scenarios/gui-virtual-list.js";
import { exerciseGuiFlow } from "./scenarios/gui-flow.js";
import { exerciseTextWidths } from "./scenarios/text-widths.js";
import { encodePng } from "../harness/images.js";

interface GeneratedHost extends GuiContract {
  IppHostClient: {
    connectWebSocket(
      url: string,
      options: { signal: AbortSignal },
    ): Promise<GuiHost>;
  };
}

async function generated(directory: string): Promise<GeneratedHost> {
  const contract = (await import(
    pathToFileURL(resolve(directory, "generated.js")).href
  )) as GeneratedHost;
  return contract;
}

async function fontBytes(name = "shure-tech-mono"): Promise<ArrayBuffer> {
  const font = await readFile(
    resolve(process.cwd(), `target/font-assets/${name}.ippf`),
  );
  return font.buffer.slice(
    font.byteOffset,
    font.byteOffset + font.byteLength,
  ) as ArrayBuffer;
}

/** Headless native WebSocket Host with GUI, without presentation. */
async function headless(
  name: string,
  signal: AbortSignal,
  scenario: (
    environment: NativeEnvironmentContext,
    host: GuiHost,
    contract: GeneratedHost,
  ) => Promise<void>,
) {
  const workspace = process.cwd();
  const profile = resolve(workspace, "target/integration-artifacts/native");
  const contract = await generated(
    resolve(workspace, "target/integration-artifacts/client"),
  );
  await runNativeEnvironment(
    name,
    {
      executable: resolve(
        profile,
        process.platform === "win32" ? "ipp-server.exe" : "ipp-server",
      ),
      schemaArtifact: resolve(profile, "contract.bin"),
      workingDirectory: workspace,
      operationTimeoutMs: 40_000,
      evidenceParent: resolve(
        workspace,
        "target/integration-artifacts/gui/native",
      ),
    },
    signal,
    async (environment) => {
      const host = await environment.track(
        contract.IppHostClient.connectWebSocket(environment.url, {
          signal: environment.signal,
        }),
      );
      await scenario(environment, host, contract);
    },
  );
}

/** Presenting native WebSocket Host whose root output renders through
 * GLES; captures and physical input use its presentation surface. */
async function presented(
  name: string,
  signal: AbortSignal,
  scenario: (
    environment: NativeEnvironmentContext,
    host: GuiHost,
    contract: GeneratedHost,
  ) => Promise<void>,
) {
  const workspace = process.cwd();
  const profile = resolve(workspace, "target/gles-host");
  const contract = await generated(profile);
  await runNativeEnvironment(
    name,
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
      closeTimeoutMs: 5_000,
      evidenceParent: resolve(
        workspace,
        "target/integration-artifacts/gui/gles",
      ),
    },
    signal,
    async (environment) => {
      const host = await environment.track(
        contract.IppHostClient.connectWebSocket(environment.url, {
          signal: environment.signal,
        }),
      );
      await scenario(environment, host, contract);
    },
  );
}

// Each case owns a Host, socket and evidence directory. Start the longest
// input scenario first and run the shorter cases alongside it, one at a time.
suite("Native GUI", { concurrency: 2 }, () => {
  test(
    "GUI pointer, keyboard and native text input route through native WebSocket/GLES",
    { timeout: 180_000 },
    guiInput,
  );
  test(
    "native flow spacing and cross alignment update completed GLES frames",
    { timeout: 120_000 },
    guiFlow,
  );
  test(
    "ordinary GUI declarations, batches, compare-and-set and persistence cross a real native connection",
    { timeout: 90_000 },
    guiLifecycle,
  );
  test(
    "text widths from the font conversion equal the runtime's layout",
    { timeout: 90_000 },
    textWidths,
  );
  test(
    "per-Canvas density and transient state restore present through native WebSocket/GLES",
    { timeout: 120_000 },
    presentedLifecycle,
  );
  test(
    "a 100000-item VirtualList scrolls, anchors and restores through native WebSocket/GLES",
    { timeout: 120_000 },
    guiVirtualList,
  );
});

async function guiFlow(context: TestContext) {
  await presented(
    "gui-flow",
    context.signal,
    async (environment, host, contract) => {
      const result = await environment.execute("gui flow", {}, () =>
        exerciseGuiFlow(host, contract, (name, frame) =>
          writeFile(
            resolve(environment.evidence.directory, `${name}.png`),
            encodePng(frame),
          ),
        ),
      );
      await environment.evidence.record("gui flow", result);
      assert.equal(result.frames, 3);
    },
  );
}

async function guiLifecycle(context: TestContext) {
  await headless(
    "gui-lifecycle",
    context.signal,
    async (environment, host, contract) => {
      const result = await environment.execute("gui lifecycle", {}, () =>
        exerciseGuiLifecycle(host, contract),
      );
      environment.evidence.record("gui lifecycle", result);
      assert.equal(result.batchApplied, 50);
      assert.equal(result.failedBatchApplied, 1);
      assert.equal(result.largeBatchApplied, 18);
      assert.equal(result.failedLargeBatchApplied, 18);
    },
  );
}

async function textWidths(context: TestContext) {
  const fonts = await Promise.all(
    [
      "saira-wide",
      "saira-text",
      "jetbrains-mono",
      "noto-sans",
      "lilita-one",
      "shure-tech-mono",
    ].map(async (name) => ({
      name,
      bytes: await fontBytes(name),
      metrics: JSON.parse(
        await readFile(
          resolve(process.cwd(), `target/font-assets/${name}.metrics.json`),
          "utf8",
        ),
      ),
    })),
  );
  await headless("text-widths", context.signal, async (environment, host) => {
    const result = await environment.execute("text widths", {}, () =>
      exerciseTextWidths(host, fonts),
    );
    environment.evidence.record("text widths", result);
  });
}

async function presentedLifecycle(context: TestContext) {
  const font = await fontBytes();
  await presented(
    "gui-presented-lifecycle",
    context.signal,
    async (environment, host, contract) => {
      const density = await environment.execute("gui density", {}, () =>
        exerciseGuiDensity(host, contract),
      );
      environment.evidence.record("gui density", density);
      const restored = await environment.execute(
        "gui transient restore",
        {},
        () => exerciseGuiTransientRestore(host, contract, font),
      );
      environment.evidence.record("gui transient restore", restored);
      assert.equal(restored.frames.restoredPixels, 0);
    },
  );
}

async function guiInput(context: TestContext) {
  const font = await fontBytes();
  await presented(
    "gui-input",
    context.signal,
    async (environment, host, contract) => {
      const result = await environment.execute("gui input", {}, () =>
        exerciseGuiInput(host, font, contract),
      );
      environment.evidence.record("gui input", result);
    },
  );
}

async function guiVirtualList(context: TestContext) {
  await presented(
    "gui-virtual-list",
    context.signal,
    async (environment, host, contract) => {
      const result = await environment.execute("gui virtual list", {}, () =>
        exerciseGuiVirtualList(host, contract),
      );
      environment.evidence.record("gui virtual list", result);
      assert.deepEqual(result.attached, [0, 10]);
      assert.ok(result.declaredAtOnce <= 14);
      assert.equal(result.frames.header, 0);
    },
  );
}
