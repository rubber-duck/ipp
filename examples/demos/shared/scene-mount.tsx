import type { ReactNode } from "react";
import type { AssetWorldClient, OutputReference } from "@ipp/client";
import {
  GallerySceneProvider,
  type GalleryOptions,
  type GallerySceneContext,
  type GallerySceneMount,
} from "./scene.js";

/** Wait for demanded resources; animation is allowed to keep producing frames. */
export async function waitForGalleryResources(
  context: GallerySceneContext,
  timeoutMs = 30_000,
): Promise<void> {
  const client = context.canvas.client as AssetWorldClient;
  const deadline = performance.now() + timeoutMs;
  for (;;) {
    context.signal.throwIfAborted();
    // Each inspection page waits for a Host frame. Only resource pages
    // determine readiness, including failures after an earlier pending page.
    let ready = true;
    let after = 0n;
    do {
      const page = await client.inspectPage({ collection: "resources", after });
      context.signal.throwIfAborted();
      for (const resource of page.resources) {
        if (resource.status === "failed")
          throw new Error(
            `Gallery resource failed: ${resource.source}: ${resource.error ?? "unknown resource error"}`,
          );
        if (resource.status !== "loaded") ready = false;
      }
      if (performance.now() >= deadline)
        throw new Error(
          `Gallery resources did not become ready within ${timeoutMs / 1000} seconds`,
        );
      after = page.next;
    } while (after !== 0n);
    if (ready) return;
    await new Promise<void>((resolve, reject) => {
      const finish = () => {
        clearTimeout(timer);
        unsubscribe();
        context.signal.removeEventListener("abort", abort);
        resolve();
      };
      const abort = () => {
        clearTimeout(timer);
        unsubscribe();
        reject(context.signal.reason);
      };
      const unsubscribe = client.onResourceChange(finish);
      const timer = setTimeout(finish, 25);
      context.signal.addEventListener("abort", abort, { once: true });
    });
    await context.canvas.flush();
  }
}

/** One shared fixed-World root for simple scenes; complex scenes may own more. */
export async function mountGalleryScene(
  context: GallerySceneContext,
  config: {
    readonly options: GalleryOptions;
    readonly output: OutputReference;
    readonly render: (options: GalleryOptions) => ReactNode;
    readonly resourceTimeoutMs?: number;
    /** Skin and font affect only the application's controls, never this World. */
    readonly shellOnlyAppearance?: boolean;
    /** Specialized scenes may prepare replacements while retaining usable output. */
    readonly awaitResourcesOnUpdate?: boolean;
    readonly actions?: Readonly<
      Record<string, (args?: unknown) => Promise<unknown>>
    >;
  },
): Promise<GallerySceneMount> {
  const root = context.canvas.createRoot();
  let options = config.options;
  let disposed = false;
  let closing: Promise<void> | undefined;
  let tail = Promise.resolve();
  let pendingUpdate: Promise<void> | undefined;
  const listeners = new Set<(renderShell?: boolean) => void>();
  const render = () =>
    root.render(
      <GallerySceneProvider context={context}>
        {config.render(options)}
      </GallerySceneProvider>,
    );
  const enqueue = <T,>(operation: () => Promise<T>): Promise<T> => {
    const pending = tail.then(operation);
    tail = pending.then(
      () => {},
      () => {},
    );
    return pending;
  };
  try {
    await render();
  } catch (error) {
    await root.render(null).catch(() => {});
    await root.unmount();
    throw error;
  }
  const ready = waitForGalleryResources(context, config.resourceTimeoutMs);
  void ready.catch(() => {});
  return {
    output: config.output,
    ready,
    get options() {
      return options;
    },
    subscribe(listener) {
      if (disposed) return () => {};
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    update(patch) {
      if (disposed)
        return Promise.reject(new Error("The gallery scene is disposed"));
      // Intent is accepted at admission, independently of transport/resource
      // readiness. Merge bursts before the next render instead of replaying
      // stale snapshots through controlled forms.
      options = { ...options, ...patch };
      if (
        config.shellOnlyAppearance &&
        ("skin" in patch || "font" in patch) &&
        Object.keys(patch).every((key) => key === "skin" || key === "font")
      ) {
        // The application awaits its own render for these settings. Keep the
        // option notification and ordering without reauthoring an unchanged World.
        for (const listener of listeners) listener(false);
        return pendingUpdate ?? tail;
      }
      for (const listener of listeners) listener();
      if (pendingUpdate) return pendingUpdate;
      pendingUpdate = enqueue(async () => {
        pendingUpdate = undefined;
        if (disposed) throw new Error("The gallery scene is disposed");
        await render();
        await context.canvas.flush();
        if (config.awaitResourcesOnUpdate !== false)
          await waitForGalleryResources(context, config.resourceTimeoutMs);
      });
      return pendingUpdate;
    },
    async action(name, args) {
      if (disposed) throw new Error("The gallery scene is disposed");
      // Actions may call update, whose declaration writes are serialized above.
      // Scenes own pending operations and cancellation; do not enqueue a callback
      // that awaits a later position of this same update queue.
      const action = config.actions?.[name];
      if (!action) throw new Error(`Unknown gallery action: ${name}`);
      return action(args);
    },
    inspect: () => enqueue(() => context.canvas.client.inspect()),
    dispose() {
      if (closing) return closing;
      disposed = true;
      listeners.clear();
      closing = enqueue(async () => {
        const failures: unknown[] = [];
        try {
          await root.render(null);
          await root.flush();
        } catch (error) {
          failures.push(error);
        }
        try {
          await root.unmount();
        } catch (error) {
          failures.push(error);
        }
        if (failures.length)
          throw new AggregateError(
            failures,
            "Gallery scene cleanup is incomplete",
          );
      });
      return closing;
    },
  };
}
