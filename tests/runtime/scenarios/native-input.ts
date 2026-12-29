/** Physical input ownership, independent of how the Host was started. */
import assert from "node:assert/strict";
import type { GuiNativeTextState, GuiInputRoutingOutcome } from "@ipp/client";
import type { GuiControlHandle } from "@ipp/react/gui";
import type { NativeInput } from "../../../tools/shared-host/native-input.js";
import { until } from "../../harness/page/checks.js";
import { compareImages, type FramePixels } from "../../harness/page/images.js";

interface Fixture {
  open(): Promise<NativeInput>;
  frame(): Promise<unknown>;
  capture(name: string): Promise<FramePixels>;
  slider: GuiControlHandle;
  field: GuiControlHandle;
  removeSlider(): Promise<unknown>;
  release(): Promise<unknown>;
}

function applied(outcome: GuiInputRoutingOutcome) {
  assert.equal(outcome.disposition, "routed");
  assert.equal(outcome.rejected, 0, outcome.error);
  assert.equal(outcome.cancelled, 0);
  assert.ok(outcome.applied > 0);
}

const down = {
  kind: "pointerDown",
  pointer: 42n,
  point: [0.35, 0.25],
} as const;
const outside = { pointer: down.pointer, point: [0.99, 0.75] } as const;

async function drag(input: NativeInput, slider: GuiControlHandle) {
  applied(await input.send(down));
  applied(await input.send({ kind: "pointerMove", ...outside }));
  assert.equal(
    (await slider.read()).value,
    1,
    "captured motion reaches the slider outside its bounds",
  );
  applied(await input.send({ kind: "pointerUp", ...outside }));
  const move = {
    kind: "pointerMove",
    pointer: down.pointer,
    point: [0.01, 0.75],
  } as const;
  await input.send(move);
  assert.equal((await slider.read()).value, 1, "release ended capture");
  applied(await input.send(down));
  await input.send({ kind: "blur" });
  const held = (await slider.read()).value;
  await input.send(move);
  assert.equal((await slider.read()).value, held, "blur ended capture");
}

async function edit(input: NativeInput, { field, frame, capture }: Fixture) {
  async function text(expected: string, mark?: string) {
    const current = await until(
      async () => {
        await frame();
        return input.nativeText;
      },
      (state) => state?.text === expected && state?.composition?.text === mark,
      "Native editor state",
    );
    assert.ok(current);
    assert.deepEqual(current.fence.target, field.target);
    assert.equal(
      (await field.read()).text,
      expected,
      "only committed text is stored",
    );
    return current;
  }

  const observed: (GuiNativeTextState | null)[] = [];
  const unsubscribe = input.onText((state) => observed.push(state));
  try {
    // Tab enters the slider first and then moves to the text field.
    applied(await input.send({ kind: "key", key: "tab" }));
    applied(await input.send({ kind: "key", key: "tab" }));
    const first = await text("");
    const empty = await capture("focused");
    const mark = async (state: GuiNativeTextState, value: string) => {
      const cursor = new TextEncoder().encode(value).length;
      applied(
        await input.editText(state.fence, {
          kind: "composition",
          text: value,
          caretStart: cursor,
          caretEnd: cursor,
        }),
      );
      const updated = await text(state.text, value);
      assert.equal(updated.composition?.caretEnd, cursor);
      return updated;
    };
    const pending = await mark(first, "edit");
    const provisional = await capture("marked");
    assert.ok(
      compareImages(empty, provisional).changedPixels > 40,
      "marked text painted before commit",
    );
    applied(await input.editText(pending.fence, { kind: "cancelComposition" }));
    const next = await text("");
    const candidate = await mark(await mark(next, "e"), "é🙂");
    applied(
      await input.editText(candidate.fence, { kind: "commitComposition" }),
    );
    const committed = await text("é🙂");
    assert.equal(committed.selectionEnd, 6, "selection uses UTF-8 bytes");
    const old = await mark(committed, "pending");
    assert.equal(await field.compareAndSet("text", "é🙂", "external"), true);
    await text("external");
    const late = await input.editText(old.fence, { kind: "commitComposition" });
    assert.equal(
      late.rejected,
      1,
      "delayed IME commit refused after an external write",
    );
    assert.equal(late.applied, 0);
    const current = await text("external");
    await mark(current, "cancel me");
    await input.send({ kind: "blur" });
    await until(
      frame,
      () => input.nativeText === null,
      "blur released the native editor",
    );
    assert.equal((await field.read()).text, "external");
    assert.ok(observed.some((state) => state?.composition?.text === "é🙂"));
    assert.equal(observed.at(-1), null);
    const final = await capture("committed");
    assert.ok(
      compareImages(empty, final).changedPixels > 40,
      "committed text painted",
    );
  } finally {
    unsubscribe();
  }
}

export async function exerciseNativeInput(fixture: Fixture) {
  const { open, slider, frame } = fixture;
  const first = await open();
  try {
    await drag(first, slider);
    await edit(first, fixture);
    const cancelled: bigint[] = [];
    first.onCancel((event) => cancelled.push(...event.pointers));
    applied(await first.send(down));
    await fixture.removeSlider();
    await until(
      frame,
      () => cancelled.includes(down.pointer),
      "removed control released capture",
    );

    // A replacement context supersedes the worker while it owns a live editor.
    assert.ok((await fixture.field.focus()).ok);
    await until(
      frame,
      () => first.nativeText !== null,
      "programmatic focus observed",
    );
    let closed = 0;
    first.onClose(() => closed++);
    const second = await open();
    try {
      await until(frame, () => closed === 1, "prior connection revoked");
      assert.ok(first.isClosed);
      assert.equal(first.nativeText, null);
      await assert.rejects(first.send({ kind: "blur" }));
      await first.close();
      assert.equal(closed, 1);
      await second.send({ kind: "blur" });
      const pending = assert.rejects(
        second.dispatch(down, performance.now() + 5000),
      );
      await second.close();
      await pending;
      assert.ok(second.isClosed);
    } finally {
      await second.close();
    }

    // A replacement may revoke the old connection before it receives its
    // own close request. Both operations must still complete exactly once.
    const retiring = await open();
    const replacing = open();
    let closedRetiring = 0;
    retiring.onClose(() => {
      closedRetiring++;
    });
    const last = await replacing;
    await Promise.all([retiring.close(), retiring.close()]);
    assert.equal(closedRetiring, 1);
    try {
      await fixture.release();
      await until(
        async () => last.isClosed,
        Boolean,
        "view loss revoked the input owner",
        { intervalMs: 5 },
      );
      await assert.rejects(last.send({ kind: "blur" }));
      await assert.rejects(open(), "stale view cannot acquire a fresh worker");
    } finally {
      await last.close();
    }
  } finally {
    await first.close();
  }
}

/** These operations post through the platform event queue. Native text
 * arrives in UTF-16 while the protocol reports offsets in UTF-8 bytes. */
export async function exerciseWindowInput(
  window: Pick<Fixture, "frame" | "capture" | "field" | "slider"> & {
    input: NativeInput;
    observed: string[];
    finishPress(): void;
    rebindWithQueuedTab(): Promise<void>;
    down(): Promise<void>;
    up(): Promise<void>;
    move(): Promise<void>;
    blur(): Promise<void>;
    tab(): Promise<void>;
    mark(long?: boolean): Promise<void>;
    cancel(): Promise<void>;
    commit(): Promise<void>;
    insert(): Promise<void>;
  },
) {
  const { input, frame, capture, observed, field, slider } = window;
  async function post(send: () => Promise<void>, expected: string) {
    const start = observed.length;
    await send();
    await until(
      frame,
      () => observed.slice(start).includes(expected),
      "window " + expected,
    );
  }
  async function waitText(committed: string, mark?: string) {
    await until(
      frame,
      () =>
        input.nativeText?.text === committed &&
        input.nativeText?.composition?.text === mark,
      "AppKit text state",
    );
    assert.equal((await field.read()).text, committed);
    assert.equal(input.nativeText?.fence.target.entity, field.target.entity);
  }
  await post(window.down, "pointerDown");
  // Delay the application observer after a routed press. Native capture
  // must still reach the control before the application finishes that work.
  try {
    await window.move();
    await until(
      () => slider.read(),
      (state) => state.value === 1,
      "drag during pending press observer",
    );
  } finally {
    window.finishPress();
  }
  await post(window.up, "pointerUp");
  await post(window.down, "pointerDown");
  await post(window.blur, "blur");
  const held = (await slider.read()).value;
  await post(window.move, "pointerMove");
  await post(window.up, "pointerUp");
  assert.equal(
    (await slider.read()).value,
    held,
    "AppKit blur released capture",
  );
  await post(window.tab, "key");
  await post(window.tab, "key");
  await waitText("");
  const empty = await capture("focused");
  await window.mark();
  await waitText("", "漢🙂");
  assert.equal(input.nativeText?.composition?.caretEnd, 7);
  const marked = await capture("marked");
  assert.ok(
    compareImages(empty, marked).changedPixels > 20,
    "AppKit provisional edit painted",
  );
  await window.mark(true);
  await waitText("", "漢🙂".repeat(64));
  assert.equal(input.nativeText?.composition?.caretEnd, 7 * 64);
  await window.cancel();
  await waitText("");
  await window.mark();
  await waitText("", "漢🙂");
  await window.commit();
  await waitText("漢🙂");
  await window.insert();
  await waitText("漢🙂é🙂");
  await window.mark();
  await waitText("漢🙂é🙂", "漢🙂");
  await post(window.blur, "blur");
  await until(
    frame,
    () => input.nativeText === null,
    "AppKit editor lost focus",
  );
  assert.equal(
    (await field.read()).text,
    "漢🙂é🙂",
    "blur discarded uncommitted text",
  );
  const start = observed.length;
  await window.rebindWithQueuedTab();
  await post(window.blur, "blur");
  assert.ok(
    !observed.slice(start).includes("key"),
    "a key queued without an owner must not reach its replacement",
  );
  const committed = await capture("committed");
  assert.ok(
    compareImages(empty, committed).changedPixels > 20,
    "AppKit committed edit painted",
  );
}
