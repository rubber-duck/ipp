/** A physical owner on a separate event loop and generated Host connection. */
import { Worker } from "node:worker_threads";
import { resolve } from "node:path";
import type {
  GuiPhysicalContext,
  GuiPhysicalContextOptions,
  GuiNativeTextState,
  GuiPhysicalInput,
  GuiNativeEdit,
  GuiTextFence,
  GuiInputRoutingOutcome,
  PresentationView,
  PresentationViewport,
} from "@ipp/client";
import type {
  DispatchedInput,
  FromInput,
  InputEndpoint,
  InputRequest,
  ToInput,
} from "./input-messages.js";

export interface WindowObservers {
  resize(viewport: PresentationViewport): Promise<void>;
  input(
    input: GuiPhysicalInput,
    outcome: GuiInputRoutingOutcome,
  ): Promise<void>;
}

export interface NativeInput
  extends Pick<
    GuiPhysicalContext,
    | "view"
    | "isClosed"
    | "nativeText"
    | "onClose"
    | "onText"
    | "onCancel"
    | "send"
    | "editText"
    | "close"
  > {
  /** Optional absolute Node performance.now() deadline for an independent scripted source. */
  dispatch(
    input: GuiPhysicalInput,
    scheduled?: number,
  ): Promise<DispatchedInput>;
}

type Listener<K extends "onText" | "onCancel" | "onClose"> = Parameters<
  GuiPhysicalContext[K]
>[0];

function listen<T>(set: Set<T>, listener: T) {
  set.add(listener);
  return () => {
    set.delete(listener);
  };
}

function emit<A extends unknown[]>(set: Set<(...args: A) => void>, ...args: A) {
  for (const listener of [...set]) {
    try {
      listener(...args);
    } catch (error) {
      queueMicrotask(() => {
        throw error;
      });
    }
  }
}

export class NativeWindowInput implements NativeInput {
  private serial = 0;
  private binding = 0;
  private transitioning = false;
  private selected: PresentationView | undefined;
  private stopped: Error | undefined;
  private closing: Promise<void> | undefined;
  private readonly pending = new Map<
    number,
    {
      resolve(value: unknown): void;
      reject(error: Error): void;
      timer: NodeJS.Timeout;
    }
  >();
  private text: GuiNativeTextState | null = null;
  private readonly textListeners = new Set<Listener<"onText">>();
  private readonly closeListeners = new Set<Listener<"onClose">>();
  private readonly cancelListeners = new Set<Listener<"onCancel">>();

  private constructor(
    private readonly worker: Worker,
    private readonly observers?: WindowObservers,
  ) {
    worker.on("message", (message: FromInput) => this.receive(message));
    worker.on("error", (error) => this.fail(error));
    worker.on("exit", (code) =>
      this.fail(new Error("Native input worker exited (" + code + ")")),
    );
    worker.on("messageerror", (error: Error) => this.fail(error));
  }

  static async connect(
    workspace: string,
    endpoint: InputEndpoint,
    observers?: WindowObservers,
  ) {
    const worker = new Worker(
      resolve(workspace, "target/shared-host/input-worker.mjs"),
      { workerData: endpoint },
    );
    const owner = new NativeWindowInput(worker, observers);
    try {
      await owner.request({ kind: "ready" });
      return owner;
    } catch (error) {
      await owner.close().catch(() => {});
      throw error;
    }
  }

  get view() {
    if (!this.selected) throw new Error("No bound native input view");
    return this.selected;
  }

  get nativeText() {
    return this.text;
  }
  get isClosed() {
    return !!this.stopped;
  }

  onClose(listener: Listener<"onClose">) {
    if (this.stopped) {
      listener(this.stopped);
      return () => {};
    }
    return listen(this.closeListeners, listener);
  }

  onText(listener: Listener<"onText">) {
    listener(this.text, "notification");
    return this.stopped ? () => {} : listen(this.textListeners, listener);
  }

  onCancel(listener: Listener<"onCancel">) {
    return this.stopped ? () => {} : listen(this.cancelListeners, listener);
  }

  async bind(view: PresentationView, options: GuiPhysicalContextOptions = {}) {
    if (this.selected || this.transitioning)
      throw new Error("Release the previous native view before binding");
    this.transitioning = true;
    this.selected = view;
    this.binding = this.serial + 1;
    try {
      await this.request({ kind: "bind", view, options });
    } catch (error) {
      this.selected = undefined;
      throw error;
    } finally {
      this.transitioning = false;
    }
  }

  /** Fence the old selection before the authoring connection changes its root. */
  async release() {
    if (this.transitioning) throw new Error("Native view change in progress");
    this.transitioning = true;
    this.selected = undefined;
    this.binding = 0;
    this.clearText();
    try {
      await this.request({ kind: "release" });
    } finally {
      this.transitioning = false;
    }
  }

  dispatch(input: GuiPhysicalInput, scheduled?: number) {
    if (
      scheduled !== undefined &&
      (!Number.isFinite(scheduled) || scheduled > performance.now() + 5000)
    )
      return Promise.reject<DispatchedInput>(
        new RangeError("Invalid input deadline"),
      );
    return this.request<DispatchedInput>({
      kind: "send",
      input,
      ...(scheduled !== undefined && { scheduled }),
    });
  }

  async send(input: GuiPhysicalInput) {
    return (await this.dispatch(input)).outcome;
  }

  editText(fence: GuiTextFence, edit: GuiNativeEdit) {
    return this.request<GuiInputRoutingOutcome>({ kind: "edit", fence, edit });
  }

  testEvent(event: number, x = 0, y = 0) {
    return this.request({ kind: "test", event, x, y });
  }

  async nativeHtml(operation: number, source = 0, payload = Buffer.alloc(0)) {
    return Buffer.from(
      await this.request<Uint8Array>({
        kind: "nativeHtml",
        operation,
        source,
        payload,
      }),
    );
  }

  private clearText() {
    if (!this.text) return;
    this.text = null;
    emit(this.textListeners, null, "notification");
  }

  private post(message: ToInput) {
    this.worker.postMessage(message);
  }

  private request<T = void>(request: InputRequest): Promise<T> {
    if (this.stopped && request.kind !== "close")
      return Promise.reject(this.stopped);
    if (this.pending.size >= 256)
      return Promise.reject(new Error("Native input queue full"));
    const id = ++this.serial;
    return new Promise<T>((resolve, reject) => {
      const timer = setTimeout(
        () => this.fail(new Error("Native input worker timed out")),
        request.kind === "close" ? 3000 : 15000,
      );
      this.pending.set(id, {
        resolve: (value) => resolve(value as T),
        reject,
        timer,
      });
      try {
        this.post({ kind: "request", id, request });
      } catch (error) {
        this.pending.delete(id);
        clearTimeout(timer);
        reject(error);
      }
    });
  }

  private receive(message: FromInput) {
    if (message.kind === "lost") return this.fail(message.error);
    if (message.kind === "revoked") {
      void this.shutdown(message.error).catch(() => {});
      return;
    }
    if (message.kind === "event") {
      const { id, binding, event } = message;
      let observed: Promise<void> | undefined;
      if (!this.stopped && binding === this.binding) {
        try {
          switch (event.kind) {
            case "text":
              this.text = event.state;
              emit(this.textListeners, event.state, event.origin);
              break;
            case "cancel":
              emit(this.cancelListeners, event.event);
              break;
            case "resize":
              observed = this.observers?.resize(event.viewport);
              break;
            case "input":
              observed = this.observers?.input(event.input, event.outcome);
              break;
          }
        } catch (error) {
          return this.fail(
            error instanceof Error ? error : new Error(String(error)),
          );
        }
      }
      void Promise.resolve(observed)
        .then(() => this.post({ kind: "observed", id }))
        .catch((error: Error) => this.fail(error));
      return;
    }
    const pending = this.pending.get(message.id);
    if (!pending) return;
    this.pending.delete(message.id);
    clearTimeout(pending.timer);
    if (message.kind === "error") pending.reject(message.error);
    else pending.resolve(message.value);
  }

  private stop(reason: Error) {
    for (const entry of this.pending.values()) {
      clearTimeout(entry.timer);
      entry.reject(reason);
    }
    this.pending.clear();
    if (this.stopped) return;
    this.stopped = reason;
    this.selected = undefined;
    this.clearText();
    emit(this.closeListeners, reason);
    this.closeListeners.clear();
    this.cancelListeners.clear();
    this.textListeners.clear();
  }

  private fail(error: Error) {
    this.closing ??= this.worker.terminate().then(() => {});
    this.stop(error);
  }

  close(): Promise<void> {
    return this.shutdown(new Error("Native input closed"));
  }

  private shutdown(reason: Error): Promise<void> {
    if (!this.closing) {
      this.closing = Promise.resolve().then(async () => {
        try {
          await this.request({ kind: "close" });
        } finally {
          await this.worker.terminate();
        }
      });
      this.stop(reason);
    }
    return this.closing;
  }
}
