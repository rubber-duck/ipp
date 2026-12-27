import type {
  Client,
  LifecycleWatchEvent,
  LifecycleTargetEvent,
  AssetResourceSnapshot,
  SpatialWorldClient,
  HostClientBase,
} from "@ipp/client";
import {
  aliasId,
  createEntity,
  successfulBatch,
} from "../../fixtures/commands.js";
import type { DriverConnectOptions } from "../../harness/driver.js";
import {
  LIFECYCLE,
  CONSTRAINTS,
  RENDER,
  selectSystems,
} from "../../fixtures/system-selections.js";
import { check } from "../../harness/page/checks.js";

function changes(events: LifecycleWatchEvent[]): LifecycleTargetEvent[] {
  return events.filter(
    (event): event is LifecycleTargetEvent => event.kind === "event",
  );
}

function insert(client: Client, id: bigint, value = 1) {
  const scalar = client.components.Scalar!;
  return {
    kind: "insertComponent" as const,
    entity: { kind: "handle" as const, id },
    component: scalar.id,
    fields: [
      {
        offset: scalar.fields.value!.offset,
        value: { kind: "f32" as const, value },
      },
    ],
  };
}

function target(client: Client, entity: bigint) {
  return {
    kind: "component" as const,
    entity,
    component: client.components.Scalar!.id,
  };
}

async function barrier(client: Client): Promise<void> {
  const state = await client.inspect();
  await client.waitForFrame(state.tick);
}

/** Shared native/browser scenario: generated clients, production commands and owned events. */
export async function lifecycleSubscriptions(
  client: SpatialWorldClient,
  record: DriverConnectOptions["record"],
) {
  const scalar = client.components.Scalar;
  check(scalar?.fields.value, "Scalar contract required");
  const field = (value: number) => ({
    offset: scalar.fields.value!.offset,
    value: { kind: "f32" as const, value },
  });
  const events: LifecycleWatchEvent[] = [];
  const fields = [scalar.fields.value.offset];
  const id = aliasId(
    successfulBatch(await client.batch([createEntity(1, "lifecycle-scalar")])),
    1,
  );
  const watch = await client.watchLifecycle(
    [{ ...target(client, id), fields }],
    (event) => events.push(event),
  );
  try {
    const lifetime = watch.baselines[0]!.lifetime;
    check(
      lifetime.kind === "component" &&
        lifetime.entityLive &&
        lifetime.incarnation === null,
      "Missing component must have a live owner",
    );
    successfulBatch(await client.batch([insert(client, id)]));
    await barrier(client);
    const inserted = changes(events)[0]?.observation;
    check(
      inserted?.kind === "component" &&
        inserted.change === "inserted" &&
        inserted.previousIncarnation === null &&
        inserted.incarnation !== null,
      "Missing insertion identity",
    );
    const before = events.length;
    const write = (value: number) => ({
      kind: "setField" as const,
      entity: { kind: "handle" as const, id },
      component: scalar.id,
      field: field(value),
    });
    successfulBatch(await client.batch([write(1)]));
    await barrier(client);
    check(events.length === before, "Unchanged fields produced records");
    const failed = await client.batch([
      write(2),
      write(3),
      { ...write(4), entity: { kind: "handle", id: 0xffff_ffffn } },
    ]);
    check(!failed.ok, "Stale handle accepted");
    await barrier(client);
    const latest = events.at(-1);
    check(
      events.length === before + 1 &&
        latest?.kind === "value" &&
        latest.values?.[0]?.value === 3,
      "A failed suffix lost the applied prefix or exposed intermediate field writes",
    );
    successfulBatch(
      await client.batch([
        insert(client, id, 4),
        { kind: "delete", entity: { kind: "handle", id } },
      ]),
    );
    await barrier(client);
    // Entity retirement is recorded by the delete command. Its component
    // transitions follow in component order at the same operation boundary.
    const transitions = changes(events);
    const [, replacement, deleted, removed] = transitions.map(
      (event) => event.observation,
    );
    check(
      transitions.length === 4 &&
        replacement?.kind === "component" &&
        replacement.change === "replaced" &&
        replacement.previousIncarnation === inserted.incarnation &&
        replacement.incarnation !== null &&
        replacement.incarnation !== inserted.incarnation &&
        deleted?.kind === "entity" &&
        deleted.change === "deleted" &&
        removed?.kind === "component" &&
        removed.change === "removed" &&
        removed.previousIncarnation === replacement.incarnation &&
        removed.incarnation === null,
      "Expected insertion, replacement, entity deletion and component removal in order",
    );
    await record("lifecycle.watches", { events, failed });
    return { observations: events.length };
  } finally {
    await watch.remove();
  }
}

export async function assetLifecycleSubscriptions(
  client: SpatialWorldClient,
  record: DriverConnectOptions["record"],
) {
  const mesh = client.components.MeshInstance;
  check(mesh?.fields.source, "MeshInstance contract required");
  const source = "ipp://mesh/cube?width=1.25&height=1&length=1";
  const events: AssetResourceSnapshot[] = [];
  const unsubscribe = client.onResourceChange((resource) =>
    events.push(resource),
  );
  const ids: bigint[] = [];
  const create = async (name: string, source: string) => {
    const result = successfulBatch(
      await client.batch([
        createEntity(1, name),
        {
          kind: "insertComponent",
          entity: { kind: "alias", alias: 1 },
          component: mesh.id,
          fields: [
            {
              offset: mesh.fields.source!.offset,
              value: { kind: "string", value: source },
            },
          ],
        },
      ]),
    );
    const id = aliasId(result, 1);
    ids.push(id);
    return id;
  };
  const awaitAsset = async (
    source: string,
    status: "loaded" | "failed",
    after = 0,
  ) => {
    for (let attempt = 0; attempt < 120; attempt++) {
      await barrier(client);
      const event = events
        .slice(after)
        .find((event) => event.source === source && event.status === status);
      if (event) return event;
    }
    throw new Error(`Subscribed resource did not reach ${status}: ${source}`);
  };
  try {
    const first = await create("lifecycle-asset", source);
    const resource = await awaitAsset(source, "loaded");
    successfulBatch(
      await client.batch([
        { kind: "delete", entity: { kind: "handle", id: first } },
      ]),
    );
    ids.splice(ids.indexOf(first), 1);
    await barrier(client);
    check(
      !(await client.inspect()).resources.some((r) => r.id === resource.id),
      "Released resource remained live",
    );
    const beforeReload = events.length;
    await create("lifecycle-reacquired", source);
    const replacement = await awaitAsset(source, "loaded", beforeReload);
    check(
      replacement.id !== resource.id,
      "Reacquisition after retirement uses a fresh generational identity",
    );
    const failedSource = "ipp://mesh/not-a-recipe";
    await create("lifecycle-unavailable", failedSource);
    const failed = await awaitAsset(failedSource, "failed");
    check(
      !!failed.error,
      "Failed acquisition includes its actual provider diagnostic",
    );
    await record("lifecycle.assets", {
      events,
      resource,
      replacement,
      failed,
    });
    return {
      resource: resource.id,
      replacement: replacement.id,
      observations: events.length,
    };
  } finally {
    unsubscribe();
    if (ids.length)
      successfulBatch(
        await client.batch(
          ids.map((id) => ({ kind: "delete", entity: { kind: "handle", id } })),
        ),
      );
  }
}

/** Reattachment reuses a World while fencing subscription identities and queued data. */
export async function lifecycleSessionIsolation(
  host: HostClientBase<SpatialWorldClient>,
) {
  const world = await host.createWorld({
    selectedSystems: selectSystems(RENDER, CONSTRAINTS, LIFECYCLE),
    symbolicId: "lifecycle-session",
  });
  const first = await host.openWorld(world.reference);
  const entity = aliasId(
    successfulBatch(await first.batch([createEntity(1, "session")])),
    1,
  );
  const oldEvents: LifecycleWatchEvent[] = [];
  await first.watchLifecycle([target(first, entity)], (event) =>
    oldEvents.push(event),
  );
  const firstSession = first.session;
  await first.close();
  const next = await host.openWorld(world.reference);
  check(next.session !== firstSession, "Reattachment requires a new session");
  const fresh: LifecycleWatchEvent[] = [];
  await next.watchLifecycle([target(next, entity)], (event) =>
    fresh.push(event),
  );
  try {
    successfulBatch(await next.batch([insert(next, entity)]));
    await barrier(next);
    check(
      oldEvents.length === 0,
      "Detached session must not receive replacement-session events",
    );
    check(
      changes(fresh).length === 1,
      "Replacement session starts one fresh subscription",
    );
    await next.close();
    const third = await host.openWorld(world.reference);
    successfulBatch(await third.batch([insert(third, entity, 2)]));
    await barrier(third);
    check(
      changes(fresh).length === 1,
      "Client close releases subscriptions in surviving Worlds",
    );
    return {
      firstSession,
      nextSession: next.session,
      observations: fresh.length,
    };
  } finally {
    await host.destroyWorld(world.reference);
  }
}

/**
 * A burst in one indivisible batch spans several lifecycle responses: every observation is
 * delivered in order, bounded only by the connection's byte budget.
 */
export async function lifecycleBurst(
  client: SpatialWorldClient,
  record: DriverConnectOptions["record"],
) {
  const events: LifecycleWatchEvent[] = [];
  const ids = successfulBatch(
    await client.batch(
      Array.from({ length: 301 }, (_, i) => createEntity(i + 1, "burst-" + i)),
    ),
  ).aliases.map((entry) => entry.id);
  const watch = await client.watchLifecycle(
    ids.map((id) => target(client, id)),
    (event) => events.push(event),
  );
  try {
    const remove = (id: bigint) => ({
      kind: "delete" as const,
      entity: { kind: "handle" as const, id },
    });
    successfulBatch(await client.batch(ids.slice(0, 300).map(remove)));
    await barrier(client);
    const ordered = changes(events);
    check(
      ordered.length === 300 &&
        ordered.every(
          (event, index) =>
            event.observation.kind === "entity" &&
            event.observation.entity === ids[index] &&
            (index === 0 || event.sequence > ordered[index - 1]!.sequence),
        ),
      "Lost or reordered deletion",
    );
    successfulBatch(await client.batch([remove(ids[300]!)]));
    await barrier(client);
    check(
      events.length === 301 && !client.closure,
      "Tracking stopped after a burst",
    );
    await record("lifecycle.burst", { events: events.length });
    return { events: events.length };
  } finally {
    await watch.remove();
  }
}

/** Multiple physical clients share one Host, preserving World and session boundaries. */
export async function sharedLifecycleSubscriptions(
  connect: () => Promise<HostClientBase<SpatialWorldClient>>,
  record: DriverConnectOptions["record"],
) {
  const hosts = await Promise.all([connect(), connect(), connect()]);
  const [leftHost, rightHost, peerHost] = hosts;
  check(leftHost && rightHost && peerHost, "Three Host connections required");
  try {
    const leftWorld = await leftHost.createWorld({
      selectedSystems: selectSystems(RENDER, CONSTRAINTS, LIFECYCLE),
      symbolicId: "lifecycle-left",
    });
    const left = await leftHost.openWorld(leftWorld.reference);
    const rightWorld = await rightHost.createWorld({
      selectedSystems: selectSystems(RENDER, CONSTRAINTS, LIFECYCLE),
      symbolicId: "lifecycle-right",
    });
    const right = await rightHost.openWorld(rightWorld.reference);
    const peer = await peerHost.openWorld(
      await peerHost.resolveWorld("lifecycle-left"),
    );
    const leftEvents: LifecycleWatchEvent[] = [];
    const rightEvents: LifecycleWatchEvent[] = [];
    const peerEvents: LifecycleWatchEvent[] = [];
    const id = aliasId(
      successfulBatch(await left.batch([createEntity(1, "left-observed")])),
      1,
    );
    const rightId = aliasId(
      successfulBatch(await right.batch([createEntity(1, "right-observed")])),
      1,
    );
    await left.watchLifecycle([target(left, id)], (event) =>
      leftEvents.push(event),
    );
    const rightSubscription = await right.watchLifecycle(
      [target(right, rightId)],
      (event) => rightEvents.push(event),
    );
    const peerSubscription = await peer.watchLifecycle(
      [target(peer, id)],
      (event) => peerEvents.push(event),
    );
    successfulBatch(await left.batch([insert(left, id)]));
    await Promise.all([barrier(left), barrier(right), barrier(peer)]);
    check(
      changes(leftEvents).length === 1 && changes(peerEvents).length === 1,
      "Subscribers attached to one World observe its committed insertion",
    );
    check(
      rightEvents.length === 0,
      "A subscription in another World observes no creation",
    );
    check(
      changes(leftEvents)[0]!.sequence === changes(peerEvents)[0]!.sequence,
      "Shared World sessions observe the same lifecycle sequence",
    );
    check(
      peerEvents[0]!.member.output !== leftEvents[0]!.member.output,
      "Sessions shared a watch output",
    );
    await leftHost.close();
    successfulBatch(await peer.batch([insert(peer, id, 2)]));
    successfulBatch(await right.batch([insert(right, rightId)]));
    await Promise.all([barrier(right), barrier(peer)]);
    check(
      leftEvents.length === 1,
      "Disconnect releases the old session's publication",
    );
    check(
      changes(peerEvents).length === 2 && changes(rightEvents).length === 1,
      "A peer disconnect preserves surviving subscriptions and other Worlds",
    );
    await record("lifecycle.shared-sessions", {
      leftEvents,
      rightEvents,
      peerEvents,
    });
    await Promise.all([rightSubscription.remove(), peerSubscription.remove()]);
    await rightHost.destroyWorld(rightWorld.reference);
    await peerHost.destroyWorld(leftWorld.reference);
    return {
      left: leftEvents.length,
      peer: peerEvents.length,
      right: rightEvents.length,
    };
  } finally {
    await Promise.all(hosts.map((host) => host.close()));
  }
}
