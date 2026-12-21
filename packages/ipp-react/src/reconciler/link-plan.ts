import {
  orderEntityLinks,
  siblingChains,
  siblingsInPlace,
  type ResolvedEntityLink,
} from "./entity-links.js";
import type { ReactEntityReference } from "./entity-references.js";
import type { Command, EntityRef } from "@ipp/client";
import type { ReactEntityDescription, ReactWorldDescription } from "./tree.js";
import type { DeclarationRecords, LinkRecord } from "./records.js";
import type { AppliedBatch, PlannedCommand } from "./acknowledgement.js";

/** Plan placements by resolved handle and defer sibling order updates until acknowledgement. */
export function planLinks(
  plan: PlannedCommand[],
  records: DeclarationRecords,
  links: ReactWorldDescription["links"],
  desiredEntities: ReadonlyMap<number, ReactEntityDescription>,
  created: ReadonlyMap<number, number>,
  entityRef: (identity: number) => EntityRef,
) {
  // Link ordering compares entities by handle; an entity whose handle this
  // batch reveals has a negative placeholder key until it applies.
  const placeholders = new Map<bigint, number>();
  let nextPlaceholder = -1n;
  const keyOf = (identity: number): bigint => {
    const record = created.has(identity)
      ? undefined
      : records.entities.get(identity);
    if (record?.entity !== undefined) return record.entity;
    const key = nextPlaceholder--;
    placeholders.set(key, identity);
    return key;
  };
  const entityKeys = new Map<number, bigint>();
  const resolveKey = (
    reference: ReactEntityReference | null,
  ): bigint | null => {
    if (reference === null || typeof reference === "bigint") return reference;
    let key = entityKeys.get(reference.entity);
    if (key === undefined) {
      if (!desiredEntities.has(reference.entity))
        throw new Error("Missing link declaration entity");
      key = keyOf(reference.entity);
      entityKeys.set(reference.entity, key);
    }
    return key;
  };
  const keyRef = (key: bigint): EntityRef =>
    key < 0n ? entityRef(placeholders.get(key)!) : { kind: "handle", id: key };
  /** The handle a placeholder key stands for, once a batch revealed it. */
  const acknowledgedKey = (
    key: bigint | null,
    batch: AppliedBatch | undefined,
  ): bigint | null | undefined => {
    if (key === null || key >= 0n) return key;
    const identity = placeholders.get(key)!;
    const alias = created.get(identity);
    if (alias !== undefined) return batch?.entity(alias);
    return batch?.symbols.get(desiredEntities.get(identity)!.symbolicId);
  };
  const acknowledgedLink = (
    link: ResolvedEntityLink,
    batch: AppliedBatch | undefined,
  ): ResolvedEntityLink => {
    const target = acknowledgedKey(link.target, batch);
    const parent = acknowledgedKey(link.parent, batch);
    const before = acknowledgedKey(link.before, batch);
    if (target == null || parent === undefined || before === undefined)
      throw new Error("Missing entity of an applied placement");
    return { ...link, target, parent, before };
  };

  const desiredLinks = new Map(links.map((link) => [link.identity, link]));
  const keptLinks = new Map<number, LinkRecord>();
  for (const [identity, link] of records.links) {
    const next = desiredLinks.get(identity);
    if (
      next &&
      next.entity === link.description.entity &&
      !created.has(next.entity) &&
      records.entities.get(next.entity) === link.entity
    )
      keptLinks.set(identity, link);
    // A removed link leaves its entity where it was.
    else records.links.delete(identity);
  }
  const resolvedLinks = orderEntityLinks(
    links.map((link) => ({
      ...link,
      target: resolveKey({ entity: link.entity })!,
      parent: resolveKey(link.parent),
      before: resolveKey(link.before),
    })),
  );
  // Placement labels are fixed when a link is placed, so a sibling keeps
  // its label until moved. Within one sibling chain, keep the largest set of
  // retained links whose previous order already agrees and place every
  // other link before its successor, last sibling first. Groups that are
  // not one chain re-place any link whose declaration or anchor moved.
  const chains = siblingChains(resolvedLinks);
  const chained = new Set<number>();
  const inPlace = new Set<number>();
  for (const [parent, order] of chains) {
    if (!order) continue;
    for (const identity of order) chained.add(identity);
    const previous = records.linkOrders.get(parent);
    if (!previous) continue;
    const candidates = order.filter(
      (identity) => keptLinks.get(identity)?.description.parent === parent,
    );
    for (const identity of siblingsInPlace(candidates, previous))
      inPlace.add(identity);
  }
  const placedGroups = new Set<bigint | null>();
  const unplaced: { record: LinkRecord; link: ResolvedEntityLink }[] = [];
  const movedLinks = new Set<bigint>();
  for (const link of resolvedLinks) {
    const kept = keptLinks.get(link.identity);
    if (kept) {
      const moves = chained.has(link.identity)
        ? !inPlace.has(link.identity)
        : kept.description.parent !== link.parent ||
          kept.description.before !== link.before ||
          (link.before !== null && movedLinks.has(link.before));
      if (!moves) {
        unplaced.push({ record: kept, link });
        continue;
      }
    }
    placedGroups.add(link.parent);
    movedLinks.add(link.target);
    plan.push({
      command: {
        kind: "placeEntity",
        entity: keyRef(link.target),
        placement: {
          parent: link.parent === null ? null : keyRef(link.parent),
          before: link.before === null ? null : keyRef(link.before),
        },
      },
      applied: (batch) => {
        const entity = records.entities.get(link.entity);
        if (entity)
          records.links.set(link.identity, {
            description: acknowledgedLink(link, batch),
            entity,
          });
      },
    });
  }

  // Once every placement applied, retained links that kept their labels
  // adopt their declared anchors and each sibling chain becomes the order
  // later commits compare against.
  const placed = (batch: AppliedBatch | undefined) => {
    for (const { record, link } of unplaced)
      if (records.links.get(link.identity) === record)
        record.description = acknowledgedLink(link, batch);
    const orders = new Map<bigint | null, ReadonlyMap<number, number>>();
    for (const [parent, order] of chains) {
      const key = acknowledgedKey(parent, batch);
      if (!order || key === undefined) continue;
      orders.set(
        key,
        new Map(order.map((identity, index) => [identity, index])),
      );
    }
    records.linkOrders = orders;
  };

  const interrupted = (applied: readonly Command[]) => {
    if (applied.some((command) => command.kind === "placeEntity"))
      for (const parent of placedGroups) records.forgetOrder(parent);
  };
  return { placed, interrupted };
}
