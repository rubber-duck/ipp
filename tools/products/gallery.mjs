/** Build the maintained render fixtures, viewer, or standalone release site. */
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { resolve } from "node:path";
import { buildGallerySite } from "../build/gallery-site.mjs";

import {
  artifact,
  bundleBrowser,
  exportBuiltin,
  loadFixtureGenerators,
  workspace,
} from "../build/helpers.mjs";
const selection = process.argv[2];
if (!["application", "fixtures", "site", "assets"].includes(selection))
  throw new Error("Expected application, fixtures, site or assets");
const output =
  process.env.IPP_BUILD_OUTPUT ??
  resolve(
    workspace,
    selection === "site"
      ? "target/gallery-site"
      : selection === "assets"
        ? "target/gallery-assets"
        : "target/gallery-build",
  );
await mkdir(output, { recursive: true });

const renderContract = resolve(
  workspace,
  process.env.IPP_BROWSER_DISTRIBUTION ?? "target/browser-build/render",
  "contract.bin",
);

// Workspace installs share node_modules between worktrees. Resolve every public
// React entry from this worktree's matching package so contexts never mix products.
const reactDirectory = resolve(workspace, "packages/ipp-react");
const reactExports = JSON.parse(
  await readFile(resolve(reactDirectory, "package.json"), "utf8"),
).exports;
function bundleGallery(entry, destination, environment = "production") {
  const reactAliases = Object.fromEntries(
    Object.entries(reactExports).map(([entry, conditions]) => [
      `@ipp/react${entry === "." ? "" : entry.slice(1)}`,
      resolve(
        reactDirectory,
        environment === "development"
          ? conditions.development
          : conditions.default,
      ),
    ]),
  );
  return bundleBrowser(entry, destination, environment, {
    alias: {
      ...reactAliases,
      "@ipp/host-contract": resolve(renderContract, "../generated.js"),
    },
  });
}

if (selection === "assets") {
  const meshModule = await loadFixtureGenerators(
    resolve(workspace, "examples/demos/assets/cube-mesh.ts"),
  );
  const mesh = Buffer.from(meshModule.createCubeMesh());
  await writeFile(resolve(output, "cube.mesh"), mesh);
  // Markers use the Light transform directly: local -Z is the emission direction.
  // Transform authored streams once, retaining the Rust recipe's topology/UVs.
  for (const [name, recipe] of [
    ["spot", "ipp://mesh/cone?radius=0.3&height=0.7"],
    ["sun", "ipp://mesh/plane?size=2&normalLength=1&stroke=0.06"],
  ]) {
    const bytes = await exportBuiltin("mesh", recipe);
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    const streams = view.getUint32(16, true);
    let offset = 20 + streams * 8;
    for (let stream = 0; stream < streams; stream++) {
      const semantic = view.getUint8(20 + stream * 8);
      const length = view.getUint32(24 + stream * 8, true);
      if (semantic === 0 || semantic === 4) {
        for (let vertex = offset; vertex < offset + length; vertex += 12) {
          const x = view.getFloat32(vertex, true);
          const y = view.getFloat32(vertex + 4, true);
          const z = view.getFloat32(vertex + 8, true);
          const point =
            name === "spot"
              ? [x, -z, y - (semantic === 0 ? 0.35 : 0)]
              : [-x, y, -z];
          point.forEach((value, axis) =>
            view.setFloat32(vertex + axis * 4, value, true),
          );
        }
      }
      offset += length;
    }
    await writeFile(resolve(output, `${name}-marker.mesh`), bytes);
  }
} else if (selection === "site") {
  await buildGallerySite(output);
} else if (selection === "fixtures") {
  await Promise.all([
    bundleGallery(
      resolve(workspace, "tests/rendering/pages/render.ts"),
      resolve(output, "fixture.js"),
      "development",
    ),
    bundleGallery(
      resolve(workspace, "tests/rendering/pages/render.ts"),
      resolve(output, "fixture-production.js"),
    ),
    bundleGallery(
      resolve(workspace, "tests/gallery/pages/application.ts"),
      resolve(output, "application-browser-helper.js"),
    ),
    bundleGallery(
      resolve(workspace, "tests/gallery/pages/frame-rate.ts"),
      resolve(output, "frame-rate-browser-helper.js"),
    ),
    ...["development", "production"].map((mode) =>
      bundleGallery(
        resolve(workspace, "tests/rendering/pages/ready-geometry.tsx"),
        resolve(output, `ready-geometry-${mode}.js`),
        mode,
      ),
    ),
  ]);
  await writeFile(
    resolve(output, "replacement.mesh"),
    await exportBuiltin("mesh", "ipp://mesh/cube?width=1&height=2&length=2"),
  );
  await writeFile(
    resolve(output, "replacement.texture"),
    await exportBuiltin(
      "texture",
      "ipp://texture/checkerboard?width=64&height=64&cellsX=8&cellsY=8",
    ),
  );
  const artifacts = await Promise.all(
    [
      "fixture.js",
      "fixture-production.js",
      "application-browser-helper.js",
      "frame-rate-browser-helper.js",
      "ready-geometry-development.js",
      "ready-geometry-production.js",
      "replacement.mesh",
      "replacement.texture",
    ].map((name) => artifact(resolve(output, name))),
  );
  await writeFile(
    resolve(output, "fixture-report.json"),
    `${JSON.stringify({ artifacts }, null, 2)}\n`,
  );
} else {
  await bundleGallery(
    resolve(workspace, "examples/demos/main.tsx"),
    resolve(output, "demos.js"),
  );

  await bundleGallery(
    resolve(workspace, "examples/demos/cartoon-controls/browser.tsx"),
    resolve(output, "cartoon-controls.js"),
  );

  const artifacts = await Promise.all([
    artifact(resolve(output, "demos.js")),
    artifact(resolve(output, "cartoon-controls.js")),
    ...["cube.mesh", "spot-marker.mesh", "sun-marker.mesh"].map((name) =>
      artifact(resolve(workspace, "target/gallery-assets", name)),
    ),
  ]);
  await writeFile(
    resolve(output, "application-report.json"),
    `${JSON.stringify(
      {
        scope:
          "Native GUI application and React scenes to generated client to WASM to Rust WebGPU or WebGL",
        mesh: { format: "IPPM", version: 1, vertices: 24, indices: 36 },
        artifacts,
      },
      null,
      2,
    )}\n`,
  );

  console.log(
    "Built the render fixture and the Geometry, Lighting/Picking/Animation Hierarchy/LookAt and Particles scenes.",
  );
}
