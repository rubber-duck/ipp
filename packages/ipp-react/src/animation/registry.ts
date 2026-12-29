import type {
  AnimationControllerDescription,
  AnimationPlaybackControl,
} from "@ipp/client";
import type { ReactWorldClient } from "../reconciler/world-client.js";
import type { ReactAssetRegistry } from "../assets/registry.js";
import type { AnimationDescription } from "./declarations.js";
import { isAssetReference } from "../assets/declarations.js";
import { animationMutation, animationSignature } from "./description.js";

type Entry = {
  declaration: AnimationDescription;
  id?: bigint;
  signature?: string;
  driverSignature?: string;
  transitionSignature?: string;
  playing?: boolean | undefined;
  pending: AnimationPlaybackControl[];
};

/**
 * Carry out all `work`, and only then throw what failed first. The World takes
 * calls in the order they are sent, and each answer takes a frame, so calls
 * that need no answer of another one are sent together.
 */
export async function together(work: Iterable<Promise<void>>): Promise<void> {
  for (const result of await Promise.allSettled(work))
    if (result.status === "rejected") throw result.reason;
}

/** All mutations share the root's acknowledgement queue. */
export class ReactAnimationRegistry {
  private readonly session: bigint;
  private readonly entries = new Map<number, Entry>();
  private desired = new Map<number, AnimationDescription>();
  private readonly unsubscribe?: (() => void) | undefined;
  private closed = false;

  constructor(
    private readonly client: ReactWorldClient,
    private readonly enqueueControl: (
      control: () => Promise<void>,
    ) => Promise<void>,
    private readonly report: (error: unknown) => unknown,
  ) {
    this.session = client.session;
    this.unsubscribe = client.onPlaybackEvent?.((event) => {
      if (this.closed || client.session !== this.session) return;
      for (const [identity, entry] of this.entries) {
        if (entry.id !== event.controller.id) continue;
        const declaration = this.desired.get(identity);
        if (!declaration?.mailbox.mounted) return;
        try {
          declaration.onPlaybackEvent?.(event);
        } catch (error) {
          this.report(error);
        }
      }
    });
  }

  setDesired(descriptions: readonly AnimationDescription[]) {
    this.desired = new Map(
      descriptions.map((description) => [description.identity, description]),
    );
  }

  private live(): boolean {
    return !this.closed && this.client.session === this.session;
  }

  async removeExcept(identities: ReadonlySet<number>): Promise<void> {
    const removed = [...this.entries].filter(
      ([identity]) => !identities.has(identity),
    );
    await together(
      removed.map(async ([identity, entry]) => {
        entry.declaration.mailbox.dispatch = () =>
          Promise.reject(new Error("Animation is unmounted"));
        entry.declaration.mailbox.pending = [];
        if (entry.id !== undefined && this.client.session === this.session)
          await this.client.deleteAnimationController!(entry.id);
        this.entries.delete(identity);
      }),
    );
  }

  async apply(
    descriptions: readonly AnimationDescription[],
    assets: ReactAssetRegistry,
    target: (identity: number) => bigint | undefined,
  ): Promise<void> {
    if (!this.live()) return;
    if (
      descriptions.length &&
      (!this.client.createAnimationController ||
        !this.client.updateAnimationController ||
        !this.client.deleteAnimationController ||
        !this.client.controlAnimationController ||
        !this.client.onPlaybackEvent)
    )
      throw new Error("Animation requires an animation-capable client");
    await together(
      descriptions.map((declaration) =>
        this.applyOne(declaration, assets, target),
      ),
    );
  }

  private async applyOne(
    declaration: AnimationDescription,
    assets: ReactAssetRegistry,
    target: (identity: number) => bigint | undefined,
  ): Promise<void> {
    if (!this.live()) return;
    if (!this.desired.has(declaration.identity)) return;
    let entry = this.entries.get(declaration.identity);
    if (!entry) {
      entry = {
        declaration,
        pending:
          declaration.playing === undefined && declaration.autoPlay
            ? [{ action: "play" }]
            : [],
      };
      this.entries.set(declaration.identity, entry);
      const owned = entry;
      declaration.mailbox.dispatch = (control) => {
        if (!this.live() || !this.desired.has(declaration.identity))
          return Promise.reject(new Error("Animation is unmounted"));
        return this.enqueueControl(async () => {
          if (!this.live() || !this.desired.has(declaration.identity)) return;
          if (owned.id === undefined) owned.pending.push(control);
          else await this.client.controlAnimationController!(owned.id, control);
        });
      };
      entry.pending.push(...declaration.mailbox.pending.splice(0));
    }
    entry.declaration = declaration;
    const drivers: AnimationControllerDescription["drivers"][number][] = [];
    for (const binding of declaration.bindings) {
      const resource = isAssetReference(binding.source)
        ? assets.get(binding.source.assetId)
        : undefined;
      // Do not combine a new clip's track hints with its previous source.
      if (
        isAssetReference(binding.source) &&
        (resource?.status !== "loaded" || !resource.current)
      )
        break;
      const entity =
        typeof binding.target === "bigint"
          ? binding.target
          : target(binding.target.entity);
      if (entity === undefined) break;
      const { entityBindings, ...fields } = binding;
      const resolvedBindings = entityBindings?.map((reference) =>
        typeof reference === "bigint" ? reference : target(reference.entity),
      );
      if (resolvedBindings?.some((reference) => reference === undefined)) break;
      drivers.push({
        ...fields,
        source:
          typeof binding.source === "string"
            ? binding.source
            : resource!.current!.source,
        variant: resource?.current?.variant ?? binding.variant ?? 0,
        target: entity,
        ...(resolvedBindings === undefined
          ? {}
          : { entityBindings: resolvedBindings as bigint[] }),
      });
    }
    if (drivers.length !== declaration.bindings.length) return;
    const description = {
      drivers,
      speed: declaration.speed,
      looping: declaration.looping,
    };
    const signature = animationSignature(description);
    const driverSignature = animationSignature(description.drivers);
    const transitionSignature = animationSignature(declaration.transition);
    if (entry.id === undefined) {
      entry.id = await this.client.createAnimationController!(description);
    } else {
      const transition = declaration.transition;
      // A changed policy is an explicit retarget, even when its destination
      // is unchanged: reduced motion can finish an in-flight transition.
      const policyChanged =
        transition !== undefined &&
        entry.transitionSignature !== transitionSignature;
      const mutation = policyChanged
        ? "transition"
        : animationMutation(
            entry.signature,
            entry.driverSignature,
            signature,
            driverSignature,
            transition !== undefined,
          );
      if (mutation === "transition") {
        if (!transition) throw new Error("Missing Animation transition");
        if (!this.client.transitionAnimationController)
          throw new Error(
            "Animation transitions require a transition-capable client",
          );
        await this.client.transitionAnimationController(entry.id, {
          description,
          ...transition,
        });
      } else if (mutation === "update") {
        await this.client.updateAnimationController!(entry.id, description);
      }
    }
    entry.signature = signature;
    entry.driverSignature = driverSignature;
    entry.transitionSignature = transitionSignature;
    // Creation acknowledgement may arrive after local unmount. Retain the ID
    // for queued cleanup, but never start obsolete playback.
    if (!this.live() || !this.desired.has(declaration.identity)) return;
    if (
      declaration.playing !== undefined &&
      declaration.playing !== entry.playing
    ) {
      entry.pending.push({ action: declaration.playing ? "play" : "pause" });
    }
    entry.playing = declaration.playing;
    while (
      entry.pending.length &&
      this.live() &&
      this.desired.has(declaration.identity)
    ) {
      await this.client.controlAnimationController!(
        entry.id,
        entry.pending[0]!,
      );
      entry.pending.shift();
    }
  }

  close() {
    this.closed = true;
    this.unsubscribe?.();
  }

  /**
   * Fence every declaration's playback mailbox. Unmount leaves controllers
   * in the World; `remove` deletes them, as removing their declarations
   * does.
   */
  async dispose(remove = false) {
    this.close();
    if (remove) {
      await this.removeExcept(new Set());
      return;
    }
    for (const entry of this.entries.values()) {
      entry.declaration.mailbox.dispatch = () =>
        Promise.reject(new Error("Animation is unmounted"));
      entry.declaration.mailbox.pending = [];
    }
    this.entries.clear();
  }
}
