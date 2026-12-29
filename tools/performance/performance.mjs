/** Bundle opt-in benchmark scenarios; Python owns builds and execution. */
import { build } from "esbuild";
import { resolve } from "node:path";
import { readFile, writeFile } from "node:fs/promises";
import { execFileSync } from "node:child_process";
import { bundleSharedHost } from "../build/shared-host.mjs";
import { bundleBrowser } from "../build/helpers.mjs";

const [scenario, requestedOutput, contractDirectory] = process.argv.slice(2);
const output =
  requestedOutput ??
  resolve(
    process.env.IPP_BUILD_OUTPUT ?? "target/worker-profiling",
    `${scenario}.mjs`,
  );
const source = new Map([
  ["native-import", "tests/performance/native-import.ts"],
  ["mixed-import", "tests/performance/mixed-import.ts"],
  ["stress", "tests/performance/stress.ts"],
  ["lighting", "tests/profiling/lighting-profile.test.ts"],
  ["cockpit-surfaces", "tests/performance/cockpit-surfaces.ts"],
  ["metal-camera", "tests/performance/metal-camera.ts"],
  ["webgpu-camera", "tests/performance/metal-camera.ts"],
  ["gui-rendering", "tests/performance/metal-gallery.ts"],
  ["metal-gallery", "tests/performance/metal-gallery.ts"],
]).get(scenario);
if (source === undefined) throw new Error("Unknown performance scenario");
if (scenario === "cockpit-surfaces" || scenario === "gui-rendering") {
  const root = JSON.parse(await readFile("tsconfig.json", "utf8"));
  const paths = Object.fromEntries(
    Object.entries(root.compilerOptions.paths).map(([key, values]) => [
      key,
      values.map((value) => resolve(value)),
    ]),
  );
  if (scenario === "gui-rendering") {
    paths["@ipp/react"] = [resolve("packages/ipp-react/src/index.ts")];
    paths["@ipp/react/*"] = [resolve("packages/ipp-react/src/*.ts")];
  }
  paths["@ipp/host-contract"] = [resolve(contractDirectory, "generated.ts")];
  const configuration = `${output}.tsconfig.json`;
  await writeFile(
    configuration,
    JSON.stringify({
      extends: resolve("tsconfig.json"),
      compilerOptions: { noEmit: true, paths },
      include: [
        resolve(source),
        resolve(
          scenario === "gui-rendering"
            ? "tests/performance/drivers/native-gui-rendering.ts"
            : "tests/performance/scenarios/cockpit-surfaces.ts",
        ),
        resolve("examples/glsl.d.ts"),
      ],
    }),
  );
  execFileSync(
    process.execPath,
    ["node_modules/typescript/bin/tsc", "-p", configuration],
    { stdio: "inherit" },
  );
}
if (scenario === "gui-rendering") {
  await bundleSharedHost(
    "tools/performance/gui-client.mjs",
    output + ".client.mjs",
    "production",
  );
}
if (scenario === "stress")
  await bundleBrowser(
    resolve("tests/performance/pages/stress.ts"),
    resolve("target/stress-benchmark/fixture.js"),
  );
await build({
  entryPoints: [source],
  outfile: output,
  bundle: true,
  platform: "node",
  format: "esm",
  target: "node22",
  packages: "external",
});
