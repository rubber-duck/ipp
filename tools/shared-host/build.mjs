/**
 * Build the shared-host command: cli.ts bundled with React and the IPP
 * client packages from source, plus the input identities the launcher uses
 * to rebuild it when the sources change.
 */
import { createHash } from "node:crypto";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { resolve } from "node:path";
import { bundleSharedHost } from "../build/shared-host.mjs";
import { artifact, workspace } from "../build/helpers.mjs";

const output =
  process.env.IPP_BUILD_OUTPUT ?? resolve(workspace, "target/shared-host");
await mkdir(output, { recursive: true });
const bundle = resolve(output, "cli.mjs");
const result = await bundleSharedHost(
  "tools/shared-host/cli.ts",
  bundle,
  "development",
);
const worker = resolve(output, "input-worker.mjs");
const inputWorker = await bundleSharedHost(
  "tools/shared-host/input-worker.ts",
  worker,
  "production",
);
const inputs = [];
for (const path of new Set([
  ...Object.keys(result.metafile.inputs),
  ...Object.keys(inputWorker.metafile.inputs),
  "tools/shared-host/build.mjs",
  "tools/build/shared-host.mjs",
  "package.json",
  "package-lock.json",
  "tsconfig.json",
  ".node-version",
])) {
  const bytes = await readFile(resolve(workspace, path));
  inputs.push([path, createHash("sha256").update(bytes).digest("hex")]);
}
await writeFile(resolve(output, "inputs.json"), JSON.stringify(inputs));
await writeFile(
  resolve(output, "build-report.json"),
  `${JSON.stringify({ scope: "Shared development Host command", artifacts: [await artifact(bundle), await artifact(worker)] }, null, 2)}\n`,
);
