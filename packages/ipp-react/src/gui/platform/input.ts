import { htmlInputFor, type HtmlInputBinding } from "@ipp/client";
import type {
  GuiPhysicalContext,
  GuiPhysicalInput,
  GuiPhysicalKey,
  GuiInputRoutingOutcome,
  HostPhysicalInput,
  PresentationView,
  GuiNativeEdit,
  GuiTextFence,
  GuiPhysicalContextOptions,
} from "@ipp/client";
import {
  attachTextBridge,
  createTextBridgeModel,
  viewportToBridgeOffset,
} from "./text-bridge.js";
import {
  openUnhandledInputGate,
  closeUnhandledInputGate,
  trackUnhandledInputGate,
  settleUnhandledInputGateSubmission,
  type GuiUnhandledInputGate,
} from "./scene-input.js";
import { keyboardKeyToGuiKey } from "./keys.js";

export type GuiViewportPoint = readonly [number, number];
export type BrowserGuiInputCommand = (
  | GuiNativeEdit
  | {
      kind: "clientInput";
      input: Extract<
        import("@ipp/client").GuiClientInput,
        { kind: "key" | "text" }
      >;
    }
  | { kind: "key"; key: GuiPhysicalKey; shift?: boolean }
  | { kind: "multilineKey"; key: "enter" | "up" | "down"; shift?: boolean }
  | { kind: "blur" }
) & { readonly fence?: GuiTextFence };
export interface GuiInputSink {
  send(command: BrowserGuiInputCommand): void;
}

/** Physical keys sent as routed input rather than native text edits. */
const routedKeys: ReadonlySet<string> = new Set([
  "tab",
  "backTab",
  "escape",
  "up",
  "down",
  "space",
  "contextMenu",
  "f10",
]);

export interface CanvasGuiInputOptions extends GuiPhysicalContextOptions {
  /** Let a custom host keep its own canvas gestures and shortcuts. Captured pointers stay routed until release. */
  readonly acceptCanvasEvent?: (
    event: PointerEvent | WheelEvent | KeyboardEvent,
  ) => boolean;
  /** In multiline fields, submit with plain Enter and insert a break with Shift+Enter. */
  readonly submitOnEnter?: boolean;
  readonly unhandledInputGate?: GuiUnhandledInputGate;
  /** Opt one exact focused input into an application HTML form. */
  readonly textForm?: (
    target: import("@ipp/client").GuiTarget,
  ) => { form?: string; name?: string } | undefined;
  /**
   * GUI logical units one wheel notch scrolls; finite and positive,
   * {@link DEFAULT_GUI_WHEEL_STEP} by default or when invalid. See
   * {@link wheelDeltaToLogical} for choosing it.
   */
  readonly wheelStep?: number;
  readonly onError: (error: Error) => void;
  /** Hold later same-pointer DOM input through asynchronous down admission. */
  readonly awaitPointerDown?: boolean;
  /** Observe every correlated result; an admission promise may hold queued pointer input. */
  readonly onInputOutcome?: (
    input: GuiPhysicalInput,
    outcome: GuiInputRoutingOutcome,
  ) => void | Promise<void>;
  readonly onUnhandled?: (
    input: GuiPhysicalInput,
    outcome: GuiInputRoutingOutcome,
  ) => void;
}

/**
 * Default GUI logical units one wheel notch scrolls: an eighth of a 2-unit
 * ScrollView viewport.
 */
export const DEFAULT_GUI_WHEEL_STEP = 0.25;

/** CSS pixels one wheel notch reports in pixel mode (Chromium and Windows). */
const WHEEL_NOTCH_PIXELS = 100;

/** A stalled native hit cannot retain an unlimited stream of later replies. */
const MAX_PENDING_WHEEL_OUTCOMES = 64;

/** Lines one wheel notch reports in line mode (Firefox). */
const WHEEL_NOTCH_LINES = 3;

/** Notches one page counts in page mode: one viewport at the recommended
 * step of an eighth of the viewport per notch. */
const WHEEL_PAGE_NOTCHES = 8;

/**
 * Browser wheel deltas to GUI logical units.
 *
 * Browser deltas count CSS pixels, lines or pages, none of which relate to a
 * canvas's logical units: canvases are authored at any density and seen at any
 * projected size. Deltas therefore convert to wheel notches first, with
 * fractional notches for smooth pixel scrolling (trackpads), and each notch
 * scrolls `step` logical units. Choose the step as a fraction of the
 * ScrollView viewports the canvas shows, about an eighth of the smallest.
 */
export function wheelDeltaToLogical(
  deltaX: number,
  deltaY: number,
  deltaMode: number,
  step = DEFAULT_GUI_WHEEL_STEP,
): readonly [number, number] {
  const notches = (delta: number): number =>
    deltaMode === WheelEvent.DOM_DELTA_LINE
      ? delta / WHEEL_NOTCH_LINES
      : deltaMode === WheelEvent.DOM_DELTA_PAGE
        ? delta * WHEEL_PAGE_NOTCHES
        : delta / WHEEL_NOTCH_PIXELS;
  return [notches(deltaX) * step, notches(deltaY) * step];
}

/** DOM order enters one Host-owned physical context. Local capture only keeps
 * out-of-bounds releases observable; callbacks use committed effect observations.
 */
export function attachCanvasGuiInput(
  canvas: HTMLCanvasElement,
  context: GuiPhysicalContext,
  options: CanvasGuiInputOptions,
): (() => void) & { flushText(): Promise<void> } {
  let live = true;
  let htmlInput: HtmlInputBinding | undefined;
  const gateGeneration = openUnhandledInputGate(options.unhandledInputGate);
  const model = createTextBridgeModel(context.identity);
  let epoch = 0;
  let clientComposition = "";
  let working = false;
  let editing = Promise.resolve();
  let nativePendingBytes = 0;
  const nativePending: {
    command: BrowserGuiInputCommand;
    epoch: number;
    bytes: number;
  }[] = [];
  const report = (error: unknown) =>
    options.onError(error instanceof Error ? error : new Error(String(error)));
  // An invalid step is reported once and scrolls by the default instead.
  let wheelStep = options.wheelStep ?? DEFAULT_GUI_WHEEL_STEP;
  if (!Number.isFinite(wheelStep) || wheelStep <= 0) {
    report(
      new RangeError(
        `GUI wheel step must be finite and positive, not ${wheelStep}`,
      ),
    );
    wheelStep = DEFAULT_GUI_WHEEL_STEP;
  }
  const drainNative = async () => {
    working = true;
    try {
      while (live && !context.isClosed && nativePending.length) {
        const entry = nativePending.shift()!;
        nativePendingBytes -= entry.bytes;
        if (entry.epoch !== epoch) continue;
        const command = entry.command;
        const clientState = context.nativeText;
        if (clientState?.clientInput && command.kind !== "blur") {
          const fence = command.fence ?? clientState.fence;
          let input:
            | Extract<
                import("@ipp/client").GuiClientInput,
                { kind: "key" | "text" }
              >
            | undefined;
          switch (command.kind) {
            case "clientInput":
              input = command.input;
              break;
            case "text":
              input = { kind: "text", text: command.text };
              break;
            case "composition":
              clientComposition = command.text;
              break;
            case "commitComposition":
              input = { kind: "text", text: clientComposition };
              clientComposition = "";
              break;
            case "cancelComposition":
              clientComposition = "";
              break;
            case "selection":
              break;
            case "key": {
              const key = {
                backspace: "Backspace",
                delete: "Delete",
                enter: "Enter",
                tab: "Tab",
                backTab: "Tab",
                escape: "Escape",
                left: "ArrowLeft",
                right: "ArrowRight",
                up: "ArrowUp",
                down: "ArrowDown",
                home: "Home",
                end: "End",
                space: " ",
                contextMenu: "ContextMenu",
                f10: "F10",
                selectAll: "a",
              }[command.key];
              input = {
                kind: "key",
                key,
                code: command.key === "selectAll" ? "KeyA" : key,
                modifiers: command.key === "selectAll" ? 2 : 0,
                repeat: false,
                pressed: true,
              };
              break;
            }
          }
          if (input) {
            const outcome = await context.send({
              kind: "clientInput",
              fence,
              input,
            });
            if (outcome.rejected || outcome.cancelled || outcome.error)
              throw new Error(outcome.error ?? "Client input cancelled");
          }
          continue;
        }
        if (command.kind === "clientInput") continue;
        if (command.kind === "multilineKey") {
          if (clientState?.multiline)
            await context.send({
              kind: "key",
              key: command.key,
              ...(command.shift ? { shift: true } : {}),
            });
          continue;
        }
        if (
          command.kind === "blur" ||
          (command.kind === "key" && routedKeys.has(command.key))
        ) {
          await context.send(command as GuiPhysicalInput);
          continue;
        }
        const state = context.nativeText;
        if (!state) continue;
        const outcome = await context.editText(
          command.fence ?? state.fence,
          command as GuiNativeEdit,
        );
        if (outcome.rejected || outcome.cancelled || outcome.error) {
          nativePending.length = 0;
          nativePendingBytes = 0;
          report(new Error(outcome.error ?? "Native text edit cancelled"));
        }
      }
    } catch (error) {
      nativePending.length = 0;
      nativePendingBytes = 0;
      if (live) report(error);
    } finally {
      working = false;
    }
  };
  const sink: GuiInputSink = {
    send(command) {
      if (!live || context.isClosed) return;
      const payload = command.kind === "clientInput" ? command.input : command;
      const bytes =
        payload.kind === "text" || payload.kind === "composition"
          ? new TextEncoder().encode(payload.text).length +
            ("structured" in payload
              ? new TextEncoder().encode(payload.structured).length
              : 0)
          : 128;
      if (
        nativePending.length >= (context.nativeText?.clientInput ? 1024 : 32) ||
        nativePendingBytes + bytes > 1024 * 1024
      )
        throw new Error("Native text ingress capacity exceeded");
      nativePendingBytes += bytes;
      nativePending.push({ command, epoch, bytes });
      if (!working) editing = drainNative();
    },
  };
  const bridge = attachTextBridge(canvas.parentElement ?? document.body, sink, {
    onError: report,
    submitOnEnter: options.submitOnEnter ?? false,
    retainFocus: (target) => htmlInput?.contains(target) ?? false,
    getFocusToken: model.token,
    readCommitted: () => {
      if (htmlInput) return null;
      const committed = model.committed();
      return committed?.fence && !committed.clientInput && options.textForm
        ? { ...committed, ...options.textForm(committed.fence.target) }
        : committed;
    },
    onLocalSelection: (selection) =>
      model.noteLocalSelection(selection.start, selection.end),
  });
  const textSubscription = context.onText((state, origin) => {
    const before = model.token();
    const changed = model.observe(state);
    // Layout publications can move the caret at the same edit generation.
    // They must not discard queued keystrokes or interrupt an active IME.
    if (!changed) return;
    if (origin === "notification" && model.token() !== before) {
      epoch += 1;
      clientComposition = "";
      nativePending.length = 0;
      nativePendingBytes = 0;
      bridge.invalidate();
    }
    const nextHtmlInput = state?.clientInput
      ? htmlInputFor(canvas, state.fence.target)
      : undefined;
    if (htmlInput !== nextHtmlInput) htmlInput?.deactivate();
    htmlInput = nextHtmlInput;
    const ownedFocus = document.activeElement === bridge.element;
    bridge.syncFromCore();
    if (htmlInput) {
      htmlInput.activate(() => {
        void context.send({ kind: "blur" }).catch(report);
      });
      return;
    }
    if (state && document.hasFocus())
      bridge.element.focus({ preventScroll: true });
    else if (ownedFocus && !context.isClosed && document.hasFocus())
      canvas.focus({ preventScroll: true });
  });
  // DOM pointer IDs are signed Web IDL longs. Preserve their bits on the
  // unsigned Host protocol and keep the original ID for DOM capture calls.
  const pointerId = (event: PointerEvent) => BigInt(event.pointerId >>> 0);
  const captures = new Map<bigint, number>();
  const originalTabIndex = canvas.getAttribute("tabindex");
  if (originalTabIndex === null) canvas.tabIndex = 0;
  const originalTouchAction = canvas.style.touchAction;
  canvas.style.touchAction = "none";
  const point = (event: MouseEvent): readonly [number, number] => {
    const rect = canvas.getBoundingClientRect();
    return [
      (event.clientX - rect.left) / rect.width,
      (event.clientY - rect.top) / rect.height,
    ];
  };
  const release = (pointer: bigint) => {
    const domId = captures.get(pointer);
    if (domId === undefined) return;
    captures.delete(pointer);
    if (canvas.hasPointerCapture(domId)) canvas.releasePointerCapture(domId);
  };
  interface HoverInput {
    readonly pointer: bigint;
    live: boolean;
  }
  const pendingHovers = new Set<HoverInput>();
  const hoverInputs = new WeakMap<GuiPhysicalInput, HoverInput>();
  const retireHovers = (pointer?: bigint) => {
    for (const hover of pendingHovers) {
      if (pointer !== undefined && hover.pointer !== pointer) continue;
      hover.live = false;
      pendingHovers.delete(hover);
    }
  };
  const endings = new Map<bigint, Promise<void>>();
  const admissions = new Map<
    bigint,
    { queued: GuiPhysicalInput[]; live: boolean }
  >();
  let wheelGeneration = 0;
  let wheelTail = Promise.resolve();
  let wheelSeen = false;
  const wheelWaiters = new Set<() => void>();
  const retireWheels = () => {
    ++wheelGeneration;
    for (const release of [...wheelWaiters]) release();
    wheelTail = Promise.resolve();
    wheelSeen = false;
  };
  const notifyCancellation = (pointer?: bigint) => {
    try {
      void Promise.resolve(
        options.onInputOutcome?.(
          pointer === undefined
            ? { kind: "blur" }
            : { kind: "pointerCancel", pointer },
          {
            disposition: "blocked",
            applied: 0,
            rejected: 0,
            cancelled: 1,
          },
        ),
      ).catch((error: unknown) => {
        if (live)
          options.onError(
            error instanceof Error ? error : new Error(String(error)),
          );
      });
    } catch (error) {
      if (live)
        options.onError(
          error instanceof Error ? error : new Error(String(error)),
        );
    }
  };
  const cancelAdmissions = (pointer?: bigint) => {
    if (pointer === undefined) endings.clear();
    else endings.delete(pointer);
    for (const [id, admission] of admissions) {
      if (pointer !== undefined && pointer !== id) continue;
      admission.live = false;
      admission.queued.length = 0;
      admissions.delete(id);
    }
  };
  const dispatch = (input: GuiPhysicalInput): Promise<void> => {
    if (!live || context.isClosed) return Promise.resolve();
    const hover = hoverInputs.get(input);
    let wheel:
      | { previous: Promise<void>; release(): void; generation: number }
      | undefined;
    if (input.kind === "wheel") {
      if (wheelWaiters.size >= MAX_PENDING_WHEEL_OUTCOMES) {
        notifyCancellation();
        retireWheels();
        report(
          new Error(
            "Wheel outcome backlog exceeded its limit; pending scene wheel delivery was canceled",
          ),
        );
      }
      wheelSeen = true;
      const previous = wheelTail;
      let resolve!: () => void;
      const release = () => {
        wheelWaiters.delete(release);
        resolve();
      };
      wheelTail = new Promise<void>((accept) => {
        resolve = accept;
      });
      wheelWaiters.add(release);
      wheel = { previous, release, generation: wheelGeneration };
    }
    const submission = trackUnhandledInputGate(
      options.unhandledInputGate,
      gateGeneration,
      input,
    );
    return context
      .send(input)
      .then(async (outcome) => {
        // Native sends stay concurrent. Only callback invocation waits for earlier
        // wheel replies; application promises never delay the next invocation.
        if (wheel) await wheel.previous;
        try {
          if (
            (hover && !hover.live) ||
            (wheel && wheel.generation !== wheelGeneration)
          ) {
            settleUnhandledInputGateSubmission(
              options.unhandledInputGate,
              submission,
            );
            return;
          }
          settleUnhandledInputGateSubmission(
            options.unhandledInputGate,
            submission,
            outcome,
          );
          if (!live) return;
          if (
            outcome.rejected ||
            outcome.cancelled ||
            outcome.error !== undefined
          ) {
            cancelAdmissions("pointer" in input ? input.pointer : undefined);
            for (const pointer of captures.keys()) release(pointer);
            const completion = options.onInputOutcome?.(input, outcome);
            wheel?.release();
            await completion;
            return;
          }
          if (input.kind === "pointerDown" && outcome.disposition !== "routed")
            release(input.pointer);
          if (
            input.kind === "wheel" &&
            outcome.remaining?.some((value) => value !== 0)
          )
            options.onUnhandled?.(
              { ...input, delta: outcome.remaining },
              outcome,
            );
          else if (
            outcome.disposition === "miss" ||
            outcome.disposition === "unhandled"
          )
            options.onUnhandled?.(input, outcome);
          const completion = options.onInputOutcome?.(input, outcome);
          wheel?.release();
          await completion;
        } finally {
          wheel?.release();
        }
      })
      .catch(async (error: unknown) => {
        if (wheel) await wheel.previous;
        settleUnhandledInputGateSubmission(
          options.unhandledInputGate,
          submission,
        );
        if (wheel) wheel.release();
        if (
          (hover && !hover.live) ||
          (wheel && wheel.generation !== wheelGeneration)
        )
          return;
        if (wheel) notifyCancellation();
        const pointers =
          "pointer" in input ? [input.pointer] : [...captures.keys()];
        cancelAdmissions("pointer" in input ? input.pointer : undefined);
        for (const pointer of pointers) notifyCancellation(pointer);
        for (const pointer of captures.keys()) release(pointer);
        if (live)
          options.onError(
            error instanceof Error ? error : new Error(String(error)),
          );
      })
      .finally(() => {
        if (hover) pendingHovers.delete(hover);
      });
  };
  const send = (input: GuiPhysicalInput) => {
    if (!live || context.isClosed) return;
    if (input.kind === "pointerDown" || input.kind === "pointerCancel")
      retireHovers(input.pointer);
    else if (input.kind === "blur") retireHovers();
    if (
      input.kind === "pointerDown" ||
      input.kind === "blur" ||
      input.kind === "pointerCancel"
    )
      retireWheels();
    if (input.kind === "blur" || input.kind === "pointerCancel") {
      cancelAdmissions(
        input.kind === "pointerCancel" ? input.pointer : undefined,
      );
      void dispatch(input);
      return;
    }
    const pointer = "pointer" in input ? input.pointer : undefined;
    if (pointer !== undefined && admissions.has(pointer)) {
      admissions.get(pointer)!.queued.push(input);
      return;
    }
    if (
      input.kind === "pointerDown" &&
      options.awaitPointerDown &&
      options.onInputOutcome
    ) {
      const admission = { queued: [] as GuiPhysicalInput[], live: true };
      admissions.set(input.pointer, admission);
      const ending = endings.get(input.pointer);
      const work = ending
        ? ending.then(() =>
            admission.live && live && !context.isClosed
              ? dispatch(input)
              : undefined,
          )
        : dispatch(input);
      void work.finally(() => {
        if (!admission.live || !live || context.isClosed) return;
        admissions.delete(input.pointer);
        for (const queued of admission.queued) send(queued);
        admission.queued.length = 0;
      });
      return;
    }
    const work = dispatch(input);
    if (input.kind === "pointerUp" && options.awaitPointerDown) {
      endings.set(input.pointer, work);
      void work.finally(() => {
        if (endings.get(input.pointer) === work) endings.delete(input.pointer);
      });
    }
  };
  const down = (event: PointerEvent) => {
    if (
      !live ||
      event.button < 0 ||
      event.button > 2 ||
      options.acceptCanvasEvent?.(event) === false
    )
      return;
    if (event.button !== 0) {
      event.preventDefault();
      send({
        kind: "pointerDown",
        pointer: pointerId(event),
        point: point(event),
        button: event.button === 1 ? "auxiliary" : "secondary",
      });
      return;
    }
    if (!context.nativeText) canvas.focus({ preventScroll: true });
    epoch += 1;
    nativePending.length = 0;
    nativePendingBytes = 0;
    model.noteActivation();
    captures.set(pointerId(event), event.pointerId);
    canvas.setPointerCapture(event.pointerId);
    send({
      kind: "pointerDown",
      pointer: pointerId(event),
      point: point(event),
    });
    event.preventDefault();
  };
  const move = (event: PointerEvent) => {
    if (
      !captures.has(pointerId(event)) &&
      options.acceptCanvasEvent?.(event) === false
    )
      return;
    const input: GuiPhysicalInput = {
      kind: "pointerMove",
      pointer: pointerId(event),
      point: point(event),
    };
    // Classify when the DOM event arrives, before an admission queue can outlive
    // its physical press. A late hover reply must not cancel or move a newer grab.
    if (event.buttons === 0) {
      const hover = { pointer: input.pointer, live: true };
      pendingHovers.add(hover);
      hoverInputs.set(input, hover);
    }
    send(input);
  };
  const up = (event: PointerEvent) => {
    if (event.button < 0 || event.button > 2) return;
    if (
      !captures.has(pointerId(event)) &&
      options.acceptCanvasEvent?.(event) === false
    )
      return;
    if (event.button !== 0) {
      send({
        kind: "pointerUp",
        pointer: pointerId(event),
        point: point(event),
        button: event.button === 1 ? "auxiliary" : "secondary",
      });
      return;
    }
    send({
      kind: "pointerUp",
      pointer: pointerId(event),
      point: point(event),
    });
    release(pointerId(event));
    if (context.nativeText && !htmlInput) {
      const container = canvas.parentElement ?? document.body;
      const offset = viewportToBridgeOffset(
        point(event),
        canvas.getBoundingClientRect(),
        container.getBoundingClientRect(),
      );
      bridge.placeAt(offset.x, offset.y);
      bridge.focusFromGesture({ trigger: "tap", isTrusted: event.isTrusted });
    }
  };
  const cancel = (event: PointerEvent) => {
    if (!captures.has(pointerId(event))) return;
    send({ kind: "pointerCancel", pointer: pointerId(event) });
    release(pointerId(event));
  };
  const wheel = (event: WheelEvent) => {
    if (options.acceptCanvasEvent?.(event) === false) return;
    const [x, y] = wheelDeltaToLogical(
      event.deltaX,
      event.deltaY,
      event.deltaMode,
      wheelStep,
    );
    send({
      kind: "wheel",
      point: point(event),
      delta: [x, y],
      ...(event.shiftKey ? { shift: true } : {}),
    });
    event.preventDefault();
  };
  const key = (event: KeyboardEvent) => {
    if (options.acceptCanvasEvent?.(event) === false) return;
    if (event.isComposing || event.ctrlKey || event.metaKey || event.altKey)
      return;
    const key = keyboardKeyToGuiKey(event.key, event.shiftKey);
    if (!key) {
      if (/^[\p{Alphabetic}\p{Number}]$/u.test(event.key)) {
        send({ kind: "typeahead", character: event.key });
        event.preventDefault();
      }
      return;
    }
    if (key === "backspace" || key === "delete") return;
    send({ kind: "key", key, ...(event.shiftKey ? { shift: true } : {}) });
    event.preventDefault();
  };
  // Context requests go to the runtime, so the browser's own menu never opens
  // over the canvas or its native text buffer; the decision cannot wait for
  // the asynchronous routing outcome.
  const contextMenu = (event: Event) => event.preventDefault();
  const blur = () => {
    send({ kind: "blur" });
    for (const pointer of captures.keys()) release(pointer);
  };
  const canvasBlur = (event: FocusEvent) => {
    if (
      event.relatedTarget !== bridge.element &&
      !htmlInput?.contains(event.relatedTarget)
    )
      blur();
  };
  const bridgeKey = (event: KeyboardEvent) => {
    if (event.key === "Tab") {
      event.preventDefault();
      if (context.nativeText === null) canvas.focus({ preventScroll: true });
    }
  };
  bridge.element.addEventListener("keydown", bridgeKey);
  bridge.element.addEventListener("contextmenu", contextMenu);
  canvas.addEventListener("contextmenu", contextMenu);
  canvas.addEventListener("pointerdown", down);
  canvas.addEventListener("pointermove", move);
  canvas.addEventListener("pointerup", up);
  canvas.addEventListener("pointercancel", cancel);
  canvas.addEventListener("lostpointercapture", cancel);
  canvas.addEventListener("wheel", wheel, { passive: false });
  canvas.addEventListener("keydown", key);
  canvas.addEventListener("blur", canvasBlur);
  window.addEventListener("blur", blur);
  const detach = () => {
    if (!live) return;
    retireHovers();
    if (wheelSeen) notifyCancellation();
    retireWheels();
    const pointers = new Set(captures.keys());
    for (const pointer of admissions.keys()) pointers.add(pointer);
    for (const pointer of endings.keys()) pointers.add(pointer);
    for (const pointer of pointers) notifyCancellation(pointer);
    live = false;
    htmlInput?.deactivate();
    htmlInput = undefined;
    cancelAdmissions();
    closeUnhandledInputGate(options.unhandledInputGate, gateGeneration);
    epoch += 1;
    nativePending.length = 0;
    nativePendingBytes = 0;
    textSubscription();
    bridge.element.removeEventListener("keydown", bridgeKey);
    bridge.element.removeEventListener("contextmenu", contextMenu);
    canvas.removeEventListener("contextmenu", contextMenu);
    bridge.dispose();
    for (const pointer of captures.keys()) release(pointer);
    canvas.removeEventListener("pointerdown", down);
    canvas.removeEventListener("pointermove", move);
    canvas.removeEventListener("pointerup", up);
    canvas.removeEventListener("pointercancel", cancel);
    canvas.removeEventListener("lostpointercapture", cancel);
    canvas.removeEventListener("wheel", wheel);
    canvas.removeEventListener("keydown", key);
    canvas.removeEventListener("blur", canvasBlur);
    window.removeEventListener("blur", blur);
    if (originalTabIndex === null) canvas.removeAttribute("tabindex");
    else canvas.setAttribute("tabindex", originalTabIndex);
    canvas.style.touchAction = originalTouchAction;
  };
  const unsubscribe = context.onClose(detach);
  const cancelNative = context.onCancel((event) => {
    for (const pointer of event.pointers) retireHovers(pointer);
    if (wheelSeen) notifyCancellation();
    retireWheels();
    for (const pointer of event.pointers) {
      cancelAdmissions(pointer);
      release(pointer);
      notifyCancellation(pointer);
    }
  });
  function disconnect() {
    unsubscribe();
    cancelNative();
    detach();
  }
  // An external submit button or a view change must not overtake edits
  // already received by the native bridge.
  return Object.assign(disconnect, { flushText: () => editing });
}

/** Snapshot the configuration retained by a physical context and DOM listeners. */
function inputConfiguration(
  options: CanvasGuiInputOptions,
): CanvasGuiInputOptions {
  return {
    ...options,
    ...(options.blockers
      ? {
          blockers: options.blockers.map((blocker) => ({
            ...blocker,
            world: { ...blocker.world },
          })),
        }
      : {}),
  };
}

function sameInputConfiguration(
  left: CanvasGuiInputOptions,
  right: CanvasGuiInputOptions,
): boolean {
  const identities = (options: CanvasGuiInputOptions) =>
    (options.blockers ?? [])
      .map(
        ({ world, entity, incarnation }) =>
          `${world.id}:${world.incarnation}:${entity}:${incarnation}`,
      )
      .sort();
  const a = identities(left);
  const b = identities(right);
  return (
    Object.is(
      left.wheelStep ?? DEFAULT_GUI_WHEEL_STEP,
      right.wheelStep ?? DEFAULT_GUI_WHEEL_STEP,
    ) &&
    !!left.presentedPointerEdges === !!right.presentedPointerEdges &&
    left.awaitPointerDown === right.awaitPointerDown &&
    left.acceptCanvasEvent === right.acceptCanvasEvent &&
    left.submitOnEnter === right.submitOnEnter &&
    left.unhandledInputGate === right.unhandledInputGate &&
    a.length === b.length &&
    a.every((value, index) => value === b[index])
  );
}

/** A physical view lifetime, independent of authoring sessions. */
export class CanvasGuiInput {
  private generation = 0;
  private context: GuiPhysicalContext | undefined;
  private readonly retiring = new Set<GuiPhysicalContext>();
  private detach: (() => void) | undefined;
  private stopped = false;
  private view: PresentationView | null = null;
  private pending: Promise<void> = Promise.resolve();
  private configuration: CanvasGuiInputOptions;

  constructor(
    private readonly canvas: HTMLCanvasElement,
    private readonly input: HostPhysicalInput,
    private options: CanvasGuiInputOptions,
  ) {
    this.configuration = inputConfiguration(options);
  }

  /** Callback updates retain capture; physical configuration changes release it. */
  update(options: CanvasGuiInputOptions): Promise<void> {
    if (this.stopped) return this.pending;
    this.options = options;
    const configuration = inputConfiguration(options);
    if (sameInputConfiguration(this.configuration, configuration))
      return this.pending;
    this.configuration = configuration;
    return this.select(this.view);
  }

  select(view: PresentationView | null): Promise<void> {
    this.view = this.stopped ? null : view;
    const generation = ++this.generation;
    const configuration = this.configuration;
    const selected = this.view;
    if (this.context) this.retiring.add(this.context);
    this.context = undefined;
    this.detach?.();
    this.detach = undefined;
    // Serialize acquisitions and releases: a late open must close before a new
    // one can own the same presented root. Detach native capture immediately.
    const work = this.pending.then(async () => {
      await this.releaseRetiring();
      if (!selected || generation !== this.generation || this.stopped) return;
      const context = await this.input.open(selected, configuration);
      if (generation !== this.generation || this.stopped) {
        this.retiring.add(context);
        await this.releaseRetiring();
        return;
      }
      this.context = context;
      try {
        this.detach = attachCanvasGuiInput(this.canvas, context, {
          ...configuration,
          onError: (error) => this.options.onError(error),
          onUnhandled: (input, outcome) =>
            this.options.onUnhandled?.(input, outcome),
          onInputOutcome: (input, outcome) =>
            this.options.onInputOutcome?.(input, outcome),
        });
      } catch (error) {
        this.context = undefined;
        this.retiring.add(context);
        await this.releaseRetiring();
        throw error;
      }
    });
    // Keep later cleanup runnable after an earlier failed acquisition.
    this.pending = work.catch(() => {});
    return work;
  }

  private async releaseRetiring(): Promise<void> {
    for (const context of this.retiring) {
      await context.close();
      // A request not sent may be retried by the next select/close. Retain its
      // ownership until release succeeds so acquisition cannot overtake it.
      this.retiring.delete(context);
    }
  }

  close(): Promise<void> {
    this.stopped = true;
    return this.select(null);
  }
}
