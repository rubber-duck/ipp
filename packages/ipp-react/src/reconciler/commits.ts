import { ReactFieldWatches } from "../scope/field-watches.js";
import type { ReactWorldServiceOptions } from "../scope/world.js";
import { ReactDataSourceRegistry } from "../data/registry.js";
import { ReactControlRefs } from "../gui/control-ref-registry.js";
import { ReactGuiCallbacks } from "../gui/callback-registry.js";
import { ReactAnimationRegistry, together } from "../animation/registry.js";
import { ReactAssetRegistry } from "../assets/registry.js";
import type { ReactCompositionHost } from "../composition/attached-world.js";
import type { BatchOutcome, Command, SystemCommand } from "@ipp/client";
import type { ReactWorldClient } from "./world-client.js";
import type { ReactEntityDescription, ReactWorldDescription } from "./tree.js";
import { DeclarationRecords, type EntityRecord } from "./records.js";
import {
  ReactWorldBatchRejectedError,
  acknowledgeBatch,
  appliedCommands,
  removedAlready,
  type AppliedBatch,
  type PlannedCommand,
} from "./acknowledgement.js";
import { ComponentWrites } from "./component-writes.js";
import {
  planBatch,
  planChanges,
  planCleanup,
  planEntities,
  type UnappliedChanges,
} from "./batch-plan.js";

export interface ReactWorldRootOptions extends ReactWorldServiceOptions {
  host?: ReactCompositionHost;
  onError?: (error: Error) => void;
}

export interface ReactCommitStatus {
  readonly status: "idle" | "pending" | "ready" | "failed" | "closed";
  readonly error?: Error;
}

export class ReactWorldCommits {
  fenceBindings: (() => void) | undefined;
  readonly fieldWatches: ReactFieldWatches;
  private statusSnapshot: ReactCommitStatus = { status: "idle" };
  private readonly statusListeners = new Set<() => void>();
  private pendingWork = 0;
  private declarationFailure: Error | undefined;

  getStatus(): ReactCommitStatus {
    return this.statusSnapshot;
  }

  subscribeStatus(listener: () => void): () => void {
    this.statusListeners.add(listener);
    return () => {
      this.statusListeners.delete(listener);
    };
  }

  private publishStatus(status: ReactCommitStatus): void {
    if (this.statusSnapshot.status === "closed") return;
    if (
      this.statusSnapshot.status === status.status &&
      this.statusSnapshot.error === status.error
    )
      return;
    this.statusSnapshot = status;
    for (const listener of this.statusListeners) {
      try {
        listener();
      } catch (error) {
        this.report(error);
      }
    }
  }

  private tracked(
    work: () => Promise<void>,
    declaration: boolean,
  ): () => Promise<void> {
    this.pendingWork++;
    this.publishStatus({ status: "pending" });
    return async () => {
      let failed = false;
      try {
        await work();
      } catch (error) {
        failed = true;
        if (declaration)
          this.declarationFailure =
            error instanceof Error ? error : new Error(String(error));
        this.publishStatus({
          status: "failed",
          error: error instanceof Error ? error : new Error(String(error)),
        });
        throw error;
      } finally {
        this.pendingWork--;
        if (!failed && this.pendingWork === 0)
          this.publishStatus(
            this.declarationFailure
              ? { status: "failed", error: this.declarationFailure }
              : { status: "ready" },
          );
      }
    };
  }

  private unknownOutcome: unknown;
  private readonly records = new DeclarationRecords();
  private readonly writes: ComponentWrites;
  private readonly session: bigint;
  private tail: Promise<void> = Promise.resolve();
  private latest: Promise<void> = Promise.resolve();
  private pendingRender:
    | { description: ReactWorldDescription; result: Promise<void> }
    | undefined;
  /** Animation controls in the last place of the queue, sent together. */
  private pendingControls: (() => Promise<void>)[] | undefined;
  private signature: string | undefined;
  private fatal: Error | undefined;
  private needsReset = false;
  readonly dataSources: ReactDataSourceRegistry;
  readonly assets: ReactAssetRegistry;
  readonly animations: ReactAnimationRegistry;
  private readonly controls: ReactControlRefs;
  private readonly callbacks: ReactGuiCallbacks;
  private desired: ReactWorldDescription | undefined;
  private assetCommitQueued = false;
  private controlRefreshQueued = false;
  private localFailureGeneration = 0;
  private closing = false;
  /** The serial of the newest description that asset work has applied. */
  private assetSerial = 0;
  /** The serial of the last captured description. */
  private capturedSerial: number | undefined;
  /**
   * What changed since the description the records last matched, while each
   * captured description named its changes; otherwise the next commit
   * compares the whole description.
   */
  private unapplied: UnappliedChanges | undefined;

  constructor(
    private readonly client: ReactWorldClient,
    private readonly options: ReactWorldRootOptions,
  ) {
    this.session = client.session;
    this.fieldWatches = new ReactFieldWatches((error) => this.report(error));
    this.dataSources = new ReactDataSourceRegistry(client, (error) =>
      this.report(error),
    );
    this.controls = new ReactControlRefs(
      client,
      (error) => this.report(error),
      () => {
        if (this.closing || client.closure || this.controlRefreshQueued) return;
        this.controlRefreshQueued = true;
        void this.enqueue(async () => {
          this.controlRefreshQueued = false;
          if (!this.closing && this.desired) await this.publishControls();
        }).catch(() => {});
      },
    );
    this.callbacks = new ReactGuiCallbacks(
      client,
      this.controls,
      (work) => this.scheduleCallback(work),
      (error) => this.report(error),
    );
    void client.closed?.then(({ reason }) => {
      this.fenceBindings?.();
      this.fatal = reason;
      this.publishStatus({ status: "closed" });
      this.closing = true;
      this.dataSources.close();
      this.assets.close();
      this.animations.close();
      this.controls.close();
      this.fieldWatches.fence();
      this.callbacks.fence();
    });
    this.animations = new ReactAnimationRegistry(
      client,
      (control) => this.enqueueControl(control),
      (error) => this.report(error),
    );
    this.assets = new ReactAssetRegistry(
      client,
      () => {
        if (this.closing || client.closure || this.assetCommitQueued) return;
        this.assetCommitQueued = true;
        const generation = this.localFailureGeneration;
        void this.enqueue(async () => {
          this.assetCommitQueued = false;
          // A changed asset changes the fields that refer to it.
          const { desired } = this;
          if (
            this.closing ||
            generation !== this.localFailureGeneration ||
            !desired
          )
            return;
          await this.apply(desired, true);
          this.assetSerial = desired.serial ?? 0;
        }).catch(() => {});
      },
      (error) => this.report(error),
    );
    this.writes = new ComponentWrites(client, this.assets, this.records);
  }

  report(error: unknown): Error {
    const result = error instanceof Error ? error : new Error(String(error));
    try {
      if (this.options.onError) this.options.onError(result);
      else console.error(result);
    } catch (callbackError) {
      console.error("React root error callback failed", callbackError);
    }
    return result;
  }

  private publishEntities(): void {
    this.records.entityRecordsChanged = false;
    const acknowledged: {
      description: ReactEntityDescription;
      entity: bigint;
    }[] = [];
    for (const record of this.records.entities.values())
      if (record.entity !== undefined)
        acknowledged.push({
          description: record.description,
          entity: record.entity,
        });
    this.callbacks.acknowledge(acknowledged);
  }

  private enqueue(work: () => Promise<void>): Promise<void> {
    // Explicit work is an ordering boundary for a replaceable render slot.
    this.pendingRender = undefined;
    this.pendingControls = undefined;
    const result = this.tail.then(this.tracked(work, true));
    this.tail = result.catch((error: unknown) => {
      this.report(error);
    });
    this.latest = result;
    return result;
  }

  /** Controls that directly follow each other share one place in the queue. */
  private enqueueControl(control: () => Promise<void>): Promise<void> {
    const result = new Promise<void>((resolve, reject) => {
      const call = () => {
        const sent = control();
        sent.then(resolve, reject);
        return sent;
      };
      if (this.pendingControls) {
        this.pendingControls.push(call);
        return;
      }
      const calls = [call];
      void this.enqueue(() => {
        if (this.pendingControls === calls) this.pendingControls = undefined;
        return together(calls.map((send) => send()));
      }).catch(() => {});
      this.pendingControls = calls;
    });
    // The queue reports a failure even if the caller does not look at it.
    result.catch(() => {});
    return result;
  }

  private scheduleCallback(work: () => Promise<void>): Promise<void> {
    this.pendingControls = undefined;
    const result = this.tail.then(this.tracked(work, false));
    this.tail = result.catch((error: unknown) => {
      this.report(error);
    });
    return result;
  }

  capture(description: ReactWorldDescription): Promise<void> {
    // Unmount fences before React clears the tree: the empty tree is never
    // committed, so unmount deletes nothing.
    if (this.closing) return this.latest;
    if (this.client.closure) return this.failed(this.client.closure.reason);
    const changes = description.changes;
    if (this.unapplied && changes && changes.base === this.capturedSerial) {
      for (const [index, entity] of changes.entities)
        this.unapplied.entities.set(index, entity);
      for (const [index, component] of changes.components)
        this.unapplied.components.set(index, component);
    } else this.unapplied = undefined;
    this.capturedSerial = description.serial;
    this.desired = description;
    this.dataSources.setDesired(description.dataSources ?? []);
    this.assets.setDesired(description.assets);
    this.animations.setDesired(description.animations);
    this.callbacks.setDesired(description);
    this.controls.setDesired(description);
    if (description.signature === this.signature) {
      if (
        !this.controls.needsPublication() &&
        !this.callbacks.needsPreparation()
      )
        return this.latest;
      const acknowledged = this.latest;
      return this.enqueue(async () => {
        await acknowledged;
        await this.publishControls();
      });
    }
    this.signature = description.signature;
    // A rejected commit keeps its signature: an identical retry dedups to the
    // cached rejection without transport ("an unchanged rejected tree does
    // not retry"), while a corrected tree carries a new signature and
    // re-enters apply against the acknowledged and partially applied state.
    if (this.pendingRender) {
      this.pendingRender.description = description;
      this.latest = this.pendingRender.result;
      return this.latest;
    }
    const pending = { description, result: Promise.resolve() };
    const result = this.enqueue(() => {
      if (this.pendingRender === pending) this.pendingRender = undefined;
      // Asset work queued earlier takes the newest description. Applying an
      // older one after it would delete what the newer one declared.
      const { serial = this.assetSerial } = pending.description;
      if (serial < this.assetSerial) return Promise.resolve();
      return this.apply(pending.description);
    });
    pending.result = result;
    this.pendingRender = pending;
    return result;
  }

  failed(error: unknown): Promise<void> {
    if (this.closing) return this.latest;
    // Snapshot validation has no transport effects. React error boundaries
    // still determine local tree recovery after errors thrown during rendering.
    // Stop resource notifications from reapplying the last valid description
    // while React's committed host tree is invalid. Queue the reset marker so
    // an older apply cannot observe and consume it before acknowledging the
    // records that the corrected render must delete.
    this.signature = undefined;
    this.desired = undefined;
    this.capturedSerial = undefined;
    this.unapplied = undefined;
    this.dataSources.setDesired([]);
    this.localFailureGeneration++;
    return this.enqueue(async () => {
      this.needsReset = true;
      this.controls.reset();
      throw error;
    });
  }

  settled(): Promise<void> {
    return this.latest;
  }

  /** Let queued value callbacks commit application intent before control convergence. */
  callbacksSettled(): Promise<void> {
    return this.tail;
  }

  checkpoint(): Promise<void> {
    this.pendingRender = undefined;
    return this.latest;
  }

  /**
   * Stop authoring: later descriptions are not committed, and refs,
   * callbacks, assets and animations are fenced.
   */
  fence(): void {
    this.fenceBindings?.();
    this.fieldWatches.fence();
    this.publishStatus({ status: "closed" });
    this.closing = true;
    this.dataSources.close();
    this.assets.close();
    this.animations.close();
    this.controls.close();
    this.callbacks.fence();
  }

  /**
   * Send `command` to this root's World at once, beside the declaration
   * batches; fenced authoring and a closed or replaced session send nothing,
   * so unmount sends nothing as it deletes nothing. Returns whether it went.
   */
  sendSystemCommand(command: SystemCommand): boolean {
    if (
      this.closing ||
      this.fatal ||
      this.client.closure ||
      this.client.session !== this.session
    )
      return false;
    try {
      if (!this.client.sendCommand)
        throw new Error("The World client cannot send System commands");
      this.client.sendCommand(command);
      return true;
    } catch (error) {
      this.report(error);
      return false;
    }
  }

  /**
   * Fence and release this root's subscriptions after earlier commits
   * settle. Unmount deletes nothing: entities, components, animation
   * controllers and assets stay in the World. `remove` first deletes what the
   * records hold, for an attached-World boundary whose declaration was
   * removed.
   */
  dispose(remove = false): Promise<void> {
    this.fence();
    return this.enqueue(async () => {
      const errors: unknown[] = [];
      try {
        for (const cleanup of [
          () => this.animations.dispose(remove),
          () => this.controls.dispose(),
          () => this.fieldWatches.dispose(),
          () => this.callbacks.dispose(),
          ...(remove ? [() => this.deleteRecords()] : []),
          () => this.dataSources.dispose(remove),
        ]) {
          try {
            await cleanup();
          } catch (error) {
            errors.push(error);
          }
        }
        if (remove && this.unknownOutcome) errors.push(this.unknownOutcome);
        if (errors.length)
          throw new AggregateError(
            errors,
            "React declaration cleanup is incomplete",
          );
      } finally {
        await this.assets.dispose(remove);
      }
    });
  }

  private checkSession(): void {
    if (this.client.closure) throw this.client.closure.reason;
    if (this.fatal) throw this.fatal;
    if (this.client.session !== this.session) {
      this.fenceBindings?.();
      this.fatal = new Error("Session replacement requires a new React root");
      throw this.fatal;
    }
  }

  /** Send one batch; an outcome, successful or not, returns normally. */
  private async send(operations: Command[]): Promise<BatchOutcome> {
    this.checkSession();
    try {
      return await this.client.batch(operations);
    } catch (error) {
      if (
        error instanceof Error &&
        "code" in error &&
        (error.code === "IPP_REQUEST_NOT_SENT" ||
          error.code === "IPP_REQUEST_REJECTED")
      ) {
        // The generated client may come from another module instance. Match
        // the structural code, not its constructor. Corrected commits can retry.
        throw error;
      }
      // Without an outcome we cannot know what applied. Never guess records
      // or replay an ambiguously completed batch.
      this.fatal = error instanceof Error ? error : new Error(String(error));
      this.fenceBindings?.();
      this.unknownOutcome = this.fatal;
      throw this.fatal;
    }
  }

  resolveEntity(reference: string | bigint): bigint {
    this.checkSession();
    if (typeof reference === "bigint") return reference;
    return this.records.namedEntity(reference).entity!;
  }

  /**
   * A token that stays equal while the acknowledged Camera declaration of
   * `reference` is unchanged: the same entity and the same inserted or
   * adopted Camera component. Undefined when this root does not declare that
   * component, so callers must bind the output again.
   */
  outputWitness(reference: string | bigint): string | undefined {
    if (typeof reference === "bigint") return undefined;
    let record: EntityRecord;
    try {
      record = this.records.namedEntity(reference);
    } catch {
      return undefined;
    }
    const component = this.client.components.Camera?.id;
    for (const declared of this.records.components.values())
      if (
        declared.entity === record &&
        declared.description.component === component
      )
        return `${record.entity}:${declared.serial}`;
    return undefined;
  }

  /**
   * Bring the World to `description`. Unless `whole`, a description whose
   * changes since the one the records match are known writes only those.
   */
  private async apply(
    description: ReactWorldDescription,
    whole = false,
  ): Promise<void> {
    this.checkSession();
    // The ledger reaches the latest capture, which can be newer than this
    // queued snapshot. Applying an older snapshot must compare it in full
    // and leave the newer one needing a full comparison too.
    const latest = description === this.desired;
    const changes =
      whole || this.needsReset || !latest ? undefined : this.unapplied;
    // Claim before yielding so later captures retain their own changes.
    this.unapplied = latest
      ? { entities: new Map(), components: new Map() }
      : undefined;
    if (this.needsReset) this.controls.reset(true);
    const failures: unknown[] = [];
    try {
      await this.controls.releasePending();
    } catch (error) {
      failures.push(error);
    }
    try {
      await this.validateManagedGates(description);
      if (this.needsReset) {
        await this.animations.removeExcept(new Set());
        // The recommit adopts the components on bound entities again,
        // so the reset keeps them, with their last written values.
        await this.deleteRecords(false);
        this.needsReset = false;
      }
      if (!changes || !(await this.applyChanges(description, changes)))
        await this.applyAttempt(description);
    } catch (error) {
      failures.push(error);
    }
    // After a failure the records match no description.
    if (failures.length) this.unapplied = undefined;
    // Callbacks follow the acknowledged tree: a failed commit publishes no
    // registration until a later commit succeeds.
    if (failures.length) this.callbacks.suspend();
    else this.callbacks.resume();
    if (!failures.length) this.declarationFailure = undefined;
    if (failures.length === 1) throw failures[0];
    if (failures.length)
      throw new AggregateError(failures, "React declaration commit incomplete");
  }

  private async validateManagedGates(
    description: ReactWorldDescription,
  ): Promise<void> {
    if (description.changes) return;
    const entitySymbols = new Map(
      description.entities.map((entity) => [
        entity.identity,
        entity.symbolicId,
      ]),
    );
    const owned = new Set(
      [...this.records.components.values()]
        .filter(
          (record) =>
            record.description.component ===
            this.client.components.PresentationGate?.id,
        )
        .map((record) => record.entity.description.symbolicId),
    );
    const unknown = description.components.filter(
      (component) =>
        component.managedGate &&
        !owned.has(entitySymbols.get(component.entity)!),
    );
    if (!unknown.length) return;
    if (!this.client.inspectPage)
      throw new Error(
        "Retained presentation requires entity inspection to protect existing gates",
      );
    const targets = new Map(
      unknown.map((component) => [
        description.entities.find(
          (entity) => entity.identity === component.entity,
        )!.symbolicId,
        component.component,
      ]),
    );
    let after = 0n;
    do {
      this.checkSession();
      const page = await this.client.inspectPage({
        collection: "entities",
        after,
      });
      this.checkSession();
      for (const entity of page.entities) {
        const gate =
          entity.metadata.symbolicId && targets.get(entity.metadata.symbolicId);
        if (
          gate &&
          entity.components.some((component) => component.component === gate)
        )
          throw new Error(
            "Suspense cannot replace an existing PresentationGate owned outside this root; declare an explicit safe boundary",
          );
      }
      after = page.next;
    } while (after !== 0n);
  }

  /**
   * Apply a description that differs from the one the records match only in
   * `changes`: write the changed fields of those component declarations and
   * take their new listeners, without comparing the rest. Returns false,
   * having sent nothing, when the records do not allow it.
   */
  private async applyChanges(
    description: ReactWorldDescription,
    changes: UnappliedChanges,
  ): Promise<boolean> {
    this.checkSession();
    await this.dataSources.prepare(description.dataSources ?? []);
    await this.assets.prepare(description.assets);
    this.checkSession();
    if (
      this.needsReset ||
      this.records.orphans.size ||
      this.records.uncertain.size
    )
      return false;

    const plan = planChanges(this.records, this.writes, changes);
    if (!plan) return false;
    await this.animations.removeExcept(
      new Set(description.animations.map((animation) => animation.identity)),
      plan,
    );
    // The incremental path removes no entities or components.
    if (plan.length) await this.commit(plan);
    await this.animations.apply(
      description.animations,
      this.assets,
      (identity) => this.records.entities.get(identity)?.entity,
    );
    await this.assets.releaseUnused();
    await this.dataSources.releaseUnused(description.dataSources ?? []);
    await this.publishControls();
    return true;
  }

  /**
   * Plan and submit one render: remove components whose declarations
   * disappeared, create or adopt new declared entities, place links, insert
   * or adopt new components and write changed fields, then delete entities
   * whose declarations disappeared.
   */
  private async applyAttempt(
    description: ReactWorldDescription,
  ): Promise<void> {
    this.checkSession();
    await this.dataSources.prepare(description.dataSources ?? []);
    await this.assets.prepare(description.assets);
    this.checkSession();

    const entities = planEntities(this.records, description);
    if (entities.inspect) await this.resolveBoundEntities(entities.inspect);
    const dependencies = description.animations.length
      ? this.animations.dependencies()
      : undefined;
    const { plan, deletions, placed, interrupted, entityRef } = planBatch(
      this.records,
      this.writes,
      description,
      entities,
      dependencies?.retiring,
    );
    // The Host may draw before acknowledging any batch. Include replacements,
    // necessary controller updates and every retirement in the same one.
    if (dependencies)
      this.animations.planRetargets(
        plan,
        description.animations,
        this.assets,
        entityRef,
        dependencies.affected,
      );
    const batch = plan.concat(deletions);
    await this.animations.removeExcept(
      new Set(description.animations.map((animation) => animation.identity)),
      batch,
    );
    let retry = false;
    if (batch.length) retry = await this.commit(batch, placed, interrupted);
    else placed(undefined);
    if (retry) return this.applyAttempt(description);
    await this.resolveBoundEntities();
    await this.animations.apply(
      description.animations,
      this.assets,
      (identity) => this.records.entities.get(identity)?.entity,
    );
    await this.assets.releaseUnused();
    await this.dataSources.releaseUnused(description.dataSources ?? []);
    await this.publishControls();
  }

  /**
   * Find the handles of bound entities that no command has resolved yet,
   * from the World's entity records, except those whose symbolic id is in
   * `pending`. Without an inspection client their handles stay unknown until
   * a command refers to them.
   */
  private async resolveBoundEntities(
    pending: ReadonlySet<string> = new Set(),
  ): Promise<void> {
    const unresolved = new Map<string, EntityRecord[]>();
    for (const record of this.records.entities.values())
      if (
        record.entity === undefined &&
        !pending.has(record.description.symbolicId)
      ) {
        const symbol = record.description.symbolicId;
        unresolved.set(symbol, [...(unresolved.get(symbol) ?? []), record]);
      }
    if (!unresolved.size || !this.client.inspectPage) return;
    let after = 0n;
    do {
      this.checkSession();
      const page = await this.client.inspectPage({
        collection: "entities",
        after,
      });
      for (const entity of page.entities) {
        const symbol = entity.metadata.symbolicId;
        if (symbol === null) continue;
        for (const record of unresolved.get(symbol) ?? [])
          record.entity = entity.id;
        unresolved.delete(symbol);
      }
      after = page.next;
    } while (after !== 0n && unresolved.size);
    this.publishEntities();
    if (unresolved.size)
      throw new Error(
        `Bound entities are missing: ${[...unresolved.keys()].join(", ")}`,
      );
  }

  private async publishControls(): Promise<void> {
    const reacknowledged = [...this.records.reacknowledged];
    this.records.reacknowledged.clear();
    await this.controls.publish((identity) => {
      const record = this.records.components.get(identity);
      const entity = record?.entity;
      const handle = entity?.entity;
      if (!record || !entity || handle === undefined) return;
      return {
        entity: handle,
        component: record.description.component,
        valid: () =>
          this.records.components.get(identity) === record &&
          entity.entity === handle &&
          !this.records.orphans.has(entity),
      };
    }, reacknowledged);
    await this.callbacks.prepare();
  }

  /**
   * Delete what the records hold: the entities of declared records, the
   * components declared on bound entities (unless `boundComponents` is
   * false) and the entities an unknown-extent batch may have created.
   * Removals that find their target already gone count as done.
   */
  private async deleteRecords(boundComponents = true): Promise<void> {
    const operations = planCleanup(this.records, boundComponents);
    if (operations.length) await this.submitCleanup(operations);
    this.records.clear();
    this.unapplied = undefined;
    this.publishEntities();
  }

  /** Cleanup must remain possible after an unrelated fatal commit error. The
   * original session fence still applies; a removal whose target is already
   * gone is skipped and the rest resubmitted. */
  private async submitCleanup(operations: Command[]): Promise<void> {
    while (operations.length) {
      if (this.client.session !== this.session)
        throw new Error("Session replacement prevented React root cleanup");
      const outcome = await this.client.batch(operations);
      if (outcome.ok) return;
      const count = appliedCommands(outcome, operations.length);
      if (count === undefined || !removedAlready(operations[count]!, outcome))
        throw new ReactWorldBatchRejectedError(outcome);
      operations = operations.slice(count + 1);
    }
  }

  /** Submit a batch and publish the resulting records even after a partial rejection. */
  private async commit(
    plan: readonly PlannedCommand[],
    completed?: (batch: AppliedBatch) => void,
    interrupted?: (applied: readonly Command[]) => void,
  ): Promise<boolean> {
    try {
      const commands = plan.map((planned) => planned.command);
      const outcome = await this.send(commands);

      return acknowledgeBatch(this.records, outcome, commands, plan, {
        completed,
        interrupted,
        uncertain: () => this.resetUncertain(commands),
        fatal: (error) => {
          this.fenceBindings?.();
          this.fatal = error;
        },
      });
    } finally {
      this.records.pruneOrphans();
      if (this.records.entityRecordsChanged) this.publishEntities();
    }
  }

  /**
   * A rejected batch whose applied extent is unknown: the next commit deletes
   * what the records hold and every entity the batch may have created, by
   * symbol, then commits again.
   */
  private resetUncertain(commands: readonly Command[]): void {
    for (const command of commands)
      if (command.kind === "create" && command.metadata.symbolicId !== null)
        this.records.uncertain.add(command.metadata.symbolicId);
    this.needsReset = true;
    this.controls.reset();
  }
}
