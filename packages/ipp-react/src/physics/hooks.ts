import { useCallback, useLayoutEffect, useRef } from "react";
import type {
  PhysicsCollisionBatch,
  PhysicsContactForceBatch,
  PhysicsCallbackBatch,
  PhysicsSceneQuery,
  PhysicsSoftEdit,
  PhysicsTopologyBatch,
} from "@ipp/client";
import type { ReactWorldClient } from "../reconciler/world-client.js";
import { useWorld } from "../scope/world.js";

/** Ordered one-shot operations. Target 0n identifies the World for World settings. */
export function usePhysicsAction() {
  const { client } = useWorld();
  return useCallback(
    (target: bigint, edit: import("@ipp/client").PhysicsEdit) => {
      if (!client.applyPhysics)
        throw new Error("World does not support physics actions");
      return client.applyPhysics(target, edit);
    },
    [client],
  );
}

/** Replace settings in this World. An empty declaration restores solver defaults. */
export function usePhysicsWorldSettings() {
  const apply = usePhysicsAction();
  return useCallback(
    (settings: import("@ipp/client").PhysicsWorldSettings) =>
      apply(0n, { kind: "world", settings }),
    [apply],
  );
}

/** Correlated, heterogeneous observations from a single completed frame. */
export function usePhysicsRead() {
  const { client } = useWorld();
  return useCallback(
    <const Q extends readonly import("@ipp/client").PhysicsRead[]>(
      requests: Q,
    ) => {
      if (!client.readPhysics)
        throw new Error("World does not support physics observations");
      return client.readPhysics(requests);
    },
    [client],
  );
}

/** Each batch samples one completed frame, independently of other pending requests. */
export function usePhysicsQuery() {
  const { client } = useWorld();
  return useCallback(
    async (queries: readonly PhysicsSceneQuery[]) => {
      if (!client.queryPhysics)
        throw new Error("This World client does not support physics queries");
      return client.queryPhysics(queries);
    },
    [client],
  );
}

/** Await the edit's own revision, even when several edits complete on the same tick. */
export function usePhysicsSoftEdit() {
  const { client } = useWorld();
  return useCallback(
    async (body: bigint, edit: PhysicsSoftEdit) => {
      if (!client.editPhysicsSoftBody)
        throw new Error("This World client does not support soft body edits");
      return client.editPhysicsSoftBody(body, edit);
    },
    [client],
  );
}

function usePhysicsListener<T>(
  client: ReactWorldClient,
  subscribe: ((callback: (batch: T) => void) => () => void) | undefined,
  listener: (batch: T) => void,
) {
  const current = useRef(listener);
  useLayoutEffect(() => {
    current.current = listener;
  }, [listener]);
  useLayoutEffect(() => {
    if (!subscribe)
      throw new Error(
        "This World client does not support the requested physics events",
      );
    return subscribe.call(client, (batch) => current.current(batch));
  }, [client, subscribe]);
}

/** Receive each start and stop while mounted, including multiple transitions in one frame. */
export function usePhysicsCollisions(
  listener: (batch: PhysicsCollisionBatch) => void,
) {
  const { client } = useWorld();
  usePhysicsListener(client, client.onPhysicsCollisions, listener);
}

/** Receive force samples from opted-in colliders without a React render per substep. */
export function usePhysicsContactForces(
  listener: (batch: PhysicsContactForceBatch) => void,
) {
  const { client } = useWorld();
  usePhysicsListener(client, client.onPhysicsContactForces, listener);
}

/** Observe automatic fractures, ordered cuts and explicit solver-mesh refinement. */
export function usePhysicsTopology(
  listener: (batch: PhysicsTopologyBatch) => void,
) {
  const { client } = useWorld();
  usePhysicsListener(client, client.onPhysicsTopology, listener);
}

/** Receive the fracture events in each topology page. */
export function usePhysicsTears(
  listener: (batch: PhysicsTopologyBatch) => void,
) {
  usePhysicsTopology(({ tick, events }) => {
    const tears = events.filter((e) => e.kind === "torn");
    if (tears.length) listener({ tick, events: tears });
  });
}

/** Observe completed samples. Native hooks decide the current step before this callback runs. */
export function usePhysicsCallbacks(
  listener: (batch: PhysicsCallbackBatch) => void,
) {
  const { client } = useWorld();
  usePhysicsListener(client, client.onPhysicsCallbacks, listener);
}
