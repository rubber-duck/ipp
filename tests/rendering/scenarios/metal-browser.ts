import assert from "node:assert/strict";
import { setTimeout as delay } from "node:timers/promises";
import type { AssetWorldClient, Client, HostClientBase } from "@ipp/client";
import {
  aliasId,
  componentFields,
  createEntity,
  insertComponent,
  successfulBatch,
} from "../../fixtures/commands.js";
import { CANVAS, selectSystems } from "../../fixtures/system-selections.js";
import type { RgbaFrame } from "../../harness/images.js";

const width = 1920;
const height = 1080;
const bar = 48;
export const browserViewport = {
  width,
  height: height + bar,
  devicePixelRatio: 1,
};

/** One Canvas, with the IPP address strip outside the browser's pixel extent. */
export async function openBrowserCanvas(
  host: HostClientBase<Client>,
  fontBytes: ArrayBuffer,
  page: { source: string; address: string },
) {
  const world = await host.createWorld({
    selectedSystems: selectSystems(CANVAS),
    canvas: { extent: [width, height + bar], unitsPerMetre: 1 },
  });
  try {
    const client = await host.openWorld(world.reference);
    const font = await (client as AssetWorldClient).createAsset(17, fontBytes);
    const strip = { kind: "alias", alias: 1 } as const;
    const label = { kind: "alias", alias: 2 } as const;
    const html = { kind: "alias", alias: 3 } as const;
    const title = (address: string) => `IPP    /    ${address}`;
    const created = successfulBatch(
      await client.batch([
        createEntity(1, "toolbar"),
        insertComponent(client, "CanvasStyle", strip, {
          red: 0.01,
          green: 0.025,
          blue: 0.05,
        }),
        insertComponent(client, "CanvasBox", strip, { width, height: bar }),
        createEntity(2, "address"),
        insertComponent(client, "CanvasStyle", label, { x: 18, y: 12 }),
        insertComponent(client, "CanvasText", label, {
          text: title(page.address),
          source: font.source,
          font_size: 20,
        }),
        createEntity(3, "page"),
        insertComponent(client, "CanvasStyle", html, { y: bar }),
        insertComponent(client, "CanvasHtml", html, {
          source: page.source,
          width,
          height,
        }),
      ]),
    );
    const output = { kind: "canvas", world: world.reference } as const;
    const binding = await host.setRootOutput(output, browserViewport);
    const view = await host.presentation.select(
      await host.presentation.surface(),
      binding,
    );
    const set = (alias: number, name: string, value: Record<string, string>) =>
      componentFields(client, name, value).map((field) => ({
        kind: "setField" as const,
        entity: { kind: "handle" as const, id: aliasId(created, alias) },
        component: client.components[name]!.id,
        field,
      }));
    return {
      view,
      options: { afterOutputs: [output] },
      async navigate(next: typeof page) {
        successfulBatch(
          await client.batch([
            ...set(2, "CanvasText", { text: title(next.address) }),
            ...set(3, "CanvasHtml", { source: next.source }),
          ]),
        );
      },
      async close() {
        try {
          await host.presentation.clear(view);
        } finally {
          await host.destroyWorld(world.reference);
        }
      },
    };
  } catch (error) {
    await host.destroyWorld(world.reference).catch(() => {});
    throw error;
  }
}

export async function assertBrowserCanvas(
  host: HostClientBase<Client>,
  font: ArrayBuffer,
  save: (label: string, frame: RgbaFrame) => Promise<void>,
) {
  const home = { source: "test:motion", address: "motion.html" };
  const browser = await openBrowserCanvas(host, font, home);
  let last: RgbaFrame | undefined;
  try {
    const until = async (label: string, rgb: number[], motion = true) => {
      const deadline = performance.now() + 10_000;
      do {
        const capture = await host.presentation.capture(
          browser.view,
          browser.options,
        );
        assert.equal(capture.failedDrawCalls, 0);
        const pixels = new Uint8Array(capture.pixels);
        last = { ...browserViewport, pixels };
        const near = (x: number, y: number, expected: number[]) => {
          const i = 4 * (y * width + x);
          return expected.every(
            (channel, index) => Math.abs(pixels[i + index]! - channel) <= 5,
          );
        };
        if (
          near(8, bar + 8, rgb) &&
          (!motion || near(width - 1, bar + height - 1, [255, 255, 0]))
        ) {
          await save(label, last);
          return;
        }
        await delay(50);
      } while (performance.now() < deadline);
      assert.fail(`Missing browser pixels for ${label}`);
    };
    await until("cyan", [0, 255, 255]);
    await until("magenta", [255, 0, 255]);
    await browser.navigate({
      source: "test:second",
      address: "replacement.html",
    });
    await until("second", [255, 0, 0], false);
    await browser.navigate(home);
    await until("back", [0, 255, 255]);
  } catch (error) {
    if (last) await save("last-frame", last);
    throw error;
  } finally {
    await browser.close();
  }
}
