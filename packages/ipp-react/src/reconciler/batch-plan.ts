import type { ReactEntityReference } from "./entity-references.js";
import type { Command, EntityRef } from "@ipp/client";
import type {
  ReactComponentDescription,
  ReactEntityDescription,
  ReactWorldDescription,
} from "./tree.js";
import type {
  DeclarationRecords,
  EntityRecord,
  ComponentRecord,
} from "./records.js";
import type { PlannedCommand } from "./acknowledgement.js";
import type { ComponentWrites } from "./component-writes.js";
import { planLinks } from "./link-plan.js";

/**
 * Declarations that changed since the records last matched a description, by
 * their position in the descriptions; later changes replace earlier ones.
 */
export interface UnappliedChanges {
  readonly entities: Map<number, ReactEntityDescription>;
  readonly components: Map<number, ReactComponentDescription>;
}

function recordRef(record: EntityRecord): EntityRef {
  return record.description.kind === "bound" || record.entity === undefined
    ? { kind: "symbol", symbol: record.description.symbolicId }
    : { kind: "handle", id: record.entity };
}

/** Prepare creation aliases, or resolve links to existing World entities before planning placements. */
export function planEntities(
  records: DeclarationRecords,
  description: ReactWorldDescription,
) {
  records.beginPlan();
  let nextAlias = 1;

  // Entity records: keep a declaration's record while its symbolic id is
  // unchanged. An id that moved to another node (a keyed remount or a moved
  // declaration) takes over the record whose declaration disappeared, so
  // its entity is not deleted. A description has at most one `<Entity id>`
  // declaration per symbolic id.
  const desiredEntities = new Map(
    description.entities.map((entity) => [entity.identity, entity]),
  );
  for (const [identity, record] of records.entities) {
    const next = desiredEntities.get(identity);
    if (next?.symbolicId === record.description.symbolicId)
      record.description = next;
    else {
      records.entities.delete(identity);
      records.orphans.add(record);
    }
  }
  const orphanSymbols = new Map<string, Set<EntityRecord>>();
  for (const record of records.orphans) {
    const symbol = record.description.symbolicId;
    const group = orphanSymbols.get(symbol) ?? new Set<EntityRecord>();
    group.add(record);
    orphanSymbols.set(symbol, group);
  }
  const knownSymbols = new Map<string, EntityRecord>();
  for (const record of records.entities.values())
    if (
      record.entity !== undefined &&
      !knownSymbols.has(record.description.symbolicId)
    )
      knownSymbols.set(record.description.symbolicId, record);
  const created = new Map<number, number>();
  for (const entity of description.entities) {
    if (records.entities.has(entity.identity)) continue;
    const orphan = orphanSymbols.get(entity.symbolicId)?.values().next().value;
    if (orphan) {
      records.orphans.delete(orphan);
      orphanSymbols.get(entity.symbolicId)!.delete(orphan);
      orphan.description = entity;
      records.entities.set(entity.identity, orphan);
      if (orphan.entity !== undefined && !knownSymbols.has(entity.symbolicId))
        knownSymbols.set(entity.symbolicId, orphan);
    } else if (entity.kind === "bound") {
      const known = knownSymbols.get(entity.symbolicId);
      records.entities.set(entity.identity, {
        description: entity,
        entity: known?.entity,
      });
    } else created.set(entity.identity, nextAlias++);
  }
  records.pruneOrphans();

  // Links compare entities by handle, so two bound declarations that name
  // one entity by different symbolic ids conflict. Resolve the bound
  // entities links name before planning, so such a conflict rejects the
  // render before any placement. A bound declaration of an entity this
  // render creates has no handle yet; its symbol resolves at the Host once
  // the creation applies.
  const creating = new Set(
    [...created.keys()].map(
      (identity) => desiredEntities.get(identity)!.symbolicId,
    ),
  );
  const linked = (reference: ReactEntityReference | null) => {
    if (reference === null || typeof reference === "bigint") return false;
    const record = records.entities.get(reference.entity);
    return (
      record?.entity === undefined &&
      record?.description.kind === "bound" &&
      !creating.has(record.description.symbolicId)
    );
  };

  const inspect = description.links.some(
    (link) =>
      linked({ entity: link.entity }) ||
      linked(link.parent) ||
      linked(link.before),
  );
  return { desiredEntities, created, inspect: inspect ? creating : undefined };
}

/** Keep retiring targets alive until replacements have been inserted and placed. */
export function planBatch(
  records: DeclarationRecords,
  writes: ComponentWrites,
  description: ReactWorldDescription,
  { desiredEntities, created }: ReturnType<typeof planEntities>,
  retiring?: (handle: bigint, component?: number) => boolean,
) {
  const plan: PlannedCommand[] = [];
  const deletions: PlannedCommand[] = [];
  const entityRef = (identity: number): EntityRef => {
    const alias = created.get(identity);
    if (alias !== undefined) return { kind: "alias", alias };
    const record = records.entities.get(identity);
    if (!record) throw new Error("Missing declaration entity");
    return recordRef(record);
  };

  // Component declarations that disappeared or moved. Another declaration
  // of the same component on the same entity takes over its component;
  // entity deletion removes the components of declared entities.
  const desiredComponents = new Map(
    description.components.map((component) => [component.identity, component]),
  );
  const componentOwners = new Map<number, Map<string, Set<number>>>();
  for (const declaration of description.components) {
    const owners =
      componentOwners.get(declaration.component) ??
      new Map<string, Set<number>>();
    const symbol = desiredEntities.get(declaration.entity)!.symbolicId;
    const identities = owners.get(symbol) ?? new Set<number>();
    identities.add(declaration.identity);
    owners.set(symbol, identities);
    componentOwners.set(declaration.component, owners);
  }
  const retained = new Map<number, ComponentRecord>();
  for (const [identity, record] of records.components) {
    const next = desiredComponents.get(identity);
    const entity = record.entity;
    const component = record.description.component;
    if (
      next &&
      next.component === component &&
      records.entities.get(next.entity) === entity
    ) {
      retained.set(identity, record);
      continue;
    }
    // Another declaration of the component on the same entity keeps it,
    // including one under a `bindTo` reference to its symbolic id.
    const owners = componentOwners
      .get(component)
      ?.get(entity.description.symbolicId);
    const covered = !!owners && (owners.size > 1 || !owners.has(identity));
    const deleted =
      entity.description.kind === "declared" && records.orphans.has(entity);
    if (covered || deleted) {
      records.forgetComponent(identity);
      continue;
    }
    const targeted =
      entity.entity !== undefined && retiring?.(entity.entity, component);
    (targeted ? deletions : plan).push({
      command: {
        kind: "removeComponent",
        entity: recordRef(entity),
        component,
      },
      applied: () => {
        if (records.components.get(identity) === record)
          records.forgetComponent(identity);
      },
    });
  }
  records.pruneOrphans();

  for (const entity of description.entities) {
    const alias = created.get(entity.identity);
    if (alias === undefined) continue;
    plan.push({
      command: {
        kind: "create",
        alias,
        metadata: { symbolicId: entity.symbolicId, classes: [] },
        adopt: true,
      },
      applied: (batch) => {
        records.entities.set(entity.identity, {
          description: entity,
          entity: batch.entity(alias),
        });
      },
    });
  }

  const placement = planLinks(
    plan,
    records,
    description.links,
    desiredEntities,
    created,
    entityRef,
  );
  writes.append(plan, description.components, retained, entityRef);
  // Entities whose declarations disappeared are deleted last, after the
  // commands that may still refer to them.
  for (const record of records.orphans)
    if (record.description.kind === "declared") {
      if (record.entity !== undefined) retiring?.(record.entity);
      deletions.push({
        command: { kind: "delete", entity: recordRef(record) },
        applied: () => records.acknowledgeDeletion(record),
      });
    }
  return { plan, deletions, entityRef, ...placement };
}

/** Plan only changed declarations. An unknown record requires a full plan before submission. */
export function planChanges(
  records: DeclarationRecords,
  writes: ComponentWrites,
  changes: UnappliedChanges,
): PlannedCommand[] | undefined {
  // Validate the entire set before changing records. A missing record
  // falls back to structural planning against the previous acknowledgement.
  for (const entity of changes.entities.values()) {
    const record = records.entities.get(entity.identity);
    if (
      record?.description.symbolicId !== entity.symbolicId ||
      record.description.kind !== entity.kind
    )
      return undefined;
  }
  for (const declared of changes.components.values()) {
    const record = records.components.get(declared.identity);
    if (
      record?.description.component !== declared.component ||
      records.entities.get(declared.entity) !== record.entity
    )
      return undefined;
  }
  for (const entity of changes.entities.values())
    records.entities.get(entity.identity)!.description = entity;
  const entityRef = (identity: number): EntityRef =>
    recordRef(records.entities.get(identity)!);
  const plan: PlannedCommand[] = [];
  // Coalesced changes can arrive out of tree order.
  for (const index of [...changes.components.keys()].sort((a, b) => a - b)) {
    const declared = changes.components.get(index)!;
    writes.update(
      plan,
      records.components.get(declared.identity)!,
      declared,
      entityRef,
    );
  }
  return plan;
}

/** Delete declared entities and optionally remove components from bound entities. */
export function planCleanup(
  records: DeclarationRecords,
  boundComponents: boolean,
): Command[] {
  const operations: Command[] = [];
  const bound = (record: EntityRecord) => record.description.kind === "bound";
  for (const component of records.components.values())
    if (boundComponents && bound(component.entity))
      operations.push({
        kind: "removeComponent",
        entity: {
          kind: "symbol",
          symbol: component.entity.description.symbolicId,
        },
        component: component.description.component,
      });
  const deleted = new Set<bigint>();
  const symbols = new Set<string>();
  for (const record of [...records.entities.values(), ...records.orphans])
    if (
      !bound(record) &&
      record.entity !== undefined &&
      !deleted.has(record.entity)
    ) {
      deleted.add(record.entity);
      symbols.add(record.description.symbolicId);
      operations.push({
        kind: "delete",
        entity: { kind: "handle", id: record.entity },
      });
    }
  for (const symbol of records.uncertain)
    if (!symbols.has(symbol))
      operations.push({ kind: "delete", entity: { kind: "symbol", symbol } });

  return operations;
}
