/** Drive the page through the same curved Surface and GUI as the cockpit controls. */
import assert from "node:assert/strict";
import type { RgbaImage } from "../../../tools/shared-host/images.js";
import type { CockpitDriver } from "./cockpit.js";
import { cockpitFields } from "../cockpit-oracle.js";

export interface NativeCockpitBrowserDriver extends CockpitDriver {
  text(
    panel: number,
    id: string,
    value: string,
    submit?: boolean,
  ): Promise<void>;
  pageClick(x: number, y: number): Promise<void>;
  pageWheel(dy: number): Promise<void>;
  pageText(text: string): Promise<void>;
}

export async function exerciseCockpitBrowser(
  driver: NativeCockpitBrowserDriver,
) {
  await driver.options({ carousel: 3 });
  await driver.advance(0.7);
  const page = async (file: string, previous = "") => {
    const deadline = performance.now() + 10000;
    for (;;) {
      const { state, panel, address, source, status } =
        await browserState(driver);
      if (address.endsWith(file) && source && source !== previous) {
        const bounds = cockpitFields(
          panel,
          "cockpit-browser-page",
          state.componentIds.CanvasBounds!,
        );
        return {
          source,
          width: Number(bounds.width),
          height: Number(bounds.height),
        };
      }
      assert.ok(
        performance.now() < deadline,
        `Expected ${file}, saw ${address} (${source}) ${status}`,
      );
      await driver.advance(0.1);
    }
  };
  // The wide viewport places the entire browser inside the center panel.
  // Wait for the page colors in completed frames independently of registration.
  const rendered = async (
    label: string,
    ready: (counts: ReturnType<typeof colors>) => boolean,
  ) => {
    const deadline = performance.now() + 10000;
    for (;;) {
      const counts = colors(await driver.capture(label));
      if (ready(counts)) return counts;
      assert.ok(
        performance.now() < deadline,
        `${label}: ${JSON.stringify(counts)}`,
      );
      await driver.advance(0.05);
    }
  };
  const welcome = await page("welcome.html");
  await rendered("welcome", (c) => c.paper > 20000 && c.blue > 1000);
  await driver.pageClick(151, 37);
  const mission = await page("mission.html", welcome.source);
  await rendered("mission", (c) => c.green > 8000 && c.paper < 1000);
  await driver.press(3, "cockpit-browser-back");
  const back = await page("welcome.html", mission.source);
  assert.notEqual(back.source, welcome.source);
  const initial = await rendered(
    "back",
    (c) => c.paper > 20000 && c.blue > 1000,
  );
  await driver.pageWheel(1200);
  const scrolled = await rendered(
    "scroll",
    (c) => c.blue > initial.blue + 4000,
  );
  // Welcome's form is anchored to the bottom after scrolling. Coordinates
  // are CSS pixels on the page, projected through the live curved Surface.
  await driver.pageClick(132, back.height - 372);
  await driver.pageText("Vega 42");
  await rendered("typed", (c) => c.ink > scrolled.ink + 10);
  await driver.pageClick(116, back.height - 185);
  const saved = await rendered(
    "submitted",
    (c) => c.paper > 20000 && c.green > 8000,
  );
  assert.equal(
    (await driver.state()).options.carousel,
    3,
    "page wheel leaves the carousel in place",
  );
  return { welcome, mission, back, saved };
}

function colors({ width, height, pixels }: RgbaImage) {
  let paper = 0,
    blue = 0,
    green = 0,
    ink = 0;
  for (let y = Math.floor(height * 0.33); y < height * 0.85; y++) {
    for (let x = Math.floor(width * 0.31); x < width * 0.69; x++) {
      const index = (y * width + x) * 4;
      const r = pixels[index]!,
        g = pixels[index + 1]!,
        b = pixels[index + 2]!;
      if (Math.abs(r - 233) < 5 && Math.abs(g - 243) < 5 && b > 250) paper++;
      if (r < 55 && Math.abs(g - 99) < 10 && b > 210) blue++;
      if (r < 40 && Math.abs(g - 128) < 10 && Math.abs(b - 75) < 10) green++;
      if (
        x < width * 0.46 &&
        y > height * 0.545 &&
        y < height * 0.578 &&
        r < 100 &&
        g < 110 &&
        b < 135
      )
        ink++;
    }
  }
  return { paper, blue, green, ink };
}

async function browserState(driver: NativeCockpitBrowserDriver) {
  const state = await driver.state();
  const panel = state.panels[3]!;
  const field = (id: string, key: string) =>
    String(
      panel.entities
        .find(
          (entity) => entity.metadata.symbolicId === "cockpit-browser-" + id,
        )
        ?.components.find((component) => key in component.fields)?.fields[
        key
      ] ?? "",
    );
  const address = field("address/input", "text");
  const source = field("page", "source");

  return { state, panel, address, source, status: field("status", "text") };
}

/** Opt-in live-site evidence. Use the actual address field and completed Host frames. */
export async function captureCockpitWebsite(
  driver: NativeCockpitBrowserDriver,
  address: string,
  clicks: readonly (readonly [number, number])[],
) {
  await driver.options({ carousel: 3 });
  await driver.advance(0.8);
  const local = await browserState(driver);
  assert.ok(local.source, "initial local page registered");
  await driver.capture("local");
  await driver.text(3, "cockpit-browser-address/input", address, true);
  const deadline = performance.now() + 15000;
  let page = await browserState(driver);
  while (!page.source || page.source === local.source) {
    assert.ok(
      performance.now() < deadline,
      "Page did not register at " + page.address + " " + page.status,
    );
    await driver.advance(0.1);
    page = await browserState(driver);
  }
  const bounds = cockpitFields(
    page.panel,
    "cockpit-browser-page",
    page.state.componentIds.CanvasBounds!,
  );
  const width = Number(bounds.width),
    height = Number(bounds.height);
  await driver.advance(3);
  await driver.capture("loaded");
  for (const [i, [x, y]] of clicks.entries()) {
    assert.ok(
      x >= 0 && y >= 0 && x < width && y < height,
      "click inside the page",
    );
    await driver.pageClick(x, y);
    await driver.advance(1.5);
    await driver.capture("click-" + i);
  }
  const changes: number[] = [];
  let previous = await driver.capture("sample-0");
  for (let i = 1; i <= 3; i++) {
    await driver.advance(0.8);
    const frame = await driver.capture("sample-" + i);
    let changed = 0;
    for (
      let y = Math.floor(frame.height * 0.32);
      y < frame.height * 0.67;
      y++
    ) {
      for (
        let x = Math.floor(frame.width * 0.39);
        x < frame.width * 0.61;
        x++
      ) {
        const offset = 4 * (y * frame.width + x);
        if (
          [0, 1, 2].some(
            (c) =>
              Math.abs(
                previous.pixels[offset + c]! - frame.pixels[offset + c]!,
              ) > 20,
          )
        )
          changed++;
      }
    }
    changes.push(changed);
    previous = frame;
  }
  const final = await browserState(driver);
  assert.equal(
    final.source,
    page.source,
    final.status || "same live registration",
  );
  return { address: final.address, width, height, changes };
}
