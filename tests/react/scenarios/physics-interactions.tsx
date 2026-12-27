import { useLayoutEffect } from "react";
import {
  clientAssetSource,
  type AssetWorldClient,
  type PhysicsCollisionBatch,
  type PhysicsWorldClient,
  type PhysicsVector,
} from "@ipp/client";
import {
  Entity,
  Transform,
  MeshInstance,
  UnlitMaterial,
  PhysicsCollider,
  PhysicsRigidBody,
  PhysicsSoftBody,
  PhysicsSoftSkin,
  PhysicsCharacterController,
  PhysicsVehicleController,
  PhysicsPoseController,
  useField,
  usePhysicsCollisions,
  usePhysicsContactForces,
  usePhysicsQuery,
  type ReactWorldRoot,
} from "@ipp/react";
import {
  RootPresentation,
  capturedImage,
} from "../../harness/page/presentation.js";
import { rgbaDataUrl } from "../../harness/page/images.js";
import { findEntity } from "../support/react-runtime.js";

const vertices = [
  [-0.8, 1.2, 0],
  [0.8, 1.2, 0],
  [-0.7, 0.85, 0],
] as const;
const wheels = [-0.3, 0.3].flatMap((x) =>
  [-0.4, 0.4].map((z) => ({
    connection: [x, 0, z] as PhysicsVector,
    suspension: 0.4,
    radius: 0.2,
    drive: true,
    steer: z > 0,
  })),
);

export interface PhysicsMeshCodec {
  encodeSkinnedMesh(mesh: {
    positions: readonly PhysicsVector[];
    joints: readonly (readonly [number, number, number, number])[];
    weights: readonly (readonly [number, number, number, number])[];
    indices: readonly number[];
  }): Uint8Array<ArrayBuffer>;
}

export async function exercisePhysicsInteractions(
  client: PhysicsWorldClient & AssetWorldClient,
  root: ReactWorldRoot,
  view: RootPresentation,
  codec: PhysicsMeshCodec,
  save: (name: string, url: string) => Promise<void>,
) {
  const source = clientAssetSource(client.session, 1, "soft-triangle");
  const bytes = codec.encodeSkinnedMesh({
    positions: vertices,
    indices: [0, 2, 1],
    joints: [
      [0, 0, 0, 0],
      [1, 0, 0, 0],
      [2, 0, 0, 0],
    ],
    weights: [
      [1, 0, 0, 0],
      [1, 0, 0, 0],
      [1, 0, 0, 0],
    ],
  });
  await client.registerAsset(source, bytes.buffer);
  const batches: PhysicsCollisionBatch[] = [];
  const forces: import("@ipp/client").PhysicsContactForce[] = [];
  let query: ReturnType<typeof usePhysicsQuery> | undefined;
  let grounded = false,
    contacts = 0;
  function Observe() {
    const run = usePhysicsQuery();
    usePhysicsContactForces((b) => forces.push(...b.events));
    usePhysicsCollisions((batch) => batches.push(batch));
    const ground = useField("walker", "PhysicsCharacterController", "grounded");
    const wheels = useField("car", "PhysicsVehicleController", "contacts");
    useLayoutEffect(() => {
      query = run;
      grounded = ground.value === true;
      contacts = Number(wheels.value ?? 0);
    });
    return null;
  }
  const scene = (release: boolean, drive: number) => (
    <>
      <Observe />
      <Entity id="ground">
        <Transform y={-1.5} />
        <PhysicsRigidBody kind="fixed" />
        <PhysicsCollider shape={{ kind: "cuboid", half: [20, 0.5, 20] }} />
      </Entity>
      <Entity id="gate">
        <Transform x={3} y={1} />
        <PhysicsRigidBody kind="fixed" />
        <PhysicsCollider
          sensor
          events
          shape={{ kind: "cuboid", half: [0.5, 0.1, 0.5] }}
        />
      </Entity>
      <Entity id="probe">
        <Transform x={3} y={2} />
        <PhysicsRigidBody kind={release ? "dynamic" : "fixed"} />
        <PhysicsCollider
          events
          contactForceThreshold={0.001}
          shape={{ kind: "ball", radius: 0.2 }}
        />
      </Entity>
      <Entity id="walker">
        <Transform x={-4} y={0} />
        <PhysicsRigidBody kind="kinematicPosition" />
        <PhysicsCollider shape={{ kind: "ball", radius: 0.2 }} />
        <PhysicsCharacterController velocity={[drive, -2, 0]} />
      </Entity>
      <Entity id="car">
        <Transform x={6} y={0} />
        <PhysicsRigidBody />
        <PhysicsCollider shape={{ kind: "cuboid", half: [0.4, 0.15, 0.5] }} />
        <PhysicsVehicleController wheels={wheels} engineForce={drive} />
      </Entity>
      <Entity id="servo">
        <Transform x={-8} />
        <PhysicsRigidBody gravityScale={0} />
        <PhysicsCollider shape={{ kind: "ball", radius: 0.2 }} />
        <PhysicsPoseController position={[-7, 0, 0]} />
      </Entity>
      <Entity id="fabric">
        <PhysicsSoftBody
          lattice={{
            vertices,
            edges: [
              [0, 1],
              [1, 2],
            ],
            pinned: release ? [0, 1] : [0, 1, 2],
          }}
        />
      </Entity>
      <Entity id="skin">
        <Transform />
        <MeshInstance source={source.source} />
        <PhysicsSoftSkin body="fabric" />
        <UnlitMaterial r={0} g={1} b={0} />
      </Entity>
    </>
  );
  async function greenBounds(
    label: string,
    accept: (height: number) => boolean,
  ) {
    const deadline = Date.now() + 8000;
    let last = "";
    do {
      const frame = await view.capture(),
        image = capturedImage(frame),
        pixels = new Uint8Array(frame.pixels);
      let min = Infinity,
        max = -Infinity,
        minX = Infinity,
        maxX = -Infinity,
        count = 0;
      for (let i = 0; i < pixels.length; i += 4) {
        if (pixels[i + 1]! > 150 && pixels[i]! < 60 && pixels[i + 2]! < 60) {
          const y = Math.floor(i / 4 / image.width),
            x = (i / 4) % image.width;
          min = Math.min(min, y);
          max = Math.max(max, y);
          minX = Math.min(minX, x);
          maxX = Math.max(maxX, x);
          count++;
        }
      }
      last = JSON.stringify({ min, max, count });
      if (count > 50 && accept(max - min)) {
        await save(label, rgbaDataUrl(image));
        return { min, max, minX, maxX, count };
      }
    } while (Date.now() < deadline);
    throw new Error(label + " missing expected green mesh: " + last);
  }
  try {
    if (!client.manifest?.operations.includes("physics"))
      throw new Error("Selected World did not advertise physics");
    await root.render(scene(false, 0));
    const initial = await greenBounds("soft-rest", () => true);
    await root.render(scene(true, 1));
    const deformed = await greenBounds(
      "soft-deformed",
      (height) => height > initial.max - initial.min + 12,
    );
    const anchored = Math.min(
      Math.abs(initial.min - deformed.min),
      Math.abs(initial.max - deformed.max),
    );
    if (
      anchored > 1 ||
      Math.abs(initial.minX - deformed.minX) > 2 ||
      Math.abs(initial.maxX - deformed.maxX) > 2
    )
      throw new Error(
        "Pinned edge moved: " + JSON.stringify({ initial, deformed }),
      );
    const state = await client.inspect();
    const id = (name: string) => findEntity(state, name)!.id;
    const gate = id("gate"),
      probe = id("probe"),
      floor = id("ground");
    const run = query;
    if (!run)
      throw new Error(
        "React did not bind the receiving World's physics queries",
      );
    const [batch, other] = await Promise.all([
      run([
        {
          op: {
            kind: "ray",
            origin: [12, 2, 0],
            direction: [0, -2, 0],
            distance: 6,
          },
        },
        { op: { kind: "project", point: [12, 0, 0], distance: 2 } },
        {
          op: {
            kind: "sweep",
            shape: { kind: "ball", radius: 0.2 },
            position: [12, 2, 0],
            direction: [0, -1, 0],
            distance: 6,
          },
        },
        {
          op: {
            kind: "overlap",
            shape: { kind: "ball", radius: 0.1 },
            position: [3, 1, 0],
          },
        },
        {
          op: {
            kind: "overlap",
            shape: { kind: "ball", radius: 0.1 },
            position: [3, 1, 0],
          },
          excludeSensors: true,
        },
      ]),
      run([
        {
          op: {
            kind: "ray",
            origin: [40, 2, 0],
            direction: [0, 1, 0],
            distance: 5,
          },
        },
      ]),
    ]);
    const angular = await run([
      {
        op: {
          kind: "nonlinearSweep",
          shape: { kind: "cuboid", half: [1.5, 0.05, 0.05] },
          position: [12, 0, 0],
          linearVelocity: [0, 0, 0],
          angularVelocity: [0, 0, Math.PI / 2],
          endTime: 1,
        },
      },
    ]);
    const impact = angular.results[0]?.[0];
    if (
      impact?.collider !== floor ||
      impact.distance !== 0 ||
      impact.timeOfImpact == null ||
      Math.abs(impact.timeOfImpact - 0.443) > 0.04
    )
      throw new Error(
        "Incorrect time of impact for pure rotation: " + impact?.timeOfImpact,
      );
    const [bad, good] = await Promise.allSettled([
      run([
        {
          op: {
            kind: "ray",
            origin: [12, 2, 0],
            direction: [0, 0, 0],
            distance: 5,
          },
        },
      ]),
      run([{ op: { kind: "project", point: [12, 0, 0], distance: 2 } }]),
    ]);
    if (
      bad.status !== "rejected" ||
      good.status !== "fulfilled" ||
      good.value.results[0]?.[0]?.collider !== floor
    )
      throw new Error(
        "Invalid query did not fail independently of the concurrent projection",
      );
    const [ray, point, sweep, overlap, filtered] = batch.results;
    if (
      batch.tick <= 0n ||
      ray?.[0]?.collider !== floor ||
      Math.abs(ray[0].distance - 3) > 0.01 ||
      ray[0].normal?.[1] !== 1 ||
      point?.[0]?.collider !== floor ||
      Math.abs(point[0].distance - 1) > 0.01 ||
      sweep?.[0]?.collider !== floor ||
      Math.abs(sweep[0].distance - 2.8) > 0.02 ||
      !overlap?.some((hit) => hit.collider === gate) ||
      filtered?.some((hit) => hit.collider === gate) ||
      other.results[0]?.length !== 0
    )
      throw new Error(
        "Unexpected results from concurrent physics query batches: " +
          JSON.stringify(batch, (_, v) =>
            typeof v === "bigint" ? String(v) : v,
          ),
      );
    let walker = -4,
      servo = -8,
      car = 0;
    const deadline = Date.now() + 8000;
    const pair = (b: bigint) =>
      batches
        .flatMap((batch) => batch.events)
        .filter((e) => e.colliders.includes(probe) && e.colliders.includes(b));
    do {
      await client.waitForFrame();
      const state = await client.inspect();
      const transform = (name: string) =>
        findEntity(state, name)!.components.find(
          (c) => c.component === client.components.Transform!.id,
        )!.fields;
      walker = Number(transform("walker").x);
      servo = Number(transform("servo").x);
      car = Number(transform("car").z);
      if (
        grounded &&
        contacts > 0 &&
        walker > -3.8 &&
        Math.abs(servo + 7) < 0.05 &&
        Math.abs(car) > 0.02 &&
        pair(floor).some((e) => e.kind === "started" && !e.sensor) &&
        pair(gate).some((e) => e.kind === "stopped")
      )
        break;
    } while (Date.now() < deadline);
    if (
      !grounded ||
      contacts < 1 ||
      walker <= -3.8 ||
      Math.abs(servo + 7) >= 0.05 ||
      Math.abs(car) <= 0.02 ||
      !pair(floor).some((e) => e.kind === "started" && !e.sensor) ||
      pair(gate)
        .map((e) => e.kind)
        .join(",") !== "started,stopped" ||
      pair(gate).some((e) => !e.sensor)
    )
      throw new Error(
        "Physics interactions failed: " +
          JSON.stringify({
            grounded,
            contacts,
            walker,
            servo,
            car,
            gate: pair(gate).map((e) => e.kind),
            floor: pair(floor).map((e) => e.kind),
          }),
      );
    const impactForce = forces.find(
      (e) =>
        e.colliders.includes(probe) &&
        e.colliders.includes(floor) &&
        e.totalMagnitude > 0.001 &&
        e.strongestMagnitude > 0 &&
        Math.abs(e.strongestDirection[1]) > 0.99 &&
        Math.abs(e.totalForce[1]) > 0.001,
    );
    if (!impactForce)
      throw new Error(
        "No vertical contact-force event from probe landing on ground",
      );
    await root.render(scene(true, 0));
    const stopped = Number(
      findEntity(await client.inspect(), "walker")!.components.find(
        (c) => c.component === client.components.Transform!.id,
      )!.fields.x,
    );
    for (let i = 0; i < 5; i++) await client.waitForFrame();
    const final = Number(
      findEntity(await client.inspect(), "walker")!.components.find(
        (c) => c.component === client.components.Transform!.id,
      )!.fields.x,
    );
    if (Math.abs(final - stopped) > 0.01)
      throw new Error("Character retained the old movement intent");
    return {
      initial,
      deformed,
      grounded,
      contacts,
      walker,
      car,
      servo,
      contactForce: impactForce.totalMagnitude,
      angularImpactTime: impact.timeOfImpact,
      queryTick: String(batch.tick),
      sensorEdges: pair(gate).map((e) => e.kind),
    };
  } finally {
    try {
      await root.clear();
      const empty = await client.queryPhysics([
        {
          op: {
            kind: "overlap",
            position: [0, 0, 0],
            shape: { kind: "ball", radius: 30 },
          },
        },
      ]);
      if (empty.results[0]?.length !== 0)
        throw new Error("Cleared scene retained physics colliders");
    } finally {
      await client.releaseAsset(source);
    }
  }
}
