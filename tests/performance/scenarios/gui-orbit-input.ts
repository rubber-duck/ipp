import assert from "node:assert/strict";
import { setTimeout as delay } from "node:timers/promises";
import type {
  GuiNativeEdit,
  GuiPhysicalInput,
  GuiPhysicalKey,
} from "@ipp/client";
import type { NativeInput } from "../../../tools/shared-host/native-input.js";
import { readControl } from "../../gui/support/control-inspection.js";
import type { Station } from "./gui-orbit.js";
import { project, captionHeight } from "./gui-orbit-layout.js";

const kinds = [
  "GuiButton",
  "GuiCheckbox",
  "GuiSlider",
  "GuiTextInput",
  "GuiColor",
  "GuiVirtualList",
  "GuiScrollView",
  "GuiInputTarget",
];
// Pick one meaningful target per specimen. Multi-part controls may contain
// disabled navigation, label associations and invisible popup children.
const preferred: Record<string, string> = {
  "text-field": "GuiTextInput",
  textarea: "GuiTextInput",
  otp: "GuiTextInput",
  password: "GuiTextInput",
  label: "GuiButton",
  "color-picker": "GuiColor",
  rating: "GuiInputTarget",
  "numeric-stepper": "GuiTextInput",
  tree: "/row/North",
  listbox: "/North",
  pagination: "/page/2",
  tabs: "/tab/East",
  stepper: "/step/East",
  carousel: "/grip",
  resizable: "/handle/North",
  "data-grid": "GuiVirtualList",
  calendar: "/next",
  "time-input": "/hour/increase",
  "date-input": "/day/input",
  "date-picker": "/day/input",
  "image-cropper": "/preview",
  waterfall: "/frame/toggle",
  toast: "/close",
};

const displays = new Set([
  "icons",
  "empty-state",
  "avatar",
  "progress",
  "circular-progress",
  "spinner",
  "meter",
  "badge",
  "alert",
  "timeline",
  "curve-drawing",
  "glass-panel",
]);

// Only use evaluated layout for targeting. Check projection, geometry picks,
// routing outcomes and retained values independently.
export async function targets({ p, client }: Station, controlHeight: number) {
  const entities = (await client.inspect()).entities;
  const byId = new Map(entities.map((e) => [e.id, e]));
  const controls = entities.flatMap((e) => {
    const component = kinds.find((name) =>
      e.components.some((c) => c.component === client.components[name]?.id),
    );
    if (!component) return [];
    let parent = byId.get(e.id);
    while (parent && !parent.metadata.symbolicId?.startsWith("cell-"))
      parent = byId.get(parent.link.parent ?? 0n);
    const cell = parent?.metadata.symbolicId?.slice(5);
    const slot = p.cells.find((c) => c.id === cell);
    if (!slot) return [];
    const b = e.components.find(
      (c) => c.component === client.components.CanvasBounds!.id,
    )?.fields;
    if (!b) return [];
    const x = Number(b.x),
      y = Number(b.y),
      w = Number(b.width),
      h = Number(b.height);
    if (
      !(
        w > 0 &&
        h > 0 &&
        x + w / 2 >= slot.x &&
        y + h / 2 >= slot.y + captionHeight &&
        y + h / 2 < slot.y + slot.height + captionHeight &&
        x + w / 2 < slot.x + slot.width
      )
    )
      return [];
    const path = e.metadata.symbolicId ?? "";
    return [{ cell: slot.id, id: e.id, path, component, x, y, w, h }];
  });
  const result = p.cells.flatMap((slot) => {
    const candidates = controls.filter((c) => c.cell === slot.id);
    const selector = preferred[slot.id];
    const target = selector
      ? candidates.find(
          (t) => t.component === selector || t.path.endsWith(selector),
        )
      : candidates[0];
    if (slot.family === "charts" || displays.has(slot.id)) return [];
    assert.ok(target, slot.id + " has no visible input target");
    if (
      ["button", "toggle", "toggle-group", "segmented-control"].includes(
        slot.id,
      )
    )
      assert.ok(
        Math.abs(target.h - controlHeight) < 0.02,
        slot.id + " compressed",
      );

    return [target];
  });
  if (p.name === "actions") {
    const segmented = result.find((t) => t.cell === "segmented-control")!;
    const toggle = result.find((t) => t.cell === "toggle-group")!;
    assert.equal(
      segmented.y,
      toggle.y,
      "Station controls must share a baseline",
    );
  }
  return result;
}
export type Target = Awaited<ReturnType<typeof targets>>[number];

export interface InputSample {
  cell: string;
  degrees: number;
  kind: string;
  disposition: string;
  applied: number;
  afterDrag?: number;
  ackMs: number;
  frameMs: number;
}

export async function exercise(
  station: Station,
  target: Target,
  degrees: number,
  input: NativeInput,
  observe: (action: () => ReturnType<NativeInput["send"]>) => Promise<{
    nextAngle: number;
    reply: Awaited<ReturnType<NativeInput["send"]>>;
    ackMs: number;
    frameMs: number;
  }>,
  samples: InputSample[],
  capture: (label: string) => Promise<void>,
) {
  const { client, p } = station;
  const { cell, id, x, y, w, h } = target;
  let angle = degrees;
  const point = (u = 0.5, v = 0.5) => project(p, angle, x + w * u, y + h * v);
  const pointer = 1n;
  async function dispatch(
    event: GuiPhysicalInput | { kind: "edit"; edit: GuiNativeEdit },
    required = true,
  ) {
    const kind =
      event.kind === "edit"
        ? "edit." + event.edit.kind
        : event.kind === "key"
          ? "key." + event.key
          : event.kind;
    const { reply, ackMs, frameMs, nextAngle } = await observe(() => {
      if (event.kind !== "edit") return input.send(event);
      const state = input.nativeText;
      assert.ok(
        state && state.fence.target.entity === id,
        cell + " missing editor",
      );
      return input.editText(state.fence, event.edit);
    });
    samples.push({
      cell,
      degrees: angle,
      kind,
      disposition: reply.disposition,
      applied: reply.applied,
      ackMs,
      frameMs,
    });
    angle = nextAngle;
    assert.equal(reply.rejected, 0, cell + " " + kind + " " + reply.error);
    if (required) assert.equal(reply.disposition, "routed", cell + " " + kind);
    return reply;
  }
  const key = (key: GuiPhysicalKey, required = true) =>
    dispatch({ kind: "key", key }, required);
  const edit = (edit: GuiNativeEdit) => dispatch({ kind: "edit", edit });
  const read = async () => {
    const r = await readControl(client, id);
    assert.ok(r, cell);
    return r;
  };
  const move = (u = 0.5, v = 0.5) =>
    dispatch({ kind: "pointerMove", pointer, point: point(u, v) }, false);
  const button = cell === "context-menu" ? "secondary" : "primary";
  const down = (u = 0.5, v = 0.5) =>
    dispatch({ kind: "pointerDown", pointer, button, point: point(u, v) });
  const up = (u = 0.5, v = 0.5) =>
    dispatch(
      { kind: "pointerUp", pointer, button, point: point(u, v) },
      button === "primary",
    );
  async function popup() {
    const deadline = performance.now() + 3000;
    for (;;) {
      const snapshot = await client.inspect();
      if (
        snapshot.entities.some(
          (e) =>
            e.components.some(
              (c) => c.component === client.components.GuiOverlay!.id,
            ) &&
            e.components.some(
              (c) =>
                c.component === client.components.GuiBehavior!.id &&
                c.fields.visible === true,
            ),
        )
      )
        break;
      assert.ok(performance.now() < deadline, cell + " overlay did not open");
      await delay(40);
    }
    await capture(cell);
  }
  const before = await readControl(client, id);
  await move();
  if (cell === "scroll-area" || cell === "data-grid") {
    for (const delta of [144, 144, -144, -144]) {
      const wheel = await dispatch({
        kind: "wheel",
        point: point(),
        delta: [0, delta],
      });
      assert.equal(wheel.hit?.target.world.id, client.worldReference!.id);
      const value = (await read()).value;
      assert.ok(value.kind === "scroll");
      if (delta > 0)
        assert.ok(
          value.offset[1] > 0 || value.anchorIndex > 0,
          cell + " did not scroll",
        );
      if (cell === "data-grid") {
        const deadline = performance.now() + 2000;
        for (;;) {
          const rows = (await client.inspect()).entities.flatMap((e) => {
            const row = /\/item\/(\d+)$/.exec(e.metadata.symbolicId ?? "");
            return row ? [Number(row[1])] : [];
          });
          if (
            rows.length &&
            Math.abs(Math.min(...rows) - value.anchorIndex) <= 2
          )
            break;
          assert.ok(
            performance.now() < deadline,
            "Virtual rows did not follow scroll",
          );
          await delay(10);
        }
      }
    }
    const end = (await read()).value;
    assert.ok(
      end.kind === "scroll" && end.offset[1] === 0 && end.anchorIndex === 0,
      cell + " did not return",
    );
    return;
  }
  if (cell === "tooltip" || cell === "hover-card") {
    assert.ok((await read()).interaction.hovered, cell + " hover");
    await popup();
    await dispatch(
      { kind: "pointerMove", pointer, point: [0.002, 0.002] },
      false,
    );
    return;
  }
  if (cell === "slider") {
    await down(0.64);
    assert.ok((await read()).interaction.captured);
    for (const u of [0.55, 0.32, 0.1]) await move(u);
    await up(0.1);
    assert.ok(!(await read()).interaction.captured);
    assert.ok(Number((await read()).fields.value) < 20);
    await down(0.1);
    await dispatch({ kind: "pointerMove", pointer, point: [0.99, 0.5] });
    assert.ok((await read()).interaction.captured);
    await dispatch({ kind: "pointerCancel", pointer }, false);
    assert.ok(!(await read()).interaction.captured);
    await down(0.8);
    await dispatch({ kind: "blur" }, false);
    assert.ok(!(await read()).interaction.captured);
    return;
  }
  const drag: Record<string, [number, number, number, number]> = {
    "range-slider": [0.21, 0.5, 0.39, 0.5],
    knob: [0.5, 0.5, 0.5, 0.1],
    "color-picker": [0.4, 0.4, 0.7, 0.7],
    rating: [0.2, 0.5, 0.9, 0.5],
    carousel: [0.85, 0.5, 0.12, 0.5],
    resizable: [0.5, 0.5, 3, 0.5],
    "image-cropper": [0.4, 0.4, 0.5, 0.5],
  };
  if (drag[cell]) {
    const [a, b, c, d] = drag[cell];
    await down(a, b);
    await move((a + c) / 2, (b + d) / 2);
    await move(c, d);
    await up(c, d);
    if (target.component === "GuiSlider") {
      const value = (await read()).fields.value;
      assert.notEqual(value, before?.fields.value, cell + " unchanged");
      samples.at(-1)!.afterDrag = Number(value);
    }
    return;
  }
  await down();
  if (cell === "button") {
    assert.ok((await read()).interaction.pressed);
    await capture("pressed");
  }
  await up();
  if (target.component === "GuiCheckbox") {
    assert.notEqual((await read()).fields.checked, before?.fields.checked);
    await key("space");
    assert.equal((await read()).fields.checked, before?.fields.checked);
  }
  if (["toggle", "toggle-group", "segmented-control", "tabs"].includes(cell)) {
    assert.notEqual(
      (await read()).fields.selected,
      before?.fields.selected,
      cell + " selection unchanged",
    );
  }
  if (cell === "segmented-control") {
    await key("right");
    assert.equal((await read()).fields.selected, false);
  }
  if (cell === "text-field") {
    await edit({ kind: "key", key: "selectAll" });
    await edit({ kind: "text", text: "Antenna" });
    await edit({ kind: "composition", text: "e", caretStart: 1, caretEnd: 1 });
    await edit({ kind: "cancelComposition" });
    await edit({ kind: "composition", text: "é", caretStart: 2, caretEnd: 2 });
    assert.equal(input.nativeText?.composition?.text, "é");
    assert.equal((await read()).fields.text, "Antenna");
    await capture("composition");
    await edit({ kind: "commitComposition" });
    assert.equal((await read()).fields.text, "Antennaé");
    await edit({ kind: "key", key: "backspace" });
    await edit({ kind: "selection", start: 0, end: 7 });
    await edit({ kind: "text", text: "North" });
    assert.equal((await read()).fields.text, "North");
    const previous = input.nativeText!.fence;
    await key("tab");
    assert.ok(!(await read()).focused);
    const stale = await input.editText(previous, {
      kind: "text",
      text: "late",
    });
    assert.equal(stale.applied, 0);
    assert.ok(
      stale.rejected || stale.cancelled || stale.error,
      "Stale edit accepted after Tab",
    );
    await key("backTab");
    assert.ok((await read()).focused);
  }
  if (
    [
      "textarea",
      "password",
      "otp",
      "form",
      "autocomplete",
      "combobox",
    ].includes(cell)
  ) {
    const text =
      cell === "otp"
        ? "314159"
        : cell === "textarea"
          ? "Line 1\nLine 2"
          : "Nor";
    await edit({ kind: "key", key: "selectAll" });
    await edit({ kind: "text", text });
    assert.equal((await read()).fields.text, text, cell + " edit");
  }
  if (cell === "token-input") {
    const state = input.nativeText;
    assert.ok(state?.clientInput && state.fence.target.entity === id);
    await dispatch({
      kind: "clientInput",
      fence: state.fence,
      input: {
        kind: "key",
        key: "End",
        code: "End",
        modifiers: 0,
        repeat: false,
        pressed: true,
      },
    });
    await dispatch({
      kind: "clientInput",
      fence: input.nativeText!.fence,
      input: { kind: "text", text: " / log", paste: true },
    });
  }
  if (cell === "label") {
    const editor = (await client.inspect()).entities.find((e) =>
      e.components.some(
        (c) =>
          c.component === client.components.GuiTextInput!.id &&
          c.fields.text === "Riley",
      ),
    );
    assert.ok(
      editor && (await readControl(client, editor.id))?.focused,
      "Label did not focus the associated editor",
    );
  }
  if (cell === "numeric-stepper") await key("up", false);
  if (cell === "listbox" || cell === "tree") {
    await key("down");
    await dispatch({ kind: "typeahead", character: "W" }, cell === "listbox");
  }
  if (["dropdown", "multi-select", "searchable-dropdown"].includes(cell)) {
    await key("down", false);
    await key("enter", false);
  }
  if (["dialog", "context-menu", "popover"].includes(cell)) await popup();
  if (["context-menu", "popover", "dialog"].includes(cell)) await key("escape");
  if (
    [
      "dropdown",
      "multi-select",
      "searchable-dropdown",
      "autocomplete",
      "combobox",
      "menubar",
      "navigation-menu",
    ].includes(cell)
  )
    await key("escape", false);
}
