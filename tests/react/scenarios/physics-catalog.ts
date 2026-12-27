import { createElement as h, Fragment } from "react";
import {
  Entity,
  PhysicsRigidBody,
  PhysicsJoint,
  PhysicsCollider,
  createRoot,
  type PhysicsShape,
} from "@ipp/react";
import type { Client } from "@ipp/client";
import { findEntity } from "../support/react-runtime.js";

const vertices = [
  [0, 0, 0],
  [1, 0, 0],
  [0, 1, 0],
  [0, 0, 1],
] as const;
const triangle = {
  kind: "triangle",
  a: vertices[0],
  b: vertices[1],
  c: vertices[2],
} as const;
const shapes: readonly PhysicsShape[] = [
  { kind: "ball", radius: 1 },
  { kind: "cuboid", half: [1, 2, 3] },
  { kind: "capsule", a: vertices[0], b: vertices[1], radius: 1 },
  { kind: "segment", a: vertices[0], b: vertices[1] },
  triangle,
  { kind: "voxels", size: [1, 1, 1], cells: [[0, 0, 0]] },
  { kind: "trimesh", vertices, triangles: [[0, 1, 2]] },
  { kind: "polyline", vertices, segments: [[0, 1]] },
  { kind: "halfspace", normal: [0, 1, 0] },
  {
    kind: "heightfield",
    rows: 2,
    columns: 2,
    heights: [0, 1, 2, 3],
    scale: [1, 1, 1],
  },
  { kind: "compound", parts: [{ shape: triangle, position: [1, 2, 3] }] },
  { kind: "convex", vertices },
  { kind: "cylinder", half_height: 1, radius: 1 },
  { kind: "cone", half_height: 1, radius: 1 },
  { kind: "cuboid", half: [1, 1, 1], border: 0.1 },
  { ...triangle, border: 0.1 },
  { kind: "cylinder", half_height: 1, radius: 1, border: 0.1 },
  { kind: "cone", half_height: 1, radius: 1, border: 0.1 },
  { kind: "convex", vertices, border: 0.1 },
];

/** Verify the portable React vocabulary and target-generated fields, including both joint sets. */
export async function exercisePhysicsCatalog(client: Client) {
  const root = createRoot(client);
  const jointKinds = [
    "fixed",
    "hinge",
    "prismatic",
    "spherical",
    "rope",
    "spring",
    "generic",
  ] as const;
  try {
    await root.render(
      h(
        Fragment,
        null,
        h(
          Entity,
          { id: "catalog-body" },
          h(PhysicsRigidBody, { kind: "fixed" }),
        ),
        ...shapes.map((shape, i) =>
          h(
            Entity,
            { key: "shape-" + i, id: "shape-" + i },
            h(PhysicsCollider, { body: "catalog-body", shape }),
          ),
        ),
        ...jointKinds.map((kind) =>
          h(
            Fragment,
            { key: kind },
            h(
              Entity,
              { id: "link-" + kind },
              h(PhysicsRigidBody, { gravityScale: 0 }),
              h(PhysicsCollider, {
                shape: { kind: "ball", radius: 0.1 },
                filter: 0,
              }),
            ),
            h(
              Entity,
              { id: "joint-" + kind },
              h(PhysicsJoint, {
                body1: "catalog-body",
                body2: "link-" + kind,
                multibody: kind === "hinge",
                joint:
                  kind === "rope"
                    ? { kind, maxLength: 2 }
                    : kind === "spring"
                      ? { kind, restLength: 1, stiffness: 1, damping: 0.1 }
                      : kind === "generic"
                        ? {
                            kind,
                            locked: 0,
                            motors: [
                              {
                                axis: 0,
                                position: 1,
                                velocity: 0,
                                stiffness: 2,
                                damping: 0.1,
                                max_force: 5,
                              },
                            ],
                            limits: [{ axis: 0, min: -1, max: 2 }],
                          }
                        : { kind },
              }),
            ),
          ),
        ),
      ),
    );
    const state = await client.inspect();
    for (const [i, shape] of shapes.entries()) {
      const d = findEntity(state, "shape-" + i)?.components.find(
        (c) => c.component === client.components.PhysicsCollider!.id,
      );
      if (d?.fields.shape !== JSON.stringify(shape))
        throw new Error("Missing geometry declaration: " + shape.kind);
    }
    for (const kind of jointKinds) {
      const d = findEntity(state, "joint-" + kind)?.components.find(
        (c) => c.component === client.components.PhysicsJoint!.id,
      );
      if (!d || d.fields.multibody !== (kind === "hinge"))
        throw new Error("Missing joint: " + kind);
    }
  } finally {
    await root.clear();
    await root.unmount();
  }
}
