import { exercisePhysicsCatalog } from "./physics-catalog.js";
import { createElement as h, Fragment } from "react";
import {
  createRoot,
  Entity,
  Transform,
  PhysicsRigidBody,
  PhysicsCollider,
  PhysicsJoint,
  PhysicsSoftBody,
  PhysicsParticlePoint,
} from "@ipp/react";
import type { Client, Inspection } from "@ipp/client";
import { findEntity } from "../support/react-runtime.js";

/** The same authored scene runs against the real native and worker Hosts. */
export async function exercisePhysics(client: Client): Promise<string[]> {
  const root = createRoot(client);
  const body = (
    id: string,
    position: readonly [number, number, number],
    fixed = false,
  ) =>
    h(
      Entity,
      { id, key: id },
      h(Transform, { position }),
      h(PhysicsRigidBody, { kind: fixed ? "fixed" : "dynamic" }),
    );
  const scene = (joint: boolean) =>
    h(
      Fragment,
      null,
      body("floor", [0, -0.5, 0], true),
      h(
        Entity,
        { id: "floor-shape" },
        h(PhysicsCollider, {
          body: "floor",
          shape: { kind: "cuboid", half: [5, 0.5, 5] },
        }),
      ),
      h(
        Entity,
        { id: "ball" },
        h(Transform, { position: [0, 2, 0] }),
        h(PhysicsRigidBody, {}),
        h(PhysicsCollider, { shape: { kind: "ball", radius: 0.25 } }),
      ),
      body("anchor", [3, 2, 0], true),
      h(
        Entity,
        { id: "pendulum" },
        h(Transform, { position: [3, 2, 0] }),
        h(PhysicsRigidBody, {}),
        h(PhysicsCollider, { shape: { kind: "ball", radius: 0.25 } }),
      ),
      joint &&
        h(
          Entity,
          { id: "hinge" },
          h(PhysicsJoint, {
            body1: "anchor",
            body2: "pendulum",
            joint: { kind: "hinge" },
          }),
        ),
      h(
        Entity,
        { id: "rope" },
        h(PhysicsSoftBody, {
          lattice: {
            vertices: [
              [-3, 3, 0],
              [-2.5, 3, 0],
              [-2, 3, 0],
            ],
            edges: [
              [0, 1],
              [1, 2],
            ],
            pinned: [0],
          },
        }),
      ),
      h(
        Entity,
        { id: "tip" },
        h(PhysicsParticlePoint, { body: "rope", particle: 2 }),
      ),
      h(
        Entity,
        { id: "pin" },
        h(PhysicsParticlePoint, { body: "rope", particle: 0 }),
      ),
    );
  const y = (state: Inspection, id: string) => {
    const field = findEntity(state, id)?.components.find(
      (c) => c.component === client.components.Transform!.id,
    )?.fields.y;
    if (typeof field !== "number")
      throw new Error("Missing physics Transform: " + id);
    return field;
  };
  const wait = async (check: (state: Inspection) => boolean) => {
    const deadline = Date.now() + 8000;
    do {
      await client.waitForFrame();
      const state = await client.inspect();
      if (check(state)) return state;
    } while (Date.now() < deadline);
    throw new Error("Physics scene did not reach its expected pose");
  };
  try {
    await root.render(scene(true));
    const state = await wait(
      (s) => Math.abs(y(s, "ball") - 0.25) < 0.025 && y(s, "tip") < 2.7,
    );
    if (
      Math.abs(y(state, "pendulum") - 2) > 0.02 ||
      Math.abs(y(state, "pin") - 3) > 0.001
    )
      throw new Error("A joint anchor or pinned soft particle moved");
    await root.render(scene(false));
    await wait((s) => Math.abs(y(s, "pendulum") - 0.25) < 0.025);
    await root.clear();
    if (findEntity(await client.inspect(), "ball"))
      throw new Error("Physics declaration survived clear");
    await exercisePhysicsCatalog(client);
    return [
      "sphere rested on referenced floor",
      "hinge held then released",
      "pinned soft lattice deformed",
      "clear removed declarations",
    ];
  } finally {
    await root.unmount();
  }
}
