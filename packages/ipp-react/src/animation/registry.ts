import type {
  AnimationControllerDescription,
  AnimationPlaybackControl,
  EntityRef,
} from "@ipp/client";
import type { PlannedCommand } from "../reconciler/acknowledgement.js";
import type { ReactEntityReference } from "../reconciler/entity-references.js";
import type { ReactWorldClient } from "../reconciler/world-client.js";
import type { ReactAssetRegistry } from "../assets/registry.js";
import type { AnimationDescription } from "./declarations.js";
import { isAssetReference } from "../assets/declarations.js";
import { animationMutation, animationSignature } from "./description.js";

type Entry = {
  declaration: AnimationDescription;
  id?: bigint;
  acknowledged?: AnimationControllerDescription;
  signature?: string;
  driverSignature?: string;
  transitionSignature?: string;
  playing?: boolean | undefined;
  pending: AnimationPlaybackControl[];
};

function controllerDescription<E>(
  declaration: AnimationDescription,
  assets: ReactAssetRegistry,
  resolve: (ref: ReactEntityReference) => E | undefined,
  previous?: AnimationControllerDescription,
): AnimationControllerDescription<E> | undefined {
  const drivers: AnimationControllerDescription<E>["drivers"][number][] = [];
  for (const binding of declaration.bindings) {
    const resource = isAssetReference(binding.source)
      ? assets.get(binding.source.assetId)
      : undefined;
    const target = resolve(binding.target);
    if (target === undefined) return;
    const { entityBindings, ...fields } = binding;
    const bindings: E[] = [];
    for (const ref of entityBindings ?? []) {
      const entity = resolve(ref);
      if (entity === undefined) return;
      bindings.push(entity);
    }
    const references = {
      target,
      ...(entityBindings === undefined ? {} : { entityBindings: bindings }),
    };
    if (
      typeof binding.source !== "string" &&
      (resource?.status !== "loaded" || !resource.current)
    ) {
      // A replacement clip may still be loading while its old entity retires.
      // Move the acknowledged track unchanged, never mixing in new clip hints.
      const prior = previous?.drivers[drivers.length];
      if (!prior || (prior.entityBindings?.length ?? 0) !== bindings.length)
        return;
      const { entityBindings: _, ...old } = prior;
      drivers.push({ ...old, ...references });
    } else {
      drivers.push({
        ...fields,
        source:
          typeof binding.source === "string"
            ? binding.source
            : resource!.current!.source,
        variant: resource?.current?.variant ?? binding.variant ?? 0,
        ...references,
      });
    }
  }
  return { drivers, speed: declaration.speed, looping: declaration.looping };
}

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

  async removeExcept(
    identities: ReadonlySet<number>,
    plan?: PlannedCommand[],
  ): Promise<void> {
    const removed = [...this.entries].filter(
      ([identity]) => !identities.has(identity),
    );
    const deletions: PlannedCommand[] = [];
    await together(
      removed.map(async ([identity, entry]) => {
        entry.declaration.mailbox.dispatch = () =>
          Promise.reject(new Error("Animation is unmounted"));
        entry.declaration.mailbox.pending = [];
        if (entry.id !== undefined && this.client.session === this.session) {
          if (plan?.length) {
            deletions.push({
              command: { kind: "deleteAnimationController", id: entry.id },
              applied: () => this.entries.delete(identity),
            });
            return;
          }
          await this.client.deleteAnimationController!(entry.id);
        }
        this.entries.delete(identity);
      }),
    );
    // Withdraw contributions before authored edits, without a draw in between.
    if (deletions.length) plan?.unshift(...deletions);
  }

  /** Index acknowledged handles, including structural slots that are not driver targets. */
  dependencies() {
    const byEntity = new Map<
      bigint,
      { identity: number; component: number | undefined }[]
    >();
    const add = (handle: bigint, identity: number, component?: number) => {
      const uses = byEntity.get(handle) ?? [];
      uses.push({ identity, component });
      byEntity.set(handle, uses);
    };
    for (const [identity, entry] of this.entries) {
      for (const driver of entry.acknowledged?.drivers ?? []) {
        const { target, property, entityBindings } = driver;
        add(
          target,
          identity,
          property.joints
            ? this.client.components.Skeleton?.id
            : property.component,
        );
        for (const binding of entityBindings ?? []) add(binding, identity);
      }
    }
    const affected = new Set<number>();
    return {
      affected,
      retiring(handle: bigint, component?: number) {
        let used = false;
        for (const use of byEntity.get(handle) ?? []) {
          if (component !== undefined && component !== use.component) continue;
          affected.add(use.identity);
          used = true;
        }
        return used;
      },
    };
  }

  /** Move live bindings after insertions and placements, before their old lifetimes end. */
  planRetargets(
    plan: PlannedCommand[],
    declarations: readonly AnimationDescription[],
    assets: ReactAssetRegistry,
    entityRef: (identity: number) => EntityRef,
    affected: ReadonlySet<number>,
  ) {
    if (!affected.size && !plan.length) return;
    const created = (ref: ReactEntityReference) =>
      typeof ref !== "bigint" && entityRef(ref.entity).kind === "alias";
    for (const declaration of declarations) {
      const entry = this.entries.get(declaration.identity);
      if (entry?.id === undefined || !entry.acknowledged) continue;
      const retiring = affected.has(declaration.identity);
      // A fresh destination should receive its contribution on the first frame
      // even when the previous target survives. Live transitions still blend.
      if (
        !retiring &&
        (declaration.transition ||
          !declaration.bindings.some(
            (binding) =>
              created(binding.target) || binding.entityBindings?.some(created),
          ))
      )
        continue;
      const description = controllerDescription<EntityRef>(
        declaration,
        assets,
        (ref) =>
          typeof ref === "bigint"
            ? { kind: "handle", id: ref }
            : entityRef(ref.entity),
        retiring ? entry.acknowledged : undefined,
      );
      if (!description && !retiring) continue;
      if (!description)
        throw new Error(
          "Cannot retarget an animation before its replacement clip is ready",
        );
      plan.push({
        command: {
          kind: "updateAnimationController",
          id: entry.id,
          description,
        },
        applied: (batch) => {
          const resolve = (ref: EntityRef): bigint => {
            if (ref.kind === "handle") return ref.id;
            if (ref.kind === "alias") return batch.entity(ref.alias);
            const id = batch.symbols.get(ref.symbol);
            if (id === undefined)
              throw new Error("Missing animation target symbol");
            return id;
          };
          const drivers = description.drivers.map(
            ({ entityBindings, ...driver }) => ({
              ...driver,
              target: resolve(driver.target),
              ...(entityBindings === undefined
                ? {}
                : { entityBindings: entityBindings.map(resolve) }),
            }),
          );
          entry.acknowledged = { ...description, drivers };
          entry.signature = animationSignature(entry.acknowledged);
          entry.driverSignature = animationSignature(drivers);
          // A retiring target cannot supply a live crossfade.
          entry.transitionSignature = animationSignature(
            declaration.transition,
          );
        },
      });
    }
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
    const description = controllerDescription<bigint>(
      declaration,
      assets,
      (ref) => (typeof ref === "bigint" ? ref : target(ref.entity)),
    );
    if (!description) return;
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
    entry.acknowledged = description;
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
