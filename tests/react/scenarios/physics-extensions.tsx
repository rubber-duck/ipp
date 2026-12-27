import { useLayoutEffect } from "react";
import type { PhysicsWorldClient, PhysicsCallbackSample } from "@ipp/client";
import {
  Entity,
  Transform,
  PhysicsCollider,
  PhysicsRigidBody,
  PhysicsSoftBody,
  PhysicsParticlePoint,
  MeshInstance,
  UnlitMaterial,
  usePhysicsCallbacks,
  usePhysicsSoftEdit,
  usePhysicsQuery,
  useField,
  taperedPrism,
  contactRules,
  type ReactWorldRoot,
} from "@ipp/react";
import {
  capturedImage,
  type RootPresentation,
} from "../../harness/page/presentation.js";
import { rgbaDataUrl } from "../../harness/page/images.js";
import { findEntity } from "../support/react-runtime.js";

const prism = taperedPrism({
  profile: [
    [-0.5, -0.5],
    [0.5, -0.5],
    [0.5, 0.5],
    [-0.5, 0.5],
  ],
  height: 0.8,
  topScale: 0.4,
  topOffset: [0.15, 0],
});

export async function exercisePhysicsExtensions(
  client: PhysicsWorldClient,
  root: ReactWorldRoot,
  view: RootPresentation,
  save: (name: string, url: string) => Promise<void>,
) {
  let edit: ReturnType<typeof usePhysicsSoftEdit> | undefined,
    query: ReturnType<typeof usePhysicsQuery> | undefined;
  let permanent = 0,
    cellPermanent = 0;
  const samples: PhysicsCallbackSample[] = [];
  function Observe() {
    const submit = usePhysicsSoftEdit(),
      run = usePhysicsQuery(),
      strain = useField("wire", "PhysicsSoftBody", "edge_set"),
      cellStrain = useField("clay", "PhysicsSoftBody", "cell_set");
    usePhysicsCallbacks((batch) => {
      if (batch.tick <= 0n) throw new Error("Missing completed tick");
      samples.push(...batch.events);
    });
    useLayoutEffect(() => {
      edit = submit;
      query = run;
      permanent = Number(strain.value ?? 0);
      cellPermanent = Number(cellStrain.value ?? 0);
    });
    return null;
  }
  await root.render(
    <>
      <Observe />
      <Entity id="wire">
        <PhysicsSoftBody
          lattice={{
            vertices: [
              [-0.85, 0.9, 0],
              [-0.85, 0.425, 0],
              [-0.85, -0.05, 0],
            ],
            edges: [
              [0, 1],
              [1, 2],
            ],
            pinned: [0, 2],
            gravityScale: 0,
            plasticity: {
              edges: {
                yield: 0.01,
                creep: 60,
                max: 0.85,
                direction: "tension",
              },
            },
          }}
        />
      </Entity>
      <Entity id="clay">
        <PhysicsSoftBody
          lattice={{
            vertices: [
              [5, 0, 0],
              [6, 0, 0],
              [5, 0, 1],
              [5, 1, 0],
              [5.25, 0.25, 0.25],
            ],
            cells: [
              [4, 2, 1, 3],
              [0, 4, 1, 3],
              [0, 2, 4, 3],
              [0, 2, 1, 4],
            ],
            pinned: [0, 1, 2, 3],
            gravityScale: 0,
            elasticity: {
              model: "corotational",
              youngModulus: 500,
              poissonRatio: 0.3,
              dampingRatio: 0.5,
            },
            plasticity: { cells: { yield: 0.015, creep: 12, max: 0.5 } },
          }}
        />
      </Entity>
      <Entity id="wire-tip">
        <Transform />
        <PhysicsParticlePoint body="wire" particle={2} />
        <MeshInstance source="ipp://mesh/cube?width=0.18&height=0.18&length=0.18" />
        <UnlitMaterial r={0} g={0} b={1} />
      </Entity>
      <Entity id="prism">
        <Transform x={0.8} y={-1.2} />
        <PhysicsRigidBody kind="fixed" />
        <PhysicsCollider
          shape={prism}
          membership={2}
          callback={contactRules({ contact: "solve", friction: 0.625 })}
        />
      </Entity>
      <Entity id="ignored">
        <Transform x={0.95} y={0.4} />
        <PhysicsRigidBody kind="fixed" />
        <PhysicsCollider
          membership={8}
          shape={{ kind: "cuboid", half: [0.45, 0.08, 0.45] }}
          callback={contactRules({ contact: "ignore", otherMembership: 4 })}
        />
      </Entity>
      <Entity id="sensor">
        <Transform x={0.95} y={0.75} />
        <PhysicsRigidBody kind="fixed" />
        <PhysicsCollider
          sensor
          membership={16}
          shape={{ kind: "cuboid", half: [0.45, 0.05, 0.45] }}
          callback={contactRules({ intersection: false })}
        />
      </Entity>
      <Entity id="ball">
        <Transform x={0.95} y={1.35} />
        <PhysicsRigidBody />
        <PhysicsCollider
          membership={4}
          shape={{ kind: "ball", radius: 0.14 }}
          callback={contactRules({ stepSample: "height" })}
        />
        <MeshInstance source="ipp://mesh/sphere?radius=0.14" />
        <UnlitMaterial r={1} g={0} b={0} />
      </Entity>
    </>,
  );
  const initial = await client.inspect(),
    id = (name: string) => findEntity(initial, name)!.id,
    wire = id("wire"),
    ball = id("ball"),
    base = id("prism");
  if (!edit || !query) throw new Error("Physics extension hooks did not mount");
  const run = query,
    submit = edit;
  const [center, slope, miss, probe] = (
    await run([
      {
        op: {
          kind: "ray",
          origin: [0.95, 1.8, 0],
          direction: [0, -1, 0],
          distance: 5,
        },
        filter: 2,
      },
      {
        op: {
          kind: "ray",
          origin: [1.225, 1.8, 0],
          direction: [0, -1, 0],
          distance: 5,
        },
        filter: 2,
      },
      {
        op: {
          kind: "ray",
          origin: [1.4, 1.8, 0],
          direction: [0, -1, 0],
          distance: 5,
        },
        filter: 2,
      },
      {
        op: { kind: "overlap", position: [0.8, -1.25, 0], shape: prism },
        filter: 2,
      },
    ])
  ).results;
  if (
    center?.[0]?.collider !== base ||
    Math.abs(center[0].distance - 2.6) > 0.01 ||
    slope?.[0]?.collider !== base ||
    Math.abs(slope[0].distance - 3) > 0.02 ||
    miss?.length !== 0 ||
    !probe?.some((h) => h.collider === base)
  )
    throw new Error("Custom shape query did not follow the tapered surface");
  async function capture(label: string, expectedTip: number, landed: boolean) {
    const deadline = Date.now() + 8000;
    let last = "";
    do {
      const frame = await view.capture(),
        image = capturedImage(frame),
        data = new Uint8Array(frame.pixels);
      let blue = 0,
        blueSum = 0,
        red = 0,
        redSum = 0;
      for (let i = 0; i < data.length; i += 4) {
        const y = Math.floor(i / 4 / image.width);
        if (data[i + 2]! > 160 && data[i + 1]! < 60 && data[i]! < 60) {
          blue++;
          blueSum += y;
        }
        if (data[i]! > 160 && data[i + 1]! < 60 && data[i + 2]! < 60) {
          red++;
          redSum += y;
        }
      }
      const tipRow = blueSum / blue,
        ballRow = redSum / red;
      last = JSON.stringify({ tipRow, ballRow, permanent });
      if (
        blue >= 16 &&
        Math.abs(tipRow - expectedTip) < 4 &&
        (!landed || (red >= 15 && Math.abs(ballRow - 85) < 3))
      ) {
        await save(label, rgbaDataUrl(image));
        return { tipRow, ballRow };
      }
    } while (Date.now() < deadline);
    throw new Error(label + " did not reach expected pixels: " + last);
  }
  const rest = await capture("plastic-rest", 65, false);
  await submit(wire, {
    kind: "particlePin",
    particle: 2,
    target: [-0.85, -0.78, 0],
  });
  await submit(id("clay"), {
    kind: "particlePin",
    particle: 3,
    target: [5.6, 1, 0],
  });
  const deadline = Date.now() + 5000;
  while ((permanent < 0.6 || cellPermanent < 0.08) && Date.now() < deadline)
    await client.waitForFrame();
  if (!(cellPermanent >= 0.08 && Number.isFinite(cellPermanent)))
    throw new Error(
      "Tetrahedra did not acquire a permanent set: " + cellPermanent,
    );
  if (permanent < 0.6)
    throw new Error("Edge did not acquire permanent strain: " + permanent);
  const loaded = permanent,
    cellSet = cellPermanent;
  await submit(id("clay"), { kind: "setPlasticity", material: null });
  const cells = () =>
    client.readPhysics([
      { kind: "soft", target: id("clay"), elements: "cells", limit: 64 },
    ]);
  const parent = (await cells()).results[0];
  const refinement = await submit(id("clay"), {
    kind: "remesh",
    piece: 0,
    revision: parent.revision,
  });
  const child = (await cells()).results[0];
  if (
    child.revision !== refinement.revision ||
    child.total !== parent.total * 4 ||
    child.items.some((c) => {
      const parentId = Math.max(...c.vertices) - 5;
      return c.plasticStretch.some(
        (v, i) =>
          Math.abs(v - parent.items[parentId]!.plasticStretch[i]!) > 1e-5,
      );
    })
  )
    throw new Error("Refinement lost the tetrahedra’s plastic deformation");
  const obsolete = await submit(id("clay"), {
    kind: "particleState",
    local: { piece: 0, revision: parent.revision },
    particle: 5,
    damaged: true,
  }).then(
    () => false,
    () => true,
  );
  if (!obsolete)
    throw new Error("Particle edit accepted a superseded topology revision");
  const centroid = { piece: 0, revision: child.revision };
  await submit(id("clay"), {
    kind: "particleState",
    local: centroid,
    particle: 5,
    damaged: true,
  });
  const {
    results: [selected],
  } = await client.readPhysics([
    {
      kind: "soft",
      target: id("clay"),
      elements: "particles",
      offset: 5,
      limit: 1,
    },
  ]);
  if (!selected.items[0]?.damaged)
    throw new Error("Refined particle command missed its target");
  await submit(id("clay"), { kind: "resetPlasticity" });
  if (
    (await cells()).results[0].items.some((c) =>
      c.plasticStretch.some(
        (v, i) => Math.abs(v - (i % 4 === 0 ? 1 : 0)) > 1e-5,
      ),
    )
  )
    throw new Error("Refined cells did not reset");
  await submit(wire, { kind: "setPlasticity", material: null });
  await submit(wire, { kind: "particlePin", particle: 2, target: null });
  for (let i = 0; i < 12; i++) await client.waitForFrame();
  const released = await capture("plastic-unloaded", 88, true);
  if (permanent < 0.6 || released.tipRow - rest.tipRow < 18)
    throw new Error("Unloaded edge lost its permanent set");
  await submit(wire, { kind: "resetPlasticity" });
  const recovered = await capture("plastic-reset", 65, true);
  if (Math.abs(recovered.tipRow - rest.tipRow) > 3 || permanent > 0.0001)
    throw new Error("Reset did not recover the original length");
  const observed = (owner: string, phase: PhysicsCallbackSample["phase"]) =>
    samples.filter((e) => e.owner === id(owner) && e.phase === phase);
  if (
    !observed("ignored", "contact").some(
      (e) =>
        e.other === ball && e.phase === "contact" && e.decision === "ignore",
    ) ||
    !observed("sensor", "intersection").some(
      (e) => e.other === ball && e.phase === "intersection" && !e.allowed,
    ) ||
    !observed("prism", "modify").some(
      (e) => e.other === ball && e.phase === "modify" && e.value === 0.625,
    ) ||
    !observed("prism", "contact").some(
      (e) =>
        e.other === ball && e.phase === "contact" && e.decision === "solve",
    ) ||
    !observed("ball", "beforeStep").length ||
    !observed("ball", "afterStep").some(
      (e) => e.phase === "afterStep" && Math.abs(e.value + 0.66) < 0.03,
    )
  )
    throw new Error(
      "Incomplete runtime callback results: " +
        JSON.stringify(Array.from(new Set(samples.map((e) => e.phase)))),
    );
  return {
    loaded,
    rest,
    released,
    recovered,
    cellSet,
    parentCells: parent.total,
    refinedCells: child.total,
    refinedParticleDamaged: selected.items[0].damaged,
    slopeHit: slope[0].distance,
    callbackSamples: samples.length,
  };
}
