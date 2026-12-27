import type { GuiTextFence, GuiNativeTextState } from "@ipp/client";
import type {
  BrowserGuiInputCommand,
  GuiInputSink,
  GuiViewportPoint,
} from "./input.js";
import { keyboardKeyToGuiKey } from "./keys.js";
import {
  createImeBridge,
  isComposingKeyEvent,
  shouldSkipBeforeInput,
  utf8ByteLength,
  type ImeBridge,
} from "./ime.js";
import {
  CLIPBOARD_TEXT_MAX_BYTES,
  TOKEN_DOCUMENT_CLIPBOARD_TYPE,
  copyFocusedTextToClipboard,
  pasteClipboardToFocusedInput,
  resolveClipboardReader,
  resolveClipboardWriter,
  type ClipboardTextReader,
} from "./clipboard.js";
import {
  resolveVirtualKeyboard,
  shouldShowSoftKeyboard,
  type SoftKeyboardRequest,
} from "./soft-keyboard.js";

/** Native editable buffer bridge for GUI text inputs.
 *
 * Platform adapter for the optional `@ipp/react/gui` entry point: while
 * the canvas relay owns pointer, wheel and keyboard routing, real
 * editable text needs a natively focusable buffer for the OS IME,
 * soft keyboard and clipboard to target. This module mounts one hidden
 * `textarea` beside the canvas, keeps it focused only from trusted
 * activation gestures, and forwards every edit through the ordered sink
 * as ordinary `text` / composition / selection commands. Core keeps sole
 * text authority at all times: the buffer value is synced back from
 * committed core text, local edits `preventDefault` and forward instead
 * of applying, and every platform failure sends nothing.
 *
 * Focus fencing: every text, selection and composition command carries the
 * runtime fence (input context, target and focus generation) of the
 * committed state the buffer last synchronized from, so
 * core rejects edits that raced a focus move, entity removal, session change
 * or external replacement as conflicts without writing. A clipboard paste
 * stamps the fence observed when the read started. The optional focus
 * token additionally cancels delayed paste and selection reads locally
 * before they reach the runtime.
 *
 * Caret units: core offsets index UTF-8 bytes while the DOM selects in
 * UTF-16 units; the conversion helpers below translate both ways snapped
 * to code-point boundaries. Candidate placement is caller-driven through
 * {@link TextBridgeHandle.placeAt} (last interaction point by default);
 * committed caret geometry arrives through the sync reader.
 *
 * Headless use imports no DOM dependencies: platform objects resolve
 * inside `attachTextBridge` only; every helper below is pure.
 */

/** Committed core text driving one buffer sync. Offsets index UTF-8 bytes. */
export interface TextBridgeCommitted {
  readonly text: string;
  readonly caretUtf8: number;
  readonly anchorUtf8: number | null;
  readonly composing?: boolean;
  /** Mask native presentation while preserving the editable Unicode buffer. */
  readonly masked?: boolean;
  readonly multiline?: boolean;
  readonly readOnly?: boolean;
  readonly purpose?: GuiNativeTextState["purpose"];
  readonly form?: string;
  readonly name?: string;
  /** The native buffer captures input without an editable core value. */
  readonly clientInput?: boolean;
  /** Runtime fence stamped on edits made against this text. */
  readonly fence?: GuiTextFence;
}

/** Stamp one text, selection or composition command with a fence; other
 * commands and unfenced sends pass through unchanged. */
export function stampTextFence(
  command: BrowserGuiInputCommand,
  fence: GuiTextFence | undefined,
): BrowserGuiInputCommand {
  if (fence === undefined) return command;
  switch (command.kind) {
    case "clientInput":
    case "text":
    case "navigate":
    case "replaceRange":
    case "selection":
    case "composition":
    case "commitComposition":
    case "cancelComposition":
    case "key":
      return { ...command, fence };
    default:
      return command;
  }
}

/** The fence a native buffer stamps after observing one focus state. */
export function textFenceOf(state: GuiNativeTextState): GuiTextFence {
  return state.fence;
}

export interface TextBridgeOptions {
  readonly submitOnEnter?: boolean;
  readonly onError?: (error: Error) => void;
  /** Stable focus identity; see the module fencing note. */
  readonly getFocusToken?: () => unknown;
  /** Committed core text for the focused input, or null when unfocused. */
  readonly readCommitted?: () => TextBridgeCommitted | null;
  /** Observe user-driven buffer selections in core UTF-8 bytes; feeds fencing state. */
  readonly onLocalSelection?: (selection: TextBridgeLocalSelection) => void;
  /** `inputmode` for soft keyboards; defaults to `"text"`. */
  readonly inputMode?: string;
  /** Transfer native focus to an authorized client DOM editor without blurring core. */
  readonly retainFocus?: (target: EventTarget | null) => boolean;
}

export interface TextBridgeHandle {
  /** The mounted buffer element. */
  readonly element: HTMLTextAreaElement;
  /** Move the buffer (IME candidate anchor) to container CSS pixels. */
  placeAt(x: number, y: number): void;
  /** Sync the buffer from committed core text; false without a reader. */
  syncFromCore(): boolean;
  /** Fence delayed native composition after an external focus/value change. */
  invalidate(): void;
  /** Focus the buffer and request the soft keyboard on trusted gestures. */
  focusFromGesture(request: SoftKeyboardRequest): void;
  /** Focus-fenced clipboard paste into the core-focused input. */
  paste(reader: ClipboardTextReader | undefined): Promise<boolean>;
  /** Cancel composition, blur and remove the buffer. */
  dispose(): void;
}

/** Selected authoritative committed text, or null when copy/cut is invalid. */
export function selectedCommittedText(
  committed: TextBridgeCommitted | null,
): string | null {
  if (committed === null || committed.composing) return null;
  const anchor = committed.anchorUtf8 ?? committed.caretUtf8;
  const start = Math.min(anchor, committed.caretUtf8);
  const end = Math.max(anchor, committed.caretUtf8);
  if (start === end) return null;
  return committed.text.slice(
    utf8BytesToUtf16Units(committed.text, start),
    utf8BytesToUtf16Units(committed.text, end),
  );
}

/** UTF-16 code units to UTF-8 bytes, snapped to code-point boundaries. */
export function utf16UnitsToUtf8Bytes(text: string, units: number): number {
  const target = Math.max(0, Math.min(Math.floor(units), text.length));
  let seenUnits = 0;
  let bytes = 0;
  for (const point of text) {
    if (seenUnits + point.length > target) break;
    seenUnits += point.length;
    bytes += utf8ByteLength(point);
    if (seenUnits >= target) break;
  }
  return bytes;
}

/** UTF-8 bytes to UTF-16 code units, snapped to code-point boundaries. */
export function utf8BytesToUtf16Units(text: string, bytes: number): number {
  const target = Math.max(0, Math.min(Math.floor(bytes), utf8ByteLength(text)));
  let seenBytes = 0;
  let units = 0;
  for (const point of text) {
    const pointBytes = utf8ByteLength(point);
    if (seenBytes + pointBytes > target) break;
    seenBytes += pointBytes;
    units += point.length;
    if (seenBytes >= target) break;
  }
  return units;
}

/** Snap a UTF-8 byte offset to code-point boundaries, clamped to the text. */
export function clampUtf8Offset(text: string, offset: number): number {
  if (!Number.isFinite(offset)) return 0;
  const total = utf8ByteLength(text);
  const target = Math.floor(offset);
  if (target <= 0) return 0;
  if (target >= total) return total;
  let seen = 0;
  for (const point of text) {
    const next = seen + utf8ByteLength(point);
    if (next > target) break;
    seen = next;
  }
  return seen;
}

/** Container CSS pixels for the bridge anchor from a normalized viewport point. */
export interface BridgeContainerPoint {
  readonly x: number;
  readonly y: number;
}

/** Map a normalized canvas viewport point to container CSS pixels.
 *
 * Pure placement math for {@link TextBridgeHandle.placeAt}: the canvas rect
 * and its container rect come from `getBoundingClientRect`, so device-pixel
 * ratio cancels and out-of-canvas points extend linearly.
 */
export function viewportToBridgeOffset(
  viewport: GuiViewportPoint,
  canvasRect: {
    readonly left: number;
    readonly top: number;
    readonly width: number;
    readonly height: number;
  },
  containerRect: { readonly left: number; readonly top: number },
): BridgeContainerPoint {
  return {
    x: canvasRect.left - containerRect.left + viewport[0] * canvasRect.width,
    y: canvasRect.top - containerRect.top + viewport[1] * canvasRect.height,
  };
}

/** Focus identity plus native text generation fencing one text-bridge sync. */
export interface TextBridgeTarget {
  readonly context: bigint;
  readonly fence: GuiTextFence;
}

/** User-driven buffer selection in core UTF-8 byte offsets. `start` is the
 * anchor and `end` is the caret, so backward selections retain direction. */
export interface TextBridgeLocalSelection {
  readonly start: number;
  readonly end: number;
}

/** Focus/generation-fenced view of runtime text state for one bridge.
 *
 * Pure store with no DOM: the canvas flow folds the authoritative transient
 * focus record from runtime observations and reads the synchronous
 * `token`/`committed` accessors back out for the bridge options. Core stays
 * authoritative; no focus, text, selection or composition state is inferred
 * from control commits.
 *
 * The token includes session, input-context/focus generations and complete
 * target identity. A local activation or selection
 * also advances an adapter fence so delayed clipboard reads cannot land
 * after a newer user intent while the runtime observation is in flight.
 */
export interface TextBridgeModel {
  /** Stable focus identity for `getFocusToken`; varies on every change. */
  token(): string;
  /** Committed text plus caret for `readCommitted`; null while unfocused. */
  committed(): TextBridgeCommitted | null;
  /** Fold one authoritative runtime focus update; undefined means no update. */
  observe(state: GuiNativeTextState | null | undefined): boolean;
  /** One local activation (trusted tap, Tab/Escape); invalidates in-flight reads. */
  noteActivation(): void;
  /** Track a user-driven buffer selection (core UTF-8 bytes); never syncs. */
  noteLocalSelection(start: number, end: number): void;
  /** Drop focus and text on blur, detach or session teardown. */
  clear(): void;
}

/** Create the fenced runtime-text view for one client session. */
export function createTextBridgeModel(session: bigint): TextBridgeModel {
  let focus: GuiNativeTextState | null = null;
  let localFence = 0;
  let needsResync = false;
  const sameState = (
    left: GuiNativeTextState,
    right: GuiNativeTextState,
  ): boolean =>
    left.fence.target.world.id === right.fence.target.world.id &&
    left.fence.target.world.incarnation ===
      right.fence.target.world.incarnation &&
    left.fence.target.entity === right.fence.target.entity &&
    left.fence.target.component === right.fence.target.component &&
    left.fence.target.incarnation === right.fence.target.incarnation &&
    left.fence.generation === right.fence.generation &&
    left.text === right.text &&
    left.masked === right.masked &&
    left.multiline === right.multiline &&
    left.readOnly === right.readOnly &&
    left.purpose === right.purpose &&
    left.selectionStart === right.selectionStart &&
    left.selectionEnd === right.selectionEnd &&
    left.composition?.text === right.composition?.text &&
    left.composition?.caretStart === right.composition?.caretStart &&
    left.composition?.caretEnd === right.composition?.caretEnd;
  return {
    token(): string {
      const head = `s${session.toString(10)}:l${localFence}`;
      const current = focus;
      if (current === null) return head;
      const { target, generation } = current.fence;
      return `${head}:w${target.world.id}:${target.world.incarnation}:e${target.entity}:c${target.component}:${target.incarnation}:f${generation}`;
    },
    committed(): TextBridgeCommitted | null {
      const current = focus;
      if (current === null) return null;
      const composition = current.composition;
      if (composition !== undefined) {
        const start = Math.min(current.selectionStart, current.selectionEnd);
        const end = Math.max(current.selectionStart, current.selectionEnd);
        const startUnits = utf8BytesToUtf16Units(current.text, start);
        const endUnits = utf8BytesToUtf16Units(current.text, end);
        const text = `${current.text.slice(0, startUnits)}${composition.text}${current.text.slice(endUnits)}`;
        return {
          text,
          caretUtf8:
            start + clampUtf8Offset(composition.text, composition.caretEnd),
          anchorUtf8:
            start + clampUtf8Offset(composition.text, composition.caretStart),
          composing: true,
          masked: current.masked,
          ...(current.multiline ? { multiline: true } : {}),
          ...(current.readOnly ? { readOnly: true } : {}),
          ...(current.purpose ? { purpose: current.purpose } : {}),
          fence: textFenceOf(current),
        };
      }
      return {
        text: current.text,
        masked: current.masked,
        ...(current.multiline ? { multiline: true } : {}),
        ...(current.readOnly ? { readOnly: true } : {}),
        ...(current.purpose ? { purpose: current.purpose } : {}),
        ...(current.clientInput ? { clientInput: true } : {}),
        caretUtf8: clampUtf8Offset(current.text, current.selectionEnd),
        anchorUtf8: clampUtf8Offset(current.text, current.selectionStart),
        fence: textFenceOf(current),
      };
    },
    observe(state): boolean {
      if (state === undefined) return false;
      if (state === null) {
        localFence += 1;
        needsResync = false;
        if (focus === null) return false;
        focus = null;
        return true;
      }
      if (focus !== null && sameState(focus, state)) {
        if (!needsResync) return false;
        needsResync = false;
        return true;
      }
      focus = state;
      needsResync = false;
      return true;
    },
    noteActivation(): void {
      localFence += 1;
      needsResync = true;
    },
    noteLocalSelection(start, end): void {
      if (focus === null) return;
      localFence += 1;
      needsResync = true;
      focus = {
        ...focus,
        selectionStart: clampUtf8Offset(focus.text, start),
        selectionEnd: clampUtf8Offset(focus.text, end),
      };
    },
    clear(): void {
      focus = null;
      localFence += 1;
      needsResync = false;
    },
  };
}

/** Mount the native editable buffer into a container beside the canvas.
 *
 * The buffer is visually hidden but focusable; it never takes focus
 * except through {@link TextBridgeHandle.focusFromGesture} on trusted
 * activation. Returns a handle; `dispose` cancels composition, blurs and
 * removes the element. The shared sink is never closed here: the canvas
 * relay owns sink revocation on detach.
 */
export function attachTextBridge(
  container: HTMLElement,
  sink: GuiInputSink,
  options: TextBridgeOptions = {},
): TextBridgeHandle {
  const {
    onError,
    getFocusToken,
    readCommitted,
    onLocalSelection,
    inputMode = "text",
  } = options;
  const report = (error: unknown): void => {
    onError?.(error instanceof Error ? error : new Error(String(error)));
  };
  const deliver = (command: BrowserGuiInputCommand): void => {
    try {
      sink.send(command);
    } catch (error) {
      report(error);
    }
  };
  // Every text edit names the committed state the buffer currently shows.
  const send = (command: BrowserGuiInputCommand): void => {
    deliver(command);
  };
  // Delayed completions stamp the state observed when they started.
  const sinkFencedAt = (fence: GuiTextFence | undefined): GuiInputSink => ({
    send: (command) => deliver(stampTextFence(command, fence)),
  });

  const wrapper = document.createElement("div");
  wrapper.style.position = "absolute";
  wrapper.style.left = "0px";
  wrapper.style.top = "0px";
  wrapper.style.width = "0px";
  wrapper.style.height = "0px";
  wrapper.style.overflow = "hidden";
  const area = document.createElement("textarea");
  area.rows = 1;
  area.dataset.ippNativeText = "true";
  area.autocomplete = "off";
  area.setAttribute("autocorrect", "off");
  area.setAttribute("autocapitalize", "off");
  area.spellcheck = false;
  area.setAttribute("aria-label", "Text input buffer");
  area.inputMode = inputMode;
  area.style.position = "absolute";
  area.style.left = "0px";
  area.style.top = "0px";
  area.style.width = "2px";
  area.style.opacity = "0";
  area.style.pointerEvents = "none";
  wrapper.append(area);
  container.append(wrapper);

  const ime: ImeBridge = createImeBridge(
    { send },
    {
      ...(onError === undefined ? {} : { onError }),
    },
  );
  // Suppress selection echoes of programmatic syncs; only user-driven
  // selection changes forward while the sync token still holds.
  let suppressSelection = false;
  let tokenAtSync: unknown = getFocusToken?.() ?? null;
  let disposed = false;

  const withSuppressedSelection = (apply: () => void): void => {
    suppressSelection = true;
    try {
      apply();
    } finally {
      suppressSelection = false;
    }
  };

  const onBeforeInput = (event: InputEvent): void => {
    if (disposed) return;
    if (shouldSkipBeforeInput(event.inputType)) return;
    event.preventDefault();
    // Clipboard events own paste/cut so their synchronous DataTransfer is
    // consumed exactly once. The paired beforeinput carries no extra edit.
    if (
      event.inputType === "insertFromPaste" ||
      event.inputType === "deleteByCut"
    ) {
      return;
    }
    if (
      event.inputType === "insertLineBreak" ||
      event.inputType === "insertParagraph"
    ) {
      send(
        readCommitted?.()?.multiline && !options.submitOnEnter
          ? { kind: "multilineKey", key: "enter" }
          : { kind: "key", key: "enter" },
      );
      return;
    }
    if (typeof event.data === "string" && event.data.length > 0) {
      send({ kind: "text", text: event.data });
      return;
    }
    if (event.inputType === "deleteContentBackward") {
      send({ kind: "key", key: "backspace" });
    } else if (event.inputType === "deleteContentForward") {
      send({ kind: "key", key: "delete" });
    }
  };

  const sendClientKey = (event: KeyboardEvent, pressed: boolean) => {
    send(
      stampTextFence(
        {
          kind: "clientInput",
          input: {
            kind: "key",
            key: event.key,
            code: event.code || event.key,
            modifiers:
              (event.shiftKey ? 1 : 0) |
              (event.ctrlKey ? 2 : 0) |
              (event.altKey ? 4 : 0) |
              (event.metaKey ? 8 : 0),
            repeat: event.repeat,
            pressed,
          },
        },
        readCommitted?.()?.fence,
      ),
    );
  };
  const onKeyUp = (event: KeyboardEvent): void => {
    if (
      !disposed &&
      readCommitted?.()?.clientInput &&
      !isComposingKeyEvent(event) &&
      !ime.isComposing()
    )
      sendClientKey(event, false);
  };
  const onKeyDown = (event: KeyboardEvent): void => {
    if (disposed) return;
    // Keys during composition belong to the IME: Enter confirming a
    // candidate must not submit, and arrows move within the candidate.
    if (isComposingKeyEvent(event) || ime.isComposing()) return;
    if (readCommitted?.()?.clientInput) {
      // Printable text and IME use beforeinput; command keys use Ghostty's encoder.
      if (
        !event.ctrlKey &&
        !event.altKey &&
        !event.metaKey &&
        [...event.key].length === 1
      )
        return;
      // Keep the platform paste gesture; the paste listener sends its fenced payload.
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "v")
        return;
      event.preventDefault();
      sendClientKey(event, true);
      return;
    }
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "a") {
      event.preventDefault();
      send({ kind: "key", key: "selectAll" });
      return;
    }
    if (readCommitted?.()?.multiline && !event.altKey) {
      if (event.key === "Enter") {
        event.preventDefault();
        send(
          event.ctrlKey ||
            event.metaKey ||
            (options.submitOnEnter && !event.shiftKey)
            ? { kind: "key", key: "enter" }
            : { kind: "multilineKey", key: "enter" },
        );
        return;
      }
      if (
        (event.key === "ArrowUp" || event.key === "ArrowDown") &&
        !event.ctrlKey &&
        !event.metaKey
      ) {
        event.preventDefault();
        send({
          kind: "multilineKey",
          key: event.key === "ArrowUp" ? "up" : "down",
          shift: event.shiftKey,
        });
        return;
      }
      const move = (
        {
          ArrowLeft: "left",
          ArrowRight: "right",
          Home: "home",
          End: "end",
        } as const
      )[event.key as "ArrowLeft" | "ArrowRight" | "Home" | "End"];
      if (move && !event.ctrlKey && !event.metaKey) {
        event.preventDefault();
        send({ kind: "navigate", direction: move, extend: event.shiftKey });
        return;
      }
    }
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    const key = keyboardKeyToGuiKey(event.key, event.shiftKey);
    if (key === null) return;
    // Space, backspace and delete ride through beforeinput on an editable
    // buffer; forwarding them here as well would apply every keystroke
    // twice. All other mapped keys have no beforeinput payload.
    if (key === "space" || key === "backspace" || key === "delete") return;
    event.preventDefault();
    send({ kind: "key", key, ...(event.shiftKey ? { shift: true } : {}) });
  };

  const onCompositionStart = (): void => {
    if (!disposed) ime.compositionStart();
  };
  const onCompositionUpdate = (event: Event): void => {
    if (!disposed) ime.compositionUpdate((event as CompositionEvent).data);
  };
  const onCompositionEnd = (event: Event): void => {
    if (!disposed) ime.compositionEnd((event as CompositionEvent).data);
  };

  // Last forwarded/applied selection in core UTF-8 bytes; identical echoes
  // of document selectionchange plus element select send once.
  let lastSentSelection: TextBridgeLocalSelection | null = null;

  const onSelect = (): void => {
    if (
      disposed ||
      suppressSelection ||
      ime.isComposing() ||
      readCommitted?.()?.clientInput
    )
      return;
    if (document.activeElement !== null && document.activeElement !== area) {
      return;
    }
    if (getFocusToken !== undefined && getFocusToken() !== tokenAtSync) return;
    const { selectionStart, selectionEnd, selectionDirection, value } = area;
    if (selectionStart === null || selectionEnd === null) return;
    // DOM offsets only address the committed text while the buffer shows it:
    // a buffer still holding platform composition or pre-sync text waits for
    // the runtime resync instead of selecting inside other characters.
    const committed = readCommitted?.();
    if (committed && (committed.composing || committed.text !== value)) return;
    const backward = selectionDirection === "backward";
    const start = utf16UnitsToUtf8Bytes(
      value,
      backward ? selectionEnd : selectionStart,
    );
    const end = utf16UnitsToUtf8Bytes(
      value,
      backward ? selectionStart : selectionEnd,
    );
    if (
      lastSentSelection !== null &&
      lastSentSelection.start === start &&
      lastSentSelection.end === end
    ) {
      return;
    }
    lastSentSelection = { start, end };
    onLocalSelection?.({ start, end });
    // An accepted local selection advances the model's clipboard/focus fence,
    // but the DOM still represents that same intent. Follow the new token so
    // another user selection can supersede it before the runtime echo arrives.
    tokenAtSync = getFocusToken?.() ?? tokenAtSync;
    send({ kind: "selection", start, end });
  };

  const onBlur = (event: FocusEvent): void => {
    if (
      disposed ||
      suppressSelection ||
      options.retainFocus?.(event.relatedTarget)
    )
      return;
    ime.blur();
    send({ kind: "blur" });
  };

  const onPaste = (event: ClipboardEvent): void => {
    if (disposed || readCommitted?.() === null) return;
    event.preventDefault();
    const transfer = event.clipboardData;
    if (transfer !== null) {
      const text = transfer.getData("text/plain");
      const committed = readCommitted?.();
      const structured = committed?.clientInput
        ? transfer.getData(TOKEN_DOCUMENT_CLIPBOARD_TYPE)
        : "";
      if (!text && !structured) return;
      if (
        utf8ByteLength(text) + utf8ByteLength(structured) >
        CLIPBOARD_TEXT_MAX_BYTES
      ) {
        report(new Error("Clipboard text exceeds the ingress bound"));
        return;
      }
      send(
        committed?.clientInput
          ? stampTextFence(
              {
                kind: "clientInput",
                input: {
                  kind: "text",
                  text,
                  paste: true,
                  ...(structured ? { structured } : {}),
                },
              },
              committed.fence,
            )
          : { kind: "text", text },
      );
      return;
    }
    const committed = readCommitted?.();
    const fence = committed?.fence;
    const pasteSink = sinkFencedAt(fence);
    void pasteClipboardToFocusedInput(
      committed?.clientInput
        ? {
            send(command) {
              pasteSink.send(
                command.kind === "text"
                  ? {
                      kind: "clientInput",
                      input: { kind: "text", text: command.text, paste: true },
                    }
                  : command,
              );
            },
          }
        : pasteSink,
      resolveClipboardReader(),
      {
        ...(getFocusToken === undefined ? {} : { getFocusToken }),
        ...(onError === undefined ? {} : { onError }),
      },
    );
  };

  const copyOrCut = (event: ClipboardEvent, cut: boolean): void => {
    if (disposed) return;
    const text = selectedCommittedText(readCommitted?.() ?? null);
    if (text === null) return;
    event.preventDefault();
    if (event.clipboardData !== null) {
      event.clipboardData.setData("text/plain", text);
      if (cut) send({ kind: "key", key: "delete" });
      return;
    }
    const token = getFocusToken?.();
    const fence = readCommitted?.()?.fence;
    void copyFocusedTextToClipboard(text, resolveClipboardWriter(), {
      ...(onError === undefined ? {} : { onError }),
    }).then((copied) => {
      if (!copied || !cut) return;
      if (getFocusToken !== undefined && getFocusToken() !== token) {
        report(
          new Error("Clipboard cut cancelled: focus changed while writing"),
        );
        return;
      }
      sinkFencedAt(fence).send({ kind: "key", key: "delete" });
    });
  };

  const onCopy = (event: ClipboardEvent): void => {
    copyOrCut(event, false);
  };

  const onCut = (event: ClipboardEvent): void => {
    copyOrCut(event, true);
  };

  area.addEventListener("beforeinput", onBeforeInput as EventListener);
  area.addEventListener("keydown", onKeyDown as EventListener);
  area.addEventListener("keyup", onKeyUp as EventListener);
  area.addEventListener("compositionstart", onCompositionStart);
  area.addEventListener("compositionupdate", onCompositionUpdate);
  area.addEventListener("compositionend", onCompositionEnd);
  area.addEventListener("select", onSelect);
  area.addEventListener("blur", onBlur);
  area.addEventListener("paste", onPaste);
  area.addEventListener("copy", onCopy);
  area.addEventListener("cut", onCut);
  // Caret moves that never change the value (arrow keys, pointer taps)
  // surface here rather than on the element alone.
  document.addEventListener("selectionchange", onSelect);

  const clearBuffer = () => {
    area.readOnly = false;
    area.autocomplete = "off";
    area.removeAttribute("form");
    area.removeAttribute("name");
    withSuppressedSelection(() => {
      if (document.activeElement === area) area.blur();
    });
    lastSentSelection = null;
    withSuppressedSelection(() => {
      area.value = "";
      area.style.removeProperty("-webkit-text-security");
    });
  };
  return {
    element: area,
    invalidate(): void {
      ime.reset();
    },
    placeAt(x: number, y: number): void {
      if (disposed) return;
      wrapper.style.transform = `translate(${x}px, ${y}px)`;
    },
    syncFromCore(): boolean {
      if (disposed || readCommitted === undefined) return false;
      const committed = readCommitted();
      tokenAtSync = getFocusToken?.() ?? null;
      if (committed === null) {
        clearBuffer();
        return true;
      }
      area.readOnly = committed.readOnly ?? false;
      area.autocomplete = committed.purpose ?? "off";
      if (committed.form) area.setAttribute("form", committed.form);
      else area.removeAttribute("form");
      if (committed.name) area.setAttribute("name", committed.name);
      else area.removeAttribute("name");
      const anchorBytes = committed.anchorUtf8 ?? committed.caretUtf8;
      lastSentSelection = {
        start: anchorBytes,
        end: committed.caretUtf8,
      };
      withSuppressedSelection(() => {
        area.style.setProperty(
          "-webkit-text-security",
          committed.masked ? "disc" : "none",
        );
        if (
          committed.composing &&
          ime.isComposing() &&
          area.value === committed.text
        ) {
          return;
        }
        if (area.value !== committed.text) area.value = committed.text;
        const caret = utf8BytesToUtf16Units(
          committed.text,
          committed.caretUtf8,
        );
        const anchor =
          committed.anchorUtf8 === null
            ? caret
            : utf8BytesToUtf16Units(committed.text, committed.anchorUtf8);
        area.setSelectionRange(
          Math.min(anchor, caret),
          Math.max(anchor, caret),
          anchor > caret ? "backward" : anchor < caret ? "forward" : "none",
        );
      });
      return true;
    },
    focusFromGesture(request: SoftKeyboardRequest): void {
      if (disposed || !shouldShowSoftKeyboard(request)) return;
      area.focus({ preventScroll: true });
      const keyboard = resolveVirtualKeyboard();
      if (keyboard === undefined) return;
      try {
        const shown = keyboard.show();
        if (shown instanceof Promise) {
          shown.catch(report);
        }
      } catch (error) {
        report(error);
      }
    },
    paste(reader: ClipboardTextReader | undefined): Promise<boolean> {
      if (disposed) return Promise.resolve(false);
      return pasteClipboardToFocusedInput(
        sinkFencedAt(readCommitted?.()?.fence),
        reader,
        {
          ...(getFocusToken === undefined ? {} : { getFocusToken }),
          ...(onError === undefined ? {} : { onError }),
        },
      );
    },
    dispose(): void {
      if (disposed) return;
      ime.blur();
      disposed = true;
      clearBuffer();
      area.removeEventListener("beforeinput", onBeforeInput as EventListener);
      area.removeEventListener("keydown", onKeyDown as EventListener);
      area.removeEventListener("keyup", onKeyUp as EventListener);
      area.removeEventListener("compositionstart", onCompositionStart);
      area.removeEventListener("compositionupdate", onCompositionUpdate);
      area.removeEventListener("compositionend", onCompositionEnd);
      area.removeEventListener("select", onSelect);
      area.removeEventListener("blur", onBlur);
      area.removeEventListener("paste", onPaste);
      area.removeEventListener("copy", onCopy);
      area.removeEventListener("cut", onCut);
      document.removeEventListener("selectionchange", onSelect);
      wrapper.remove();
    },
  };
}
