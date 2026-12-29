import assert from "node:assert/strict";
import { setTimeout as delay } from "node:timers/promises";
import type { Client, HostClientBase } from "@ipp/client";
import {
  aliasId,
  componentFields,
  createEntity,
  insertComponent,
  successfulBatch,
} from "../../fixtures/commands.js";
import {
  GUI,
  LIFECYCLE,
  selectSystems,
} from "../../fixtures/system-selections.js";
import type { RgbaFrame } from "../../harness/images.js";

// Exercise the application page through ordinary CanvasHtml requests. No page
// scripts, test input or control of WebKit's clock are needed from the client.
export async function assertWebKit(
  host: HostClientBase<Client>,
  save: (label: string, frame: RgbaFrame) => Promise<void>,
  { recovery, platform }: { recovery: boolean; platform: "macos" | "ios" },
) {
  const width = 192;
  const height = 128;
  const world = await host.createWorld({
    selectedSystems: selectSystems(GUI, LIFECYCLE),
    canvas: { extent: [width, height], unitsPerMetre: 1 },
  });
  const output = { kind: "canvas", world: world.reference } as const;
  let completed = false;
  try {
    const client = await host.openWorld(world.reference);
    const background = { kind: "alias", alias: 1 } as const;
    const source = "gallery:signal";
    const authored = successfulBatch(
      await client.batch([
        createEntity(1, "background"),
        insertComponent(client, "CanvasStyle", background, {
          red: 0,
          green: 0,
          blue: 1,
        }),
        insertComponent(client, "CanvasBox", background, { width, height }),
        createEntity(2, "signal"),
        insertComponent(
          client,
          "CanvasHtml",
          { kind: "alias", alias: 2 },
          { source, width, height },
        ),
      ]),
    );
    const set = async (values: Record<string, number | string>) =>
      successfulBatch(
        await client.batch(
          componentFields(client, "CanvasHtml", values).map((field) => ({
            kind: "setField" as const,
            entity: { kind: "handle" as const, id: aliasId(authored, 2) },
            component: client.components.CanvasHtml!.id,
            field,
          })),
        ),
      );
    const binding = await host.setRootOutput(output, {
      width,
      height,
      devicePixelRatio: 1,
    });
    const surface = await host.presentation.surface();
    let view = await host.presentation.select(surface, binding);
    const deadline = performance.now() + 30_000;
    const markers = new Set<string>();
    const contexts = new Set<bigint>();
    let last: RgbaFrame | undefined;
    type Near = (
      x: number,
      y: number,
      r: number,
      g: number,
      b: number,
    ) => boolean;
    async function until(label: string, accept: (near: Near) => boolean) {
      while (performance.now() < deadline) {
        const current = await host.presentation.surface();
        if (view.surface.context !== current.context)
          view = await host.presentation.select(current, binding);
        const capture = await host.presentation
          .capture(view, { afterOutputs: [output] })
          .catch((error: unknown) => {
            if (
              error instanceof Error &&
              "reason" in error &&
              error.reason === "staleView"
            )
              return;
            throw error;
          });
        if (!capture) continue;
        const pixels = new Uint8Array(capture.pixels);
        last = { width, height, pixels };
        assert.equal(capture.failedDrawCalls, 0);
        const near: Near = (x, y, r, g, b) =>
          [r, g, b, 255].every(
            (v, i) => Math.abs(pixels[(y * width + x) * 4 + i]! - v) <= 6,
          );
        if (accept(near)) {
          await save(label, last);
          return;
        }
        await delay(32);
      }
      if (last) await save(`failed-${label}`, last);
      assert.fail(
        `Timed out waiting for ${label}. Markers ${[...markers]}, contexts ${[...contexts]}`,
      );
    }

    try {
      await until("live", (near) => {
        // Top-left CSS marker and a lower bar from an independently painted 2D canvas.
        if (!near(18, 112, 255, 128, 0) || !near(160, 60, 16, 33, 57))
          return false;
        const marker = near(4, 4, 0, 255, 0)
          ? "green"
          : near(4, 4, 255, 0, 0)
            ? "red"
            : undefined;
        if (!marker) return false;
        // The iOS page is transparent. AppKit can supply an opaque backing.
        const blended = near(186, 60, 188, 0, 188);
        if (!blended && (platform === "ios" || !near(186, 60, 255, 150, 150)))
          return false;
        markers.add(marker);
        contexts.add(view.surface.context);
        return markers.size === 2 && (!recovery || contexts.size === 2);
      });
      if (recovery)
        assert.deepEqual(
          [...contexts],
          [surface.context, surface.context + 1n],
        );
      await set({ width: 159 });
      await until(
        "resized",
        (near) =>
          near(140, 60, 48, 33, 79) &&
          near(180, 60, 0, 0, 255) &&
          near(18, 112, 255, 128, 0),
      );
      await set({ source: "gallery:absent" });
      await until(
        "withdrawn",
        (near) => near(4, 4, 0, 0, 255) && near(18, 112, 0, 0, 255),
      );
      await set({ source, width });
      await until(
        "restored",
        (near) => near(160, 60, 16, 33, 57) && near(18, 112, 255, 128, 0),
      );
      if (platform === "macos") {
        // Require successive timer-driven animation callbacks after source
        // replacement. Keep hardware timing thresholds out of correctness tests.
        await set({ source: "test:animation" });
        await until("animation-cyan", (near) => near(96, 64, 0, 255, 255));
        await until("animation-magenta", (near) => near(96, 64, 255, 0, 255));
      }
      await host.presentation.clear(view);
      completed = true;
    } catch (error) {
      await host.presentation.clear(view).catch(() => {});
      if (last) await save("last-frame", last);
      throw error;
    }
  } finally {
    const destroy = host.destroyWorld(world.reference);
    if (completed) await destroy;
    else await destroy.catch(() => {});
  }
}
