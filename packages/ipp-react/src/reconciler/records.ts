import type { DeclarationFieldValue } from "./field-values.js";
import type { ResolvedEntityLink } from "./entity-links.js";
import type { DynamicValue } from "@ipp/client";
import type {
  ReactComponentDescription,
  ReactEntityDescription,
  ReactWorldFieldValue,
} from "./tree.js";
import type { AppliedBatch } from "./acknowledgement.js";

/**
 * An entity this root reaches through an Entity declaration. A declared
 * entity (`<Entity id>`) is created or adopted by the root and deleted when
 * its declaration disappears; a bound entity (`<Entity bindTo>`) is only
 * referred to by its symbolic id and never deleted.
 */
export interface EntityRecord {
  description: ReactEntityDescription;
  /** The handle; a bound entity's is learned when a command resolves it. */
  entity: bigint | undefined;
}

/**
 * A component declaration whose component the root inserted or adopted; the
 * component is removed when its declaration disappears.
 */
export interface ComponentRecord {
  description: ReactComponentDescription;
  readonly entity: EntityRecord;
  /** Changes when the root inserts or adopts the component again. */
  readonly serial: number;
  /** Acknowledged declared values, with batch aliases replaced by handles. */
  readonly fields: Map<number, DeclarationFieldValue>;
  readonly properties: Record<string, DynamicValue | null>;
  /** The resolved field map whose every value is acknowledged. */
  declared: ReadonlyMap<number, ReactWorldFieldValue> | undefined;
}

/** The placement the root last applied for a link declaration. */
export interface LinkRecord {
  description: ResolvedEntityLink;
  readonly entity: EntityRecord;
}

/** Declarations and handles retained across complete, partial and corrected batches. */
export class DeclarationRecords {
  readonly entities = new Map<number, EntityRecord>();
  /** Records whose declaration disappeared and whose cleanup is pending. */
  readonly orphans = new Set<EntityRecord>();
  /**
   * Symbolic ids of entities a batch of unknown applied extent may have
   * created. They have no record, so cleanup deletes them by symbol.
   */
  readonly uncertain = new Set<string>();
  readonly components = new Map<number, ComponentRecord>();
  /**
   * Component declarations whose acknowledgement changed since controls were
   * last published, so publication rechecks only these.
   */
  readonly reacknowledged = new Set<number>();
  readonly links = new Map<number, LinkRecord>();
  /** Per resolved parent, each link's position in the last fully applied
   * sibling chain; a partially applied placement forgets its group. */
  linkOrders = new Map<bigint | null, ReadonlyMap<number, number>>();
  /** Entity records changed since they were last published to callbacks. */
  entityRecordsChanged = true;
  /** The handle each symbol had when bound records last learned it. */
  private readonly learned = new Map<string, bigint>();

  beginPlan(): void {
    this.entityRecordsChanged = true;
    this.learned.clear();
  }

  /** Forget a record and every component and link declared on it. */
  forgetEntity(record: EntityRecord): void {
    this.entityRecordsChanged = true;
    this.orphans.delete(record);
    for (const [identity, entity] of this.entities)
      if (entity === record) this.entities.delete(identity);
    for (const [identity, component] of this.components)
      if (component.entity === record) this.forgetComponent(identity);
    for (const [identity, link] of this.links)
      if (link.entity === record) this.links.delete(identity);
  }

  /** Forget one component record; its control is acknowledged anew. */
  forgetComponent(identity: number): void {
    this.components.delete(identity);
    this.reacknowledged.add(identity);
  }

  /** Forget bound records whose declared components are all removed. */
  pruneOrphans(): void {
    for (const record of this.orphans)
      if (
        record.description.kind === "bound" &&
        ![...this.components.values()].some(
          (component) => component.entity === record,
        )
      )
        this.orphans.delete(record);
  }

  /** Forget every record after its World state was deleted. */
  clear(): void {
    this.entities.clear();
    this.orphans.clear();
    this.components.clear();
    this.links.clear();
    this.linkOrders.clear();
    this.learned.clear();
    this.uncertain.clear();
  }

  /** The record of the one entity a symbolic reference names. */
  namedEntity(reference: string): EntityRecord {
    let match: EntityRecord | undefined;
    for (const record of this.entities.values()) {
      if (
        record.description.symbolicId !== reference ||
        record.entity === undefined
      )
        continue;
      if (match && match.entity !== record.entity)
        throw new Error(
          `Reference must identify one acknowledged Entity: ${reference}`,
        );
      match = record;
    }
    if (!match)
      throw new Error(
        `Reference must identify one acknowledged Entity: ${reference}`,
      );
    return match;
  }

  /** Forget a sibling order whose placement a rejected batch interrupted. */
  forgetOrder(parent: bigint | null): void {
    if (parent === null || parent >= 0n) this.linkOrders.delete(parent);
  }

  /** Record the handles an outcome reports for bound entities' symbols. */
  learnSymbols(batch: AppliedBatch): void {
    // Bound records took each known handle when it was learned, and only a
    // full commit adds bound records.
    let unknown = false;
    for (const [symbol, entity] of batch.symbols)
      if (this.learned.get(symbol) !== entity) unknown = true;
    if (!unknown) return;
    for (const record of [...this.entities.values(), ...this.orphans]) {
      if (record.description.kind !== "bound") continue;
      const entity = batch.symbols.get(record.description.symbolicId);
      if (entity === undefined || entity === record.entity) continue;
      // Controls acknowledged on the previous handle are rechecked.
      if (record.entity !== undefined)
        for (const [identity, component] of this.components)
          if (component.entity === record) this.reacknowledged.add(identity);
      record.entity = entity;
      this.entityRecordsChanged = true;
    }
    for (const [symbol, entity] of batch.symbols)
      this.learned.set(symbol, entity);
  }
}
