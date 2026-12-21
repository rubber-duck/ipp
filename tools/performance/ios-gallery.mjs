/** Run the native gallery workload against a foreground UIKit Metal Host. */
import assert from "node:assert/strict";
import { execFile, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import {
  copyFile,
  mkdir,
  mkdtemp,
  readFile,
  writeFile,
} from "node:fs/promises";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { parseArgs, promisify } from "node:util";
import { pathToFileURL } from "node:url";
import { prepareGalleryAssets } from "./ios-gallery-assets.mjs";
import { decodePng } from "../../dist/tools/shared-host/png.js";

const { values } = parseArgs({
  options: {
    device: { type: "string" },
    simulator: { type: "string" },
    cases: { type: "string" },
    frames: { type: "string", default: "60" },
    repetitions: { type: "string", default: "3" },
    "bundle-id": { type: "string", default: "org.ipp.gallery.metal" },
    output: { type: "string", default: "target/performance/ios-gallery" },
  },
});
assert.ok(
  Boolean(values.device) !== Boolean(values.simulator),
  "Select one --device UDID or --simulator UDID",
);
const frames = Number(values.frames),
  repetitions = Number(values.repetitions);
assert.ok(
  Number.isSafeInteger(frames) &&
    frames > 0 &&
    Number.isSafeInteger(repetitions) &&
    repetitions > 0,
);
const run = promisify(execFile);
const root = process.cwd();
await mkdir(resolve(values.output), { recursive: true });
const output = await mkdtemp(
  join(resolve(values.output), values.simulator ? "simulator-" : "device-"),
);
console.log(output);
const device = values.device ?? values.simulator;
const bundle = values["bundle-id"];
const localPort = values.device ? 47682 : 47681;
const url = `ws://127.0.0.1:${localPort}`;
const signal = new AbortController();
const interrupt = () => signal.abort();
process.once("SIGINT", interrupt);
process.once("SIGTERM", interrupt);
const options = { signal: signal.signal, maxBuffer: 8 << 20 };
let proxy;
try {
  if (values.device) {
    await run(
      "xcrun",
      [
        "devicectl",
        "device",
        "info",
        "details",
        "--device",
        device,
        "--json-output",
        join(output, "device.json"),
      ],
      options,
    );
    for (const name of ["contract.bin", "metal.txt", "launch.json"]) {
      await run(
        "xcrun",
        [
          "devicectl",
          "device",
          "copy",
          "from",
          "--device",
          device,
          "--domain-type",
          "appDataContainer",
          "--domain-identifier",
          bundle,
          "--source",
          `Documents/${name}`,
          "--destination",
          join(output, name),
        ],
        options,
      );
    }
    proxy = spawn(
      "iproxy",
      ["--local", "--udid", device, `${localPort}:47681`],
      { stdio: "inherit", signal: signal.signal },
    );
    const failed = new Promise((_, reject) => {
      proxy.once("error", reject);
      proxy.once("exit", (code) =>
        reject(new Error(`USB forwarding exited: ${code}`)),
      );
    });
    await Promise.race([failed, delay(400)]);
  } else {
    const { stdout } = await run(
      "xcrun",
      ["simctl", "get_app_container", device, bundle, "data"],
      options,
    );
    for (const name of ["contract.bin", "metal.txt", "launch.json"])
      await copyFile(
        join(stdout.trim(), "Documents", name),
        join(output, name),
      );
  }
  const [gpu, mode] = (await readFile(join(output, "metal.txt"), "utf8"))
    .trim()
    .split("\n");
  assert.ok(
    gpu && ["ordinary", "instrumented"].includes(mode),
    "Missing active Metal renderer identity",
  );
  const launch = JSON.parse(
    await readFile(join(output, "launch.json"), "utf8"),
  );
  assert.equal(
    Number(launch.simulator),
    Number(Boolean(values.simulator)),
    "The running binary must match the selected device type",
  );
  const instrumented = mode === "instrumented";
  const product = join(output, "client");
  await mkdir(product);
  await run(
    "python3",
    ["tools/ipp.py", "_operation", "gallery-device-client", output],
    options,
  );
  const sdk = await import(pathToFileURL(join(product, "generated.js")).href);
  const requested = values.cases?.split(",");
  const { assetRoot, ioRead } = await prepareGalleryAssets(
    output,
    url,
    sdk,
    requested,
  );
  const contract = await readFile(join(output, "contract.bin"));
  assert.equal(sdk.SCHEMA_HASH, contract.readBigUInt64LE(8));
  const hash = (data) => createHash("sha256").update(data).digest("hex");
  const source = JSON.parse(
    await readFile(join(output, "source.json"), "utf8"),
  );
  const report = {
    source,
    simulator: Boolean(values.simulator),
    launch,
    device,
    gpu,
    mode,
    frames,
    repetitions,
    contractSha256: hash(contract),
    startedAt: new Date().toISOString(),
    runs: [],
  };
  const save = () =>
    writeFile(join(output, "report.json"), JSON.stringify(report, null, 2));
  await save();
  const hostDir = join(output, "host-state");
  await mkdir(hostDir);
  await writeFile(
    join(hostDir, "host.json"),
    JSON.stringify({
      pid: process.pid,
      url,
      worktree: root,
      assetRoot,
      commit: source.revision,
      client: product,
      font: resolve("target/font-assets/shure-tech-mono.ippf"),
      ioRead,
    }),
  );
  for (let repeat = 0; repeat < repetitions; repeat++) {
    const directory = join(output, `run-${repeat}`);
    await mkdir(directory);
    const config = {
      backend: "metal",
      repeat,
      instrumented,
      frames,
      minimumSampleMs: instrumented ? 0 : 5000,
      cases: values.cases?.split(","),
      url,
      output: directory,
      source,
    };
    const { stdout, stderr } = await run(
      process.execPath,
      [
        "tools/shared-host/shared-host.mjs",
        "run",
        "tests/performance/drivers/native-gallery.ts",
        JSON.stringify(config),
        "--host",
        hostDir,
        "--name",
        `ios-gallery-${repeat}`,
        "--out",
        directory,
        "--json",
      ],
      { ...options, timeout: 600000 },
    );
    await writeFile(join(directory, "client.log"), stderr);
    const result = JSON.parse(stdout).report;
    report.runs.push(result);
    await save();
    assert.deepEqual(result.failures, []);
    for (const item of result.runs) {
      const { pixels, width, height } = decodePng(
        await readFile(join(directory, item.capture)),
      );
      const colors = new Set();
      for (let y = Math.floor(height / 4); y < (height * 3) / 4; y += 8) {
        for (let x = Math.floor(width / 4); x < (width * 3) / 4; x += 8) {
          const i = 4 * (y * width + x);
          colors.add((pixels[i] << 16) | (pixels[i + 1] << 8) | pixels[i + 2]);
        }
      }
      assert.ok(
        colors.size >= 16,
        `${item.name}: flat center of completed gallery frame`,
      );
      item.sampledCenterColors = colors.size;
      if (instrumented) {
        const { gpu } = JSON.parse(
          await readFile(join(directory, item.profile), "utf8"),
        );
        const durations = gpu.records
          .filter(
            (r) =>
              r.scope === "frame" &&
              r.availability.status === "available" &&
              r.availability.unit === "nanoseconds",
          )
          .map((r) => Number(r.availability.duration) / 1e6)
          .sort((a, b) => a - b);
        const percentile = (fraction) =>
          durations.length
            ? durations[Math.ceil(durations.length * fraction) - 1]
            : null;
        item.metalGpu = {
          capability: gpu.capability,
          samples: durations.length,
          total: gpu.records.length,
          dropped: String(gpu.droppedRecords),
          medianMs: percentile(0.5),
          p95Ms: percentile(0.95),
        };
      }
    }
    await save();
  }
} finally {
  proxy?.kill();
  process.removeListener("SIGINT", interrupt);
  process.removeListener("SIGTERM", interrupt);
}
