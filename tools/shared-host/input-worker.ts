/** Own the generated input connection, window poll and IME away from React.
 * Authoring stays on the main thread. Nothing here advances the Host clock. */
import { parentPort, workerData } from "node:worker_threads";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import type {
  GuiPhysicalContext,
  GuiPhysicalInput,
  GuiInputRoutingOutcome,
  HostClientBase,
  Client,
} from "@ipp/client";
import type {
  InputEndpoint,
  InputNotification,
  FromInput,
  InputRequest,
  ToInput,
} from "./input-messages.js";
import {
  NativeWindowChannel,
  WindowText,
  type WindowEvent,
  dispatchWindowInput,
} from "./window.js";
import { waitUntil } from "./input-time.js";

const port = parentPort!;
const endpoint = workerData as InputEndpoint;
const post = (message: FromInput) => port.postMessage(message);
function errorOf(reason: unknown) {
  return reason instanceof Error ? reason : new Error(String(reason));
}

let client: HostClientBase<Client> | undefined;
let channel: NativeWindowChannel | undefined;
let text: WindowText | undefined;
let current: GuiPhysicalContext | undefined;
let binding = 0;
let stopping = false;
let poll: Promise<void> | undefined;
let reading: Promise<WindowEvent[]> | undefined;
let pendingSize: WindowEvent | undefined;
let abort = new AbortController();
let sends = Promise.resolve();
let serial = 0;
const observations = new Map<number, () => void>();

// Never wait for React to service ordinary control feedback. Scene handoff
// and resize require the application's acknowledgement before proceeding.
function observe(event: InputNotification) {
  if (stopping) return Promise.resolve();
  if (observations.size >= 256) {
    fail(new Error("Native input observer capacity exceeded"));
    return Promise.resolve();
  }
  const id = ++serial;
  return new Promise<void>((resolve) => {
    observations.set(id, resolve);
    post({ kind: "event", id, binding, event });
  });
}

function fail(reason: unknown) {
  if (stopping) return;
  stopping = true;
  post({ kind: "lost", error: errorOf(reason) });
  abort.abort();
  channel?.close();
  void client?.close().catch(() => {});
}

async function release() {
  const prior = current;
  current = undefined;
  abort.abort();
  abort = new AbortController();
  sends = Promise.resolve();
  if (prior) {
    try {
      text?.update(prior, null, "notification");
    } finally {
      await prior.close();
    }
  }
}

async function route(input: GuiPhysicalContext, command: GuiPhysicalInput) {
  const outcome = await input.send(command);
  if (current !== input) return;
  const handled = observe({ kind: "input", input: command, outcome });
  if (outcome.disposition !== "routed" || command.kind === "blur")
    await handled;
}

async function pump(window: NativeWindowChannel, session: WindowText) {
  while (current && !stopping) {
    const input = current;
    let events: WindowEvent[];
    if (pendingSize) {
      events = [pendingSize];
      pendingSize = undefined;
    } else {
      reading = window.poll();
      try {
        events = await reading;
      } finally {
        reading = undefined;
      }
      if (current !== input) {
        pendingSize = events.findLast((event) => event.kind === 8);
        continue;
      }
    }
    for (const event of events) {
      if (current !== input || stopping) break;
      if (event.kind === 8) {
        // Changing the selection invalidates the rest of this batch.
        // Keep the latest size even during a live resize.
        const size = events.findLast((item) => item.kind === 8)!;
        await observe({
          kind: "resize",
          viewport: {
            width: size.x,
            height: size.y,
            devicePixelRatio: size.dx,
          },
        });
        break;
      }
      try {
        await dispatchWindowInput(event, input, session, (command) =>
          route(input, command),
        );
      } catch (error) {
        if (current === input && !stopping) throw error;
      }
    }
  }
}

function ensurePoll() {
  if (!channel || !text || poll || !current || stopping) return;
  poll = pump(channel, text)
    .catch(fail)
    .finally(() => {
      poll = undefined;
      ensurePoll();
    });
}

function requireInput() {
  if (!current || current.isClosed)
    throw new Error("Native input is not bound");
  return current;
}

// Dispatch in arrival order, without serializing pointer-up behind the
// pointer-down acknowledgement. Both deadlines may already have been armed.
function dispatch(request: Extract<InputRequest, { kind: "send" | "edit" }>) {
  const input = requireInput();
  const armedAt = performance.now();
  const signal = abort.signal;
  const send = sends.then(async () => {
    if (request.kind === "send" && request.scheduled !== undefined)
      await waitUntil(request.scheduled, signal);
    signal.throwIfAborted();
    const dispatchedAt = performance.now();
    const result: Promise<GuiInputRoutingOutcome> =
      request.kind === "send"
        ? input.send(request.input)
        : input.editText(request.fence, request.edit);
    return { dispatchedAt, result };
  });
  sends = send.then(
    () => {},
    () => {},
  );
  return send.then(async ({ dispatchedAt, result }) => {
    const outcome = await result;
    return request.kind === "edit"
      ? outcome
      : { outcome, armedAt, dispatchedAt, acknowledgedAt: performance.now() };
  });
}

async function request(id: number, command: InputRequest): Promise<unknown> {
  switch (command.kind) {
    case "ready": {
      if (endpoint.clock !== performance.timeOrigin)
        throw new Error("Input worker clock mismatch");
      const contract = await import(
        pathToFileURL(join(endpoint.client, "generated.js")).href
      );
      client = await contract.IppHostClient.connectWebSocket(endpoint.url);
      if (endpoint.windowUrl) {
        channel = await NativeWindowChannel.open(endpoint.windowUrl);
        text = new WindowText(channel);
      }
      return;
    }
    case "bind": {
      if (current || !client) throw new Error("Invalid native input binding");
      if (channel) {
        // A release can overlap a poll on the old view. Drain it and any
        // unbound events before taking ownership. Only window size survives.
        await reading;
        const queued = await channel.poll();
        pendingSize =
          queued.findLast((event) => event.kind === 8) ?? pendingSize;
      }
      binding = id;
      const input = await client.input.open(command.view, command.options);
      current = input;
      input.onClose((reason) => {
        if (current !== input) return;
        // A presentation clear can race its owner's close request. The Host
        // has already released this context. Keep servicing the close handshake.
        current = undefined;
        abort.abort();
        post({ kind: "revoked", error: reason });
      });
      input.onText((state, origin) => {
        if (current !== input) return;
        text?.update(input, state, origin);
        void observe({ kind: "text", state, origin });
      });
      input.onCancel((event) => {
        if (current === input) void observe({ kind: "cancel", event });
      });
      return;
    }
    case "release":
      return release();
    case "close":
      stopping = true;
      for (const finish of observations.values()) finish();
      observations.clear();
      try {
        await release();
      } finally {
        channel?.close();
        await client?.close();
      }
      return;
    case "edit":
    case "send":
      return dispatch(command);
    case "test":
      if (!channel) throw new Error("No native window");
      return channel.testEvent(command.event, command.x, command.y);
    case "nativeHtml":
      if (!channel) throw new Error("No native window");
      return channel.nativeHtml(
        command.operation,
        command.source,
        Buffer.from(command.payload),
      );
  }
}

port.on("message", (message: ToInput) => {
  const { id } = message;
  if (message.kind === "observed") {
    observations.get(id)?.();
    observations.delete(id);
    return;
  }
  void request(id, message.request).then(
    (value) => {
      post({ kind: "result", id, value });
      // A resize observer may release the view immediately, so acknowledge
      // the binding before delivering even the initial window metrics.
      if (message.request.kind === "bind") ensurePoll();
    },
    (error) => post({ kind: "error", id, error: errorOf(error) }),
  );
});
