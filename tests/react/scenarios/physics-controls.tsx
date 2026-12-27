import { useLayoutEffect } from "react";
import {
  Entity,
  Transform,
  MeshInstance,
  UnlitMaterial,
  PhysicsRigidBody,
  PhysicsCollider,
  PhysicsJoint,
  PhysicsSoftBody,
  PhysicsCharacterController,
  PhysicsVehicleController,
  usePhysicsWorldSettings,
  usePhysicsAction,
  usePhysicsRead,
  usePhysicsQuery,
  type ReactWorldRoot,
} from "@ipp/react";
import type { PhysicsWorldClient } from "@ipp/client";
import { findEntity } from "../support/react-runtime.js";
import {
  capturedImage,
  type RootPresentation,
} from "../../harness/page/presentation.js";
import { rgbaDataUrl } from "../../harness/page/images.js";

/** Seven domains through correlated Host requests and the actual framebuffer. */
export async function exercisePhysicsControls(
  client: PhysicsWorldClient,
  root: ReactWorldRoot,
  view: RootPresentation,
  save: (name: string, url: string) => Promise<void>,
) {
  let controls:
    | {
        configure: ReturnType<typeof usePhysicsWorldSettings>;
        apply: ReturnType<typeof usePhysicsAction>;
        read: ReturnType<typeof usePhysicsRead>;
        query: ReturnType<typeof usePhysicsQuery>;
      }
    | undefined;
  function Observe() {
    const configure = usePhysicsWorldSettings();
    const apply = usePhysicsAction(),
      read = usePhysicsRead(),
      query = usePhysicsQuery();
    useLayoutEffect(() => {
      controls = { configure, apply, read, query };
    });
    return null;
  }
  await root.render(
    <>
      <Observe />
      <Entity id="sled">
        <Transform x={-1} />
        <PhysicsRigidBody
          gravityScale={0}
          options={{ lockedAxes: 62, canSleep: false }}
        />
        <PhysicsCollider
          shape={{ kind: "ball", radius: 0.15 }}
          options={{ mass: 2, frictionCombine: "max", solverFilter: 0 }}
          membership={4}
        />
        <MeshInstance source="ipp://mesh/sphere?radius=0.15" />
        <UnlitMaterial r={0} g={1} b={0} />
      </Entity>
      <Entity id="plate">
        <PhysicsCollider
          standalone
          position={[0, -0.75, 0]}
          membership={8}
          shape={{ kind: "cuboid", half: [2, 0.1, 1] }}
          options={{ contactSkin: 0.015 }}
        />
      </Entity>
      <Entity id="pilot">
        <Transform x={1} y={-0.45} />
        <PhysicsRigidBody kind="kinematicPosition" />
        <PhysicsCollider
          shape={{ kind: "ball", radius: 0.2 }}
          membership={16}
        />
        <PhysicsCharacterController
          velocity={[0, 0, 0]}
          options={{
            gravity: 8,
            reportHits: true,
            query: { filter: 8 },
            snapToGround: 0.2,
            autostep: { maxHeight: 0.1, minWidth: 0.1 },
          }}
        />
      </Entity>
      <Entity id="foot">
        <Transform x={1.65} y={-0.53} />
        <PhysicsRigidBody />
        <PhysicsCollider
          shape={{ kind: "ball", radius: 0.12 }}
          friction={0.75}
        />
      </Entity>
      <Entity id="bearing">
        <Transform x={5} />
        <PhysicsRigidBody kind="fixed" />
      </Entity>
      <Entity id="shaft">
        <Transform x={5} />
        <PhysicsRigidBody gravityScale={0} />
        <PhysicsCollider shape={{ kind: "cuboid", half: [0.15, 0.15, 0.15] }} />
      </Entity>
      <Entity id="hinge">
        <PhysicsJoint
          body1="bearing"
          body2="shaft"
          multibody
          joint={{ kind: "hinge", softness: { frequency: 25, damping: 1 } }}
        />
      </Entity>
      <Entity id="trailer">
        <Transform x={7} />
        <PhysicsRigidBody gravityScale={0} />
        <PhysicsCollider shape={{ kind: "cuboid", half: [0.2, 0.2, 0.2] }} />
        <PhysicsVehicleController
          options={{
            upAxis: 2,
            forwardAxis: 0,
            query: { excludeDynamic: true },
          }}
          wheels={[
            {
              connection: [0, -0.1, 0],
              radius: 0.1,
              suspension: 0.2,
              tuning: { stiffness: 31, frictionSlip: 1 },
            },
          ]}
        />
      </Entity>
      <Entity id="strand">
        <PhysicsSoftBody
          lattice={{
            vertices: [
              [4, 1, 0],
              [4, 0, 0],
              [4, -1, 0],
            ],
            edges: [
              [0, 1],
              [1, 2],
            ],
            masses: [1, 2, 3],
            gravityScale: 0,
            material: { edge: { frequency: 20, damping: 0.9 } },
          }}
        />
      </Entity>
    </>,
  );
  if (!controls) throw new Error("Physics control hooks did not mount");
  const { configure, apply, read, query } = controls;
  const snapshot = await client.inspect(),
    id = (name: string) => findEntity(snapshot, name)!.id;
  const sled = id("sled"),
    plate = id("plate"),
    strand = id("strand"),
    hinge = id("hinge");
  await configure({
    gravity: [0, -3, 0],
    solverIterations: 6,
    femIterations: 25,
  });
  async function marker(name: string) {
    const frame = await view.capture(),
      image = capturedImage(frame),
      data = new Uint8Array(frame.pixels);
    let sum = 0,
      count = 0;
    for (let p = 0; p < data.length; p += 4)
      if (data[p + 1]! > 170 && data[p]! < 60 && data[p + 2]! < 60) {
        count++;
        sum += (p / 4) % image.width;
      }
    if (count < 15) throw new Error("Missing rendered sled");
    await save(name, rgbaDataUrl(image));
    return sum / count;
  }
  const before = await marker("controls-before");
  const {
    results: [world, body, wheels, joint, particles, floor],
  } = await read([
    { kind: "world" },
    { kind: "body", target: sled },
    { kind: "wheels", target: id("trailer") },
    { kind: "joint", target: hinge },
    {
      kind: "soft",
      target: strand,
      elements: "particles",
      offset: 1,
      limit: 1,
    },
    { kind: "collider", target: plate },
  ]);
  if (
    floor.body !== null ||
    Math.abs(floor.position[1] + 0.75) > 0.0001 ||
    floor.membership !== 8 ||
    Math.abs(floor.contactSkin - 0.015) > 1e-6 ||
    world.gravity[1] !== -3 ||
    world.solverIterations !== 6 ||
    Math.abs(body.mass - 2) > 0.01 ||
    body.lockedAxes !== 62 ||
    wheels.wheels.length !== 1 ||
    wheels.upAxis !== 2 ||
    wheels.forwardAxis !== 0 ||
    !joint.multibody ||
    joint.dofs !== 1 ||
    particles.items[0]?.mass !== 2
  )
    throw new Error(
      "Authored physics controls did not reach Rapier: " +
        JSON.stringify({ world, body, wheels, joint, particles }),
    );
  const [hits, features] = (
    await query([
      {
        op: {
          kind: "rayAll",
          origin: [-1, 1, 0],
          direction: [0, -1, 0],
          distance: 3,
        },
        only: [sled, plate],
      },
      {
        op: { kind: "projectFeature", point: [0, -0.3, 0], distance: 2 },
        only: [plate],
      },
    ])
  ).results;
  if (
    hits?.[0]?.collider !== sled ||
    hits?.[1]?.collider !== plate ||
    features?.[0]?.feature?.kind !== "face"
  )
    throw new Error("Ordered all-hit ray or projection feature mismatch");
  const invalid = apply(sled, {
    kind: "load",
    mode: "torque",
    point: [0, 0, 0],
    value: [0, 1, 0],
  }).then(
    () => false,
    () => true,
  );
  const ack = await apply(sled, {
    kind: "load",
    mode: "impulse",
    point: [-1, 0, 0],
    value: [2, 0, 0],
  });
  if (!(await invalid) || ack.tick <= 0n)
    throw new Error("Independent action correlation failed");
  await apply(strand, {
    kind: "particleAttachment",
    particle: 0,
    body: id("bearing"),
  });
  await apply(strand, {
    kind: "particleLoad",
    particle: 2,
    value: [3, 0, 0],
    impulse: true,
  });
  const {
    results: [attachments, fk, ik],
  } = await read([
    { kind: "soft", target: strand, elements: "attachments" },
    { kind: "forwardKinematics", target: hinge },
    {
      kind: "inverseKinematics",
      target: hinge,
      position: [5, 0, 0],
      iterations: 10,
      movableLinks: [id("shaft")],
      linearTolerance: 0.001,
      angularTolerance: 0.001,
    },
  ]);
  if (
    attachments.total !== 1 ||
    attachments.items[0]?.body !== id("bearing") ||
    fk.position[0] !== 5 ||
    ik.length !== 1 ||
    !ik.every(Number.isFinite)
  )
    throw new Error("Attachment or articulation observation failed");
  const deadline = Date.now() + 6000;
  let distance = 0;
  let grounded = false;
  while (Date.now() < deadline) {
    const {
      results: [now, pilot],
    } = await read([
      { kind: "body", target: sled },
      { kind: "character", target: id("pilot") },
    ]);
    if (Math.abs(now.velocity[0] - 1) > 0.03)
      throw new Error(
        "Impulse did not produce expected momentum: " + JSON.stringify(now),
      );
    distance = now.position[0] - body.position[0];
    if (
      distance > 0.45 &&
      pilot.grounded &&
      pilot.hits.some((h) => h.collider === plate)
    ) {
      grounded = true;
      break;
    }
    await client.waitForFrame();
  }
  if (!grounded) throw new Error("Sled motion or character contact timed out");
  const {
    results: [pair],
  } = await read([{ kind: "contacts", target: id("foot"), other: plate }]);
  if (
    !pair.manifolds.some(
      (m) =>
        m.points.some((p) => p.impulse > 0) &&
        m.solver.length &&
        m.friction > 0,
    )
  )
    throw new Error("Missing solver contacts and impulses");
  await apply(hinge, { kind: "articulationDisplacement", values: [0.12] });
  const {
    results: [rotated],
  } = await read([{ kind: "forwardKinematics", target: hinge }]);
  if (Math.abs(rotated.rotation[0]) < 0.01)
    throw new Error("Articulation displacement was not applied");
  const after = await marker("controls-after");
  if (after - before < 9)
    throw new Error("Rendered sled did not move with its solver body");
  const target = id("pilot");
  const {
    results: [start],
  } = await read([{ kind: "body", target }]);
  await apply(target, { kind: "characterJump", speed: 2 });

  let rising = false;
  let landed = false;
  const jumpDeadline = Date.now() + 6000;
  while (Date.now() < jumpDeadline) {
    await client.waitForFrame();
    const {
      results: [pose, motion],
    } = await read([
      { kind: "body", target },
      { kind: "character", target },
    ]);
    const height = pose.position[1] - start.position[1];
    if (motion.jumping) {
      // v² + 2gh is constant even if a completed frame spans several steps.
      if (
        motion.grounded ||
        Math.abs(motion.verticalSpeed ** 2 + 16 * height - 4) > 0.04
      )
        throw new Error("Character left its fixed-step jump trajectory");
      if (!rising && motion.verticalSpeed > 0) {
        rising = true;
        await apply(target, { kind: "characterJump", speed: 4 });
      }
    } else if (
      rising &&
      motion.grounded &&
      Math.abs(height) < 0.01 &&
      motion.verticalSpeed === 0
    ) {
      landed = true;
      break;
    }
  }
  if (!landed) throw new Error("Expected one jump followed by ground contact");
  await configure({});
  return {
    before,
    after,
    distance,
    mass: body.mass,
    articulationRotation: rotated.rotation[0],
    contactImpulse: Math.max(
      ...pair.manifolds.flatMap((m) => m.points.map((p) => p.impulse)),
    ),
    hitCount: hits.length,
    attachmentCount: attachments.total,
    dofs: joint.dofs,
  };
}
