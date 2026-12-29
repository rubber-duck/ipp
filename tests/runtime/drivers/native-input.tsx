/** A real Canvas controlled through a second generated-client connection. */
import assert from "node:assert/strict";
import { createRef } from "react";
import { canvasOutput } from "@ipp/client";
import type * as Generated from "@ipp/host-contract";
import {
  Asset,
  Children,
  Entity,
  assetRef,
  createWorldRoot,
  guiWorldOptions,
} from "@ipp/react";
import {
  Layout,
  Slider,
  TextInput,
  type GuiControlHandle,
} from "@ipp/react/gui";
import { GuiKit } from "@ipp/react/gui-kit";
import { glassSkin } from "@ipp/react/gui-glass";
import { defineClient } from "../../../tools/shared-host/client.js";
import type { RgbaImage } from "../../../tools/shared-host/images.js";
import { image } from "../../../tools/shared-host/presentation.js";
import { until } from "../../harness/page/checks.js";
import {
  exerciseNativeInput,
  exerciseWindowInput,
} from "../scenarios/native-input.js";

const viewport = { width: 240, height: 160, devicePixelRatio: 1 };
const encodeFont = (font: Uint8Array<ArrayBuffer>) => font;

export default defineClient<Awaited<ReturnType<typeof createWorldRoot>>>({
  open({ host }) {
    return createWorldRoot(host, guiWorldOptions({ temporary: true }));
  },

  async capture({ world, root }, context) {
    const { host } = context;
    const font = await context.font();
    const contract = context.contract as unknown as typeof Generated;
    const skin = glassSkin(contract);
    const slider = createRef<GuiControlHandle>();
    const field = createRef<GuiControlHandle>();
    const render = (showSlider: boolean) =>
      root.render(
        <>
          <Asset id="font" kind={17} data={font} encode={encodeFont} />
          <GuiKit
            skin={skin}
            contract={contract}
            font={assetRef("font")}
            fontSize={16}
            reducedMotion
          >
            <Entity id="panel">
              <Layout kind={3} width={240} height={160} />
              <Children>
                {showSlider && (
                  <Entity id="slider">
                    <Layout
                      width={200}
                      height={40}
                      margin_left={20}
                      margin_top={20}
                      align_x={-1}
                      align_y={-1}
                    />
                    <Slider ref={slider} min={0} max={1} value={0.25} />
                  </Entity>
                )}
                <Entity id="field">
                  <Layout
                    width={200}
                    height={40}
                    margin_left={20}
                    margin_top={100}
                    align_x={-1}
                    align_y={-1}
                  />
                  <TextInput ref={field} text="" />
                </Entity>
              </Children>
            </Entity>
          </GuiKit>
        </>,
      );

    await render(true);
    const output = canvasOutput(world.reference);
    const binding = await host.setRootOutput(output, viewport);
    try {
      return await context.present(binding, async (view) => {
        const images: Record<string, RgbaImage> = {};
        const frame = () =>
          host.presentation.frame(view, { afterOutputs: [output] });
        await until(
          frame,
          () => root.getAsset("font")?.status === "loaded",
          "GUI font",
        );
        assert.ok(slider.current && field.current);
        const capture = async (name: string) => {
          const result = await host.presentation.capture(view, {
            afterOutputs: [output],
          });
          assert.equal(result.failedDrawCalls, 0);
          assert.ok(result.drawCalls > 0);
          images[name] = image(result);
          return {
            width: viewport.width,
            height: viewport.height,
            pixels: result.pixels,
          };
        };
        if (context.windowUrl) {
          const observed: string[] = [];
          const pressObserver = Promise.withResolvers<void>();
          const window = await context.openNativeWindow({
            // Keep the fixture at the same aspect ratio and a fixed pixel scale.
            async resize() {},
            async input(event) {
              observed.push(event.kind);
              if (event.kind === "pointerDown") await pressObserver.promise;
            },
          });
          try {
            await window.bind(view, { presentedPointerEdges: true });
            await exerciseWindowInput({
              input: window,
              frame,
              capture,
              observed,
              finishPress: pressObserver.resolve,
              async rebindWithQueuedTab() {
                await window.release();
                await window.testEvent(5);
                await frame();
                await window.bind(view, { presentedPointerEdges: true });
              },
              field: field.current,
              slider: slider.current,
              down: () => window.testEvent(2, 0.35, 0.25),
              move: () => window.testEvent(1, 0.99, 0.75),
              up: () => window.testEvent(3, 0.99, 0.75),
              blur: () => window.testEvent(7),
              tab: () => window.testEvent(5),
              mark: (long = false) => window.testEvent(10, long ? 1 : 0),
              cancel: () => window.testEvent(12),
              commit: () => window.testEvent(11),
              insert: () => window.testEvent(6),
            });
          } finally {
            pressObserver.resolve();
            await window.close();
          }
        } else
          await exerciseNativeInput({
            open: () =>
              context.openNativeInput(view, { presentedPointerEdges: true }),
            frame,
            capture,
            slider: slider.current,
            field: field.current,
            removeSlider: () => render(false),
            release: () => host.presentation.clear(view),
          });
        return { images };
      });
    } finally {
      await host.clearRootOutput(binding);
    }
  },

  async close(state, context) {
    await state.dispose();
    if (!context.windowUrl) return;
    // Without a binding no view revocation can trigger cleanup. Only the
    // authoring transport closing should end the dormant platform connection.
    const idle = await context.openNativeWindow({
      async resize() {},
      async input() {},
    });
    try {
      let closed = 0;
      idle.onClose(() => {
        closed++;
      });
      await context.host.close();
      assert.equal(closed, 1);
      assert.ok(idle.isClosed);
    } finally {
      await idle.close();
    }
  },
});
