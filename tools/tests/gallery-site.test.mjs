/** Exercise only the published files through HTTP, the real worker and both browser renderers. */
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { mkdir, mkdtemp, readFile, writeFile } from "node:fs/promises";
import { extname, resolve, sep } from "node:path";
import { promisify } from "node:util";
import { gzip } from "node:zlib";
import test from "node:test";
import { chromium } from "playwright";
import { browserLaunchOptions } from "../build/browser-options.mjs";

const compress = promisify(gzip);
const site = resolve("target/gallery-site");
const evidenceRoot = resolve("target/integration-artifacts/gallery-site");
const mime = {
  ".html": "text/html; charset=utf-8",
  ".css": "text/css",
  ".js": "text/javascript",
  ".mjs": "text/javascript",
  ".wasm": "application/wasm",
  ".json": "application/json",
};

async function serveSite(prefix, { holdFonts = false } = {}) {
  const requests = [];
  const fonts = Promise.withResolvers();
  if (!holdFonts) fonts.resolve();
  const server = createServer(async (request, response) => {
    const path = decodeURIComponent(
      new URL(request.url, "http://localhost").pathname,
    );
    try {
      assert.ok(path.startsWith(prefix), `Request escaped the site: ${path}`);
      const file = resolve(
        site,
        path.slice(prefix.length) + (path.endsWith("/") ? "index.html" : ""),
      );
      assert.ok(file.startsWith(site + sep));
      const bytes = await readFile(file);
      if (extname(file) === ".ippf") await fonts.promise;
      // Match Pages' automatic gzip and weak validators. Recovery from an
      // explicit eviction remains a separate runtime concern, outside packaging.
      const compressed =
        bytes.length > 256 &&
        request.headers["accept-encoding"]?.includes("gzip");
      const body = compressed ? await compress(bytes) : bytes;
      response.writeHead(200, {
        "Content-Type": mime[extname(file)] ?? "application/octet-stream",
        "Content-Length": body.length,
        "Cache-Control": "max-age=600",
        ETag: `${compressed ? "W/" : ""}"${createHash("sha256").update(bytes).digest("hex")}"`,
        ...(compressed
          ? { "Content-Encoding": "gzip", Vary: "Accept-Encoding" }
          : {}),
      });
      response.end(body);
      requests.push({ path, status: 200 });
    } catch {
      requests.push({ path, status: 404 });
      response.writeHead(404);
      response.end();
    }
  });
  await new Promise((done, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", done);
  });
  return {
    url: `http://127.0.0.1:${server.address().port}${prefix}`,
    requests,
    /** Fonts are answered from now on. */
    releaseFonts: fonts.resolve,
    async close() {
      const closed = new Promise((done) => server.close(done));
      server.closeAllConnections();
      await closed;
    },
  };
}

async function captureScene(page, options = {}) {
  return page.evaluate(async ({ waitForRendererLabel, fontChange }) => {
    const handle = window.ippDemoCanvas;
    if (!handle) throw new Error("Gallery did not expose its live canvas");
    const output = window.ippDemoApplication.sceneOutput;
    const client = handle.client;
    const deadline = performance.now() + 60_000;
    for (;;) {
      await window.ippDemoApplication.flush();
      await handle.flush();
      const state = await client.inspect();
      const { shell } = await window.ippDemoApplication.inspectApplication();
      const button = shell.entities.find(
        (entity) => entity.metadata.symbolicId === "demo-controls-toggle",
      );
      const fields = (name) =>
        button.components.find(
          (component) => component.component === client.components[name].id,
        ).fields;
      const font = {
        key: window.ippDemoApplication.options.font,
        source: fields("GuiFont").source,
        button: String(button.id),
        width: fields("CanvasBounds").width,
      };
      if (fontChange) {
        const { key, previousWidth, initialFont } = fontChange;
        const originalWidth = Math.abs(font.width - initialFont.width) < 0.1;
        if (
          font.key !== key ||
          !font.source.endsWith(`/${key}.ippf`) ||
          Math.abs(font.width - previousWidth) <= 2 ||
          originalWidth !== (key === initialFont.key)
        ) {
          if (performance.now() >= deadline)
            throw new Error(
              `Gallery font layout did not settle for ${key}: ${JSON.stringify(font)}`,
            );
          await client.waitForFrame(state.tick);
          continue;
        }
      }
      const cockpit =
        window.ippDemoApplication.sceneId === "cockpit"
          ? await window.ippDemoApplication.inspect()
          : undefined;
      const resources = [
        ...state.resources,
        ...shell.resources,
        ...(cockpit?.panels.flatMap((panel) => panel.resources) ?? []),
      ];
      const failed = resources.find((resource) => resource.status === "failed");
      if (failed) throw new Error(`${failed.source}: ${failed.error}`);
      if (resources.every((resource) => resource.status === "loaded")) {
        if (state.renderDiagnostics.length)
          throw new Error(JSON.stringify(state.renderDiagnostics));
        const focusedPanel =
          cockpit?.panels[Math.round(cockpit.options.carousel)];
        const frame = await handle.capture({
          afterOutputs: [
            ...window.ippDemoApplication.frameOutputs,
            ...(focusedPanel
              ? [{ kind: "canvas", world: focusedPanel.world }]
              : []),
          ],
        });
        const source = frame.sources.find(
          (source) =>
            source.output.entity === output.entity &&
            source.output.world.id === output.world.id &&
            source.output.world.incarnation === output.world.incarnation,
        );
        if (!source || source.tick < state.tick)
          throw new Error("Capture predates the inspected World");
        const { width, height } = frame.view.binding.viewport;
        const pixels = new Uint8ClampedArray(frame.pixels);
        let foreground = 0;
        let fallbackRed = 0;
        let blueInk = 0;
        for (let offset = 0; offset < pixels.length; offset += 4) {
          if (
            pixels[offset] > 240 &&
            pixels[offset + 1] < 16 &&
            pixels[offset + 2] < 16
          )
            fallbackRed++;
          if (
            pixels[offset + 2] > pixels[offset] + 20 &&
            pixels[offset + 1] > 70
          )
            blueInk++;
          const difference =
            Math.abs(pixels[offset] - pixels[0]) +
            Math.abs(pixels[offset + 1] - pixels[1]) +
            Math.abs(pixels[offset + 2] - pixels[2]);
          if (difference > 40 && pixels[offset + 3] > 200) foreground++;
        }
        const canvas = document.createElement("canvas");
        canvas.width = width;
        canvas.height = height;
        canvas
          .getContext("2d")
          .putImageData(new ImageData(pixels, width, height), 0, 0);
        const rendererLabel = shell.entities.find(
          (e) => e.metadata.symbolicId === "demo-renderer",
        );
        const bounds = rendererLabel?.components.find(
          (c) => c.component === client.components.CanvasBounds.id,
        )?.fields;
        let labelInk = 0;
        if (waitForRendererLabel && bounds) {
          const ratio = frame.view.binding.viewport.devicePixelRatio;
          for (
            let y = Math.max(0, Math.floor(bounds.y * ratio));
            y < Math.min(height, (bounds.y + bounds.height) * ratio);
            y++
          ) {
            for (
              let x = Math.max(0, Math.floor(bounds.x * ratio));
              x < Math.min(width, (bounds.x + bounds.width) * ratio);
              x++
            ) {
              const pixel = 4 * (y * width + x);
              if (
                pixels[pixel] > 100 &&
                pixels[pixel + 1] > 120 &&
                pixels[pixel + 2] > 130
              )
                labelInk++;
            }
          }
        }
        // Menu layout and font publication can settle on different frames.
        if (waitForRendererLabel && labelInk <= 30) {
          if (performance.now() >= deadline)
            throw new Error(
              `Renderer label did not become visible: ${labelInk} ink pixels`,
            );
          await client.waitForFrame(state.tick);
          continue;
        }
        return {
          labelInk,
          width,
          height,
          drawCalls: frame.drawCalls,
          triangles: frame.triangles,
          foreground,
          fallbackRed,
          blueInk,
          sequence: String(frame.sequence),
          font,
          cockpit: cockpit && {
            sceneWorld: `${output.world.incarnation}:${output.world.id}`,
            focusedPanel: Math.round(cockpit.options.carousel),
            panels: cockpit.panels.map((panel) => ({
              world: `${panel.world.incarnation}:${panel.world.id}`,
              entities: panel.entities.length,
              sources: panel.resources.map(({ source }) => source),
              header: panel.entities.some((entity) =>
                entity.metadata.symbolicId?.startsWith("cockpit-header-"),
              ),
              fonts: [
                ...new Set(
                  panel.entities.flatMap((entity) =>
                    entity.components
                      .filter(
                        (component) =>
                          component.component === client.components.GuiFont.id,
                      )
                      .map((component) => component.fields.source),
                  ),
                ),
              ],
              completed: frame.sources.some(
                (source) =>
                  source.output.kind === "canvas" &&
                  source.output.world.id === panel.world.id &&
                  source.output.world.incarnation === panel.world.incarnation &&
                  source.tick >= panel.tick,
              ),
            })),
            screens: state.entities
              .filter((entity) =>
                entity.components.some(
                  (component) =>
                    component.component ===
                    client.components.CylinderSurface.id,
                ),
              )
              .map((entity) => entity.metadata.symbolicId)
              .sort(),
          },
          entities: state.entities.length,
          sources: state.resources.map(({ source }) => source),
          png: canvas.toDataURL("image/png"),
        };
      }
      if (performance.now() >= deadline)
        throw new Error("Gallery resources did not finish loading");
      await client.waitForFrame(state.tick);
    }
  }, options);
}

async function press(page, id, { navigates = false } = {}) {
  // Browser mouse events enqueue transport work. A declaration flush alone
  // does not establish that the previous click opened and laid out its menu.
  await page.waitForFunction(async (id) => {
    const app = window.ippDemoApplication;
    const canvas = window.ippDemoCanvas;
    await app.flush();
    await canvas.frame({ afterOutputs: app.frameOutputs });
    const root = await canvas.host.openWorld(app.output.world);
    try {
      const state = await root.inspect();
      const entity = state.entities.find(
        (entity) => entity.metadata.symbolicId === id,
      );
      const fields = (entity, name) =>
        entity?.components.find(
          (component) => component.component === root.components[name].id,
        )?.fields;
      const bounds = fields(entity, "CanvasBounds");
      if (id.includes("/options/")) {
        const picker = id.slice(0, id.indexOf("/options/"));
        const menu = state.entities.find(
          (entity) => entity.metadata.symbolicId === `${picker}/list`,
        );
        if (
          !fields(menu, "GuiOverlay") ||
          fields(menu, "GuiBehavior")?.visible !== true
        )
          return false;
      }
      return (
        bounds &&
        [bounds.x, bounds.y, bounds.width, bounds.height].every(
          Number.isFinite,
        ) &&
        bounds.width > 0 &&
        bounds.height > 0
      );
    } finally {
      await root.close();
    }
  }, id);
  const point = await page.evaluate(async (id) => {
    const app = window.ippDemoApplication;
    const canvas = window.ippDemoCanvas;
    const root = await canvas.host.openWorld(app.output.world);
    try {
      const state = await root.inspect();
      const entity = state.entities.find(
        (entity) => entity.metadata.symbolicId === id,
      );
      const bounds = entity.components.find(
        (component) => component.component === root.components.CanvasBounds.id,
      ).fields;
      const rect = document
        .querySelector("#ipp-demo-canvas")
        .getBoundingClientRect();
      const viewport = canvas.viewport;
      return {
        entity: String(entity.id),
        x:
          rect.x +
          (((bounds.x + bounds.width / 2) * viewport.devicePixelRatio) /
            viewport.width) *
            rect.width,
        y:
          rect.y +
          (((bounds.y + bounds.height / 2) * viewport.devicePixelRatio) /
            viewport.height) *
            rect.height,
      };
    } finally {
      await root.close();
    }
  }, id);
  await page.mouse.move(point.x, point.y);
  await page.waitForFunction(async (entity) => {
    const app = window.ippDemoApplication;
    const canvas = window.ippDemoCanvas;
    await canvas.frame({ afterOutputs: app.frameOutputs });
    const root = await canvas.host.openWorld(app.output.world);
    try {
      const page = await root.inspectPage({ collection: "guiPointers" });
      return page.guiPointers?.some(
        (pointer) =>
          String(pointer.target.entity) === entity && pointer.state.hovered,
      );
    } finally {
      await root.close();
    }
  }, point.entity);
  await page.mouse.click(point.x, point.y);
  if (navigates) return;
  await page.evaluate(async () => {
    const app = window.ippDemoApplication;
    await app.flush();
    await window.ippDemoCanvas.frame({ afterOutputs: app.frameOutputs });
  });
}

async function selectScene(page, scene) {
  await press(page, "demo-scene-picker");
  await press(page, `demo-scene-picker/options/${scene}`);
}

test("the release gallery is complete and renders at root and project URLs", {
  // Both URL layouts render every scene; software WebGL needs a full-run budget.
  timeout: 360_000,
}, async () => {
  const report = JSON.parse(
    await readFile(resolve(site, "build-report.json"), "utf8"),
  );
  for (const entry of report.artifacts) {
    assert.ok(
      !/\.(?:tsx?|map)$/.test(entry.path),
      `Development file published: ${entry.path}`,
    );
    assert.ok(
      !/(?:export\.wasm|fixture|authoring|hierarchy)/.test(entry.path),
      `Unrelated file published: ${entry.path}`,
    );
    const bytes = await readFile(resolve(site, entry.path));
    assert.equal(
      createHash("sha256").update(bytes).digest("hex"),
      entry.sha256,
    );
  }
  for (const path of [
    "assets/shared/noto-sans.ippf",
    "assets/shared/lilita-one.ippf",
    "notices/NotoSans-OFL.txt",
    "notices/LilitaOne-OFL.txt",
    "notices/LilitaOne-FONTLOG.txt",
  ])
    assert.ok(
      report.artifacts.some((entry) => entry.path === path),
      `Missing release artifact: ${path}`,
    );
  assert.ok(
    !report.artifacts.some(
      ({ path }) =>
        path.startsWith("assets/cockpit/") ||
        path.startsWith("assets/platformer/") ||
        path.startsWith("assets/drawings/"),
    ),
    "The gallery excludes retired scenes and dashboard artwork",
  );
  await mkdir(evidenceRoot, { recursive: true });
  const evidence = await mkdtemp(resolve(evidenceRoot, "run-"));
  const browser = await chromium.launch(
    browserLaunchOptions(true, { webgpu: true }),
  );
  try {
    // Each URL layout has its own server, browser context and evidence.
    // Wait for both to finish before closing the shared browser, even on failure.
    const results = await Promise.allSettled(
      ["/", "/preview/ipp/"].map(async (prefix) => {
        const server = await serveSite(prefix, { holdFonts: true });
        try {
          await checkLayout(prefix, server);
        } finally {
          await server.close();
        }
      }),
    );
    for (const result of results) {
      if (result.status === "rejected") throw result.reason;
    }

    async function checkLayout(prefix, server) {
      const context = await browser.newContext({
        viewport: { width: 800, height: 600 },
      });
      const expectedRenderer = prefix === "/" ? "WebGPU" : "WebGL 2";
      if (expectedRenderer === "WebGL 2") {
        // Expose WebGPU on the page but reject adapter acquisition inside the real worker.
        await context.route("**/runtime-webgpu/webgpu.js", async (route) => {
          const response = await route.fetch();
          await route.fulfill({
            response,
            body:
              'Object.defineProperty(navigator.gpu, "requestAdapter", {value: async () => null});\n' +
              (await response.text()),
          });
        });
      }
      const page = await context.newPage();
      page.setDefaultTimeout(60_000);
      const errors = [];
      const logs = [];
      page.on("pageerror", (error) => errors.push(error.message));
      page.on("console", (message) =>
        logs.push({ type: message.type(), text: message.text() }),
      );
      const label = prefix === "/" ? "root" : "project";
      try {
        // The fragment also proves direct links do not require an SPA rewrite.
        const initialScene = prefix === "/" ? "shapes" : "lighting";
        await page.goto(`${server.url}#${initialScene}`);
        let cockpitWorlds = [];
        for (const [index, scene] of [
          initialScene,
          initialScene === "shapes" ? "lighting" : "shapes",
          "particles",
          "charts",
          "cockpit",
          "shapes",
        ].entries()) {
          if (index > 0) await selectScene(page, scene);
          await page.waitForFunction(
            (expected) =>
              window.ippDemoApplication?.sceneId === expected &&
              !!window.ippDemoCanvas,
            scene,
          );
          if (index === 0) {
            // A slow font must not leave controls that still move once the
            // application says it is ready, whatever the renderer's start took.
            await page.waitForFunction(async () => {
              const { sceneWorlds, preparing } =
                await window.ippDemoApplication.inspectApplication();
              return sceneWorlds.length > 0 && !preparing;
            });
            server.releaseFonts();
          }
          await page.evaluate(async () => {
            await window.ippDemoApplication.ready;
            await window.ippDemoApplication.flush();
          });
          if (index === 0)
            assert.deepEqual(
              await page.evaluate(async () => {
                const { shell } =
                  await window.ippDemoApplication.inspectApplication();
                return shell.resources
                  .filter((resource) => resource.status !== "loaded")
                  .map((resource) => resource.source);
              }),
              [],
              "The application is ready once its controls have their fonts",
            );
          assert.equal(
            await page.evaluate(() => window.ippDemoApplication.sceneId),
            scene,
          );
          if (index === 0) {
            await press(page, "demo-display");
            const selected = await page.evaluate(
              async (directory) => {
                const app = window.ippDemoApplication;
                const { shell } = await app.inspectApplication();
                const label = shell.entities.find(
                  (e) => e.metadata.symbolicId === "demo-renderer",
                );
                const { presentationOf } = await import(
                  new URL(directory + "/presentation.js", location.href)
                );
                const stats = await presentationOf(
                  window.ippDemoCanvas.host,
                ).statistics();
                return {
                  text: label?.components
                    .map((c) => c.fields.text)
                    .find(Boolean),
                  api: stats.device.api,
                };
              },
              expectedRenderer === "WebGPU" ? "./runtime-webgpu" : "./runtime",
            );
            assert.deepEqual(selected, {
              text: `Renderer · ${expectedRenderer}`,
              api: expectedRenderer,
            });
            const menu = await captureScene(page, {
              waitForRendererLabel: true,
            });
            await writeFile(
              resolve(evidence, `${label}-renderer.png`),
              Buffer.from(menu.png.split(",")[1], "base64"),
            );
            await press(page, "demo-display");
          }
          const { png, ...frame } = await captureScene(page);
          await writeFile(
            resolve(evidence, `${label}-${scene}.png`),
            Buffer.from(png.split(",")[1], "base64"),
          );
          await writeFile(
            resolve(evidence, `${label}-${scene}.json`),
            JSON.stringify(frame, null, 2),
          );
          assert.ok(
            frame.drawCalls > 0 && frame.triangles > 0,
            `${scene}: no rendered geometry`,
          );
          assert.ok(
            frame.foreground > 1000,
            `${scene}: captured frame is blank`,
          );
          assert.ok(frame.entities > 0, `${scene}: no World entities`);
          if (scene === "cockpit") {
            assert.equal(
              frame.cockpit.panels.length,
              4,
              "all projected GUI panel Worlds load",
            );
            assert.equal(
              new Set(frame.cockpit.panels.map(({ world }) => world)).size,
              4,
            );
            assert.ok(
              frame.cockpit.panels.every(
                (panel) => panel.entities > 0 && panel.sources.length > 0,
              ),
              "all four panel Worlds load their entities and assets",
            );
            assert.ok(
              frame.cockpit.panels[frame.cockpit.focusedPanel].completed,
              "the focused panel contributes current completed output; off-focus panels may cache",
            );
            assert.deepEqual(
              frame.cockpit.screens,
              Array.from({ length: 4 }, (_, i) => `cockpit-screen-${i}`),
            );
            assert.ok(
              frame.fallbackRed < 256,
              "Panel shaders avoid solid-red fallback",
            );
            assert.ok(
              frame.blueInk > 500,
              "projected panels contribute visible text and controls",
            );
            cockpitWorlds = [
              frame.cockpit.sceneWorld,
              ...frame.cockpit.panels.map(({ world }) => world),
            ];
            await press(page, "demo-display");
            let previousWidth = frame.font.width;
            for (const font of ["noto-sans", "lilita-one", "shure-tech-mono"]) {
              await press(page, "demo-font-picker");
              await press(page, `demo-font-picker/options/${font}`);
              const { png, ...selected } = await captureScene(page, {
                fontChange: {
                  key: font,
                  previousWidth,
                  initialFont: frame.font,
                },
              });
              previousWidth = selected.font.width;
              await writeFile(
                resolve(evidence, `${label}-cockpit-${font}.png`),
                Buffer.from(png.split(",")[1], "base64"),
              );
              await writeFile(
                resolve(evidence, `${label}-cockpit-${font}.json`),
                JSON.stringify(selected, null, 2),
              );
              assert.equal(selected.font.key, font);
              assert.ok(selected.font.source.endsWith(`/${font}.ippf`));
              assert.equal(
                selected.font.button,
                frame.font.button,
                "font selection preserves shell controls",
              );
              assert.deepEqual(
                [
                  selected.cockpit.sceneWorld,
                  ...selected.cockpit.panels.map(({ world }) => world),
                ],
                cockpitWorlds,
                "font selection preserves the scene and panel Worlds",
              );
              const textPanels = selected.cockpit.panels.filter(
                (panel) => panel.header,
              );
              assert.equal(
                textPanels.length,
                4,
                "all four carousel panes contain text; the two dashboard instruments are drawings",
              );
              assert.ok(
                textPanels.every((panel) =>
                  panel.fonts.some((source) =>
                    source.endsWith(`/${font}.ippf`),
                  ),
                ),
                "all text panels select the published font",
              );
              assert.ok(
                selected.cockpit.panels[
                  selected.cockpit.focusedPanel
                ].sources.some((source) => source.endsWith(`/${font}.ippf`)),
                "the focused panel loads the selected published font",
              );
              const widthChange = Math.abs(
                selected.font.width - frame.font.width,
              );
              assert.ok(
                font === "shure-tech-mono"
                  ? widthChange < 0.1
                  : widthChange > 2,
                "native font metrics change and restore the shell label width",
              );
              assert.ok(
                selected.foreground > 1000 && selected.blueInk > 500,
                "font selection retains visible cockpit content",
              );
            }
            await press(page, "demo-display");
          }
          if (scene === "shapes") {
            const worlds = await page.evaluate(() =>
              window.ippDemoCanvas.host.listWorlds(),
            );
            assert.ok(
              worlds.every(
                (world) =>
                  !cockpitWorlds.includes(`${world.incarnation}:${world.id}`),
              ),
              "returning to Shapes retires the cockpit and all four panel Worlds",
            );
            assert.equal(
              worlds.length,
              2,
              "scene replacements retire their owned Worlds",
            );
          }
        }
        if (expectedRenderer === "WebGPU")
          assert.ok(
            !server.requests.some(
              ({ path }) => path === prefix + "runtime/runtime.wasm",
            ),
          );
        assert.deepEqual(errors, []);
        assert.deepEqual(
          server.requests.filter(({ status }) => status !== 200),
          [],
        );
        for (const required of [
          ...(expectedRenderer === "WebGPU"
            ? ["runtime-webgpu/runtime.wasm"]
            : ["runtime-webgpu/runtime.wasm", "runtime/runtime.wasm"]),
          "assets/shared/shure-tech-mono.ippf",
          "assets/shared/noto-sans.ippf",
          "assets/shared/lilita-one.ippf",
          "assets/spot-marker.mesh",
          "assets/sun-marker.mesh",
        ])
          assert.ok(
            server.requests.some(({ path }) => path === prefix + required),
            `Missing real resource request: ${required}`,
          );
      } catch (error) {
        await page
          .screenshot({ path: resolve(evidence, `${label}-failure.png`) })
          .catch(() => {});
        throw error;
      } finally {
        await writeFile(
          resolve(evidence, `${label}-network.json`),
          JSON.stringify(server.requests, null, 2),
        );
        await writeFile(
          resolve(evidence, `${label}-console.json`),
          JSON.stringify({ errors, logs }, null, 2),
        );
        await context.close();
      }
    }
  } finally {
    await browser.close();
  }
  console.log(`Static gallery evidence: ${evidence}`);
});

test("only a co-hosted Sandcastle build is listed and opens from the gallery", {
  timeout: 120_000,
}, async () => {
  const html = await readFile(resolve(site, "index.html"), "utf8");
  // The gallery ships no character generator of its own.
  await assert.rejects(
    readFile(resolve(site, "assets/characters/catalog.json")),
    { code: "ENOENT" },
  );
  assert.doesNotMatch(html, /data-character-worker=/);
  if (!process.env.SANDCASTLE_DIST) {
    assert.doesNotMatch(html, /data-sandcastle=/);
    await assert.rejects(readFile(resolve(site, "sandcastle/index.html")), {
      code: "ENOENT",
    });
    return;
  }
  assert.match(html, /data-sandcastle="\.\/sandcastle\/"/);
  const browser = await chromium.launch(
    browserLaunchOptions(true, { webgpu: true }),
  );
  await mkdir(evidenceRoot, { recursive: true });
  const server = await serveSite("/ipp/");
  try {
    const page = await browser.newPage({
      viewport: { width: 1100, height: 750 },
    });
    await page.goto(server.url);
    await page.waitForFunction(() => !!window.ippDemoCanvas);
    await press(page, "demo-scene-picker");
    await press(page, "demo-scene-picker/options/external", {
      navigates: true,
    });
    // The menu action navigates asynchronously after the input batch.
    // Wait for the new document and its live scene, not a second load event.
    await page.waitForFunction(
      (destination) =>
        location.href === destination &&
        window.ippDemoApplication?.sceneId === "sandcastle" &&
        !!window.ippDemoCanvas,
      server.url + "sandcastle/",
      { timeout: 60_000 },
    );
    await page.evaluate(async () => {
      await window.ippDemoApplication.ready;
    });
    const frame = await captureScene(page);
    await writeFile(
      resolve(evidenceRoot, "sandcastle.png"),
      Buffer.from(frame.png.split(",")[1], "base64"),
    );
    assert.ok(frame.foreground > 50_000 && frame.drawCalls > 100);
    assert.ok(server.requests.every(({ status }) => status === 200));
  } finally {
    await browser.close();
    await server.close();
  }
});

test("a browser without WebGPU goes straight to WebGL 2", {
  timeout: 90000,
}, async () => {
  const server = await serveSite("/gallery/");
  try {
    const browser = await chromium.launch(browserLaunchOptions());
    try {
      const page = await browser.newPage();
      await page.addInitScript(() =>
        Reflect.deleteProperty(Navigator.prototype, "gpu"),
      );
      await page.goto(server.url);
      await page.waitForFunction(() => !!window.ippDemoCanvas);
      const { foreground } = await captureScene(page);
      assert.ok(foreground > 500);
      assert.ok(
        server.requests.some(({ path }) =>
          path.endsWith("/runtime/runtime.wasm"),
        ),
      );
      assert.ok(
        !server.requests.some(({ path }) => path.includes("/runtime-webgpu/")),
      );
    } finally {
      await browser.close();
    }
  } finally {
    await server.close();
  }
});
