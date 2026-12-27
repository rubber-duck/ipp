import {
  Entity,
  Transform,
  PhysicsSoftBody,
  PhysicsSoftSurface,
  PhysicsParticlePoint,
  PhysicsRigidBody,
  UnlitMaterial,
  type ReactWorldRoot,
  type PhysicsVector,
} from "@ipp/react";
import type {
  PhysicsWorldClient,
  AssetWorldClient,
  WorldPersistenceHostClient,
} from "@ipp/client";
import type { HostedWorldClient } from "../../fixtures/commands.js";
import {
  RootPresentation,
  capturedImage,
} from "../../harness/page/presentation.js";
import { rgbaDataUrl } from "../../harness/page/images.js";
import { findEntity } from "../support/react-runtime.js";

const vertices: PhysicsVector[] = [1.15, 0.62, 0.09, -0.44, -0.97].flatMap(
  (y) =>
    [
      [-0.65, y, 0],
      [0.65, y, 0],
    ] as const,
);
const faces: [number, number, number][] = [];
for (let i = 0; i < 8; i += 2)
  faces.push([i, i + 2, i + 1], [i + 1, i + 2, i + 3]);
const edges: [number, number][] = [];
for (const [a, b, c] of faces)
  for (const [i, j] of [
    [a, b],
    [b, c],
    [c, a],
  ] as const) {
    if (!edges.some(([u, v]) => u === j && v === i)) edges.push([i, j]);
  }

/** Compare a saved, fractured surface at rest, then resume its nonzero velocity in the copy. */
export async function exercisePhysicsRestore(
  client: HostedWorldClient<AssetWorldClient & PhysicsWorldClient>,
  root: ReactWorldRoot,
  view: RootPresentation,
  save: (label: string, url: string) => Promise<void>,
) {
  await root.render(
    <>
      <Entity id="saved-cloth">
        <PhysicsSoftBody
          lattice={{
            vertices,
            edges,
            surface: faces,
            gravityScale: 0,
            pinned: [0, 1],
          }}
        />
      </Entity>
      <Entity id="saved-sheet-surface">
        <Transform />
        <PhysicsSoftSurface body="saved-cloth" />
        <UnlitMaterial r={0} g={1} b={0} />
      </Entity>
      <Entity id="saved-pin">
        <Transform x={-0.65} y={1.15} />
        <PhysicsRigidBody kind="fixed" />
      </Entity>
      <Entity id="saved-tip">
        <Transform />
        <PhysicsParticlePoint body="saved-cloth" particle={8} />
      </Entity>
      <Entity id="saved-clay">
        <PhysicsSoftBody
          lattice={{
            vertices: [
              [4, 0, 0],
              [5, 0, 0],
              [4, 0, 1],
              [4, 1, 0],
              [4.25, 0.25, 0.25],
            ],
            cells: [
              [4, 2, 1, 3],
              [0, 4, 1, 3],
              [0, 2, 4, 3],
              [0, 2, 1, 4],
            ],
            pinned: [0, 1, 2, 3],
            gravityScale: 0,
            fem: {
              model: "corotational",
              youngModulus: 500,
              poissonRatio: 0.3,
            },
            plasticity: { cells: { yield: 0.015, creep: 12, max: 0.5 } },
          }}
        />
      </Entity>
    </>,
  );
  const source = await client.inspect();
  const id = (name: string) => findEntity(source, name)!.id;
  const cloth = id("saved-cloth"),
    clay = id("saved-clay");
  await client.applyPhysics(clay, {
    kind: "particlePin",
    particle: 3,
    target: [4.6, 1, 0],
  });
  const sampleCells = (c: PhysicsWorldClient, e: bigint) =>
    c.readPhysics([{ kind: "soft", target: e, elements: "cells", limit: 64 }]);
  const flowed = async () =>
    (await sampleCells(client, clay)).results[0].items.some((c) =>
      c.plasticStretch.some(
        (v, i) => Math.abs(v - (i % 4 === 0 ? 1 : 0)) > 0.025,
      ),
    );
  const deadline = Date.now() + 5000;
  while (!(await flowed())) {
    if (Date.now() > deadline)
      throw new Error("FEM material never yielded before save");
    await client.waitForFrame();
  }
  await client.applyPhysics(clay, { kind: "setPlasticity", material: null });
  await client.applyPhysics(clay, { kind: "remesh", revision: 0 });
  await client.applyPhysics(clay, { kind: "softSettings", enabled: false });
  const cut = await client.applyPhysics(cloth, {
    kind: "cut",
    blade: [
      [-3, 0.2, -2],
      [3, 0.2, -2],
      [0, 0.2, 3],
    ],
  });
  if (cut.pieceCount !== 2) throw new Error("Fixture did not split");
  const topology = await client.applyPhysics(cloth, {
    kind: "remesh",
    piece: 0,
    revision: cut.revision,
  });
  for (const piece of [0, 1])
    await client.applyPhysics(cloth, {
      kind: "softSettings",
      piece,
      enabled: false,
    });
  await client.applyPhysics(cloth, {
    kind: "particleAttachment",
    particle: 0,
    body: id("saved-pin"),
  });
  const readSheet = (c: PhysicsWorldClient, e: bigint) =>
    c.readPhysics([
      { kind: "soft", target: e, piece: 0, elements: "particles", limit: 128 },
      { kind: "soft", target: e, piece: 1, elements: "particles", limit: 128 },
      { kind: "soft", target: e, piece: 0, elements: "faces", limit: 128 },
      { kind: "soft", target: e, piece: 1, elements: "faces", limit: 128 },
    ]);
  const original = (await readSheet(client, cloth)).results;
  const moving = original[0].items.some((p) => p.pinned) ? 1 : 0;
  for (const [particle, p] of original[moving].items.entries()) {
    await client.applyPhysics(cloth, {
      kind: "particleState",
      particle,
      local: { piece: moving, revision: topology.revision },
      position: [p.position[0], p.position[1] - 0.22, p.position[2]],
      velocity: [0.75, 0, 0],
    });
  }
  const expected = (await readSheet(client, cloth)).results;
  const material = (await sampleCells(client, clay)).results[0];
  if (
    material.total !== 16 ||
    expected[moving].items.every((p) => p.velocity[0] === 0)
  )
    throw new Error("Missing refined material or saved motion");
  async function capture(p: RootPresentation, name: string) {
    const frame = await p.capture(),
      image = capturedImage(frame);
    await save(name, rgbaDataUrl(image));
    return new Uint8Array(frame.pixels);
  }
  const before = await capture(view, "checkpoint-saved");
  const green = (pixels: Uint8Array, i: number) =>
    pixels[i + 1]! > 150 && pixels[i]! < 55 && pixels[i + 2]! < 55;
  const runs: number[] = [];
  let active = false;
  for (let y = 0; y < 128; y++) {
    const on = green(before, (y * 128 + 64) * 4);
    if (on && !active) runs.push(y);
    active = on;
  }
  if (runs.length !== 2)
    throw new Error("Saved framebuffer does not show two separated pieces");
  const host = client.host as WorldPersistenceHostClient<PhysicsWorldClient>;
  const bytes = await host.saveWorld(client.session);
  const graph = await host.loadWorld(bytes, {
    symbolicId: "physics-checkpoint-copy",
  });
  let copy: PhysicsWorldClient | undefined;
  const sourceWorld = view.output.world;
  try {
    copy = await host.openWorld(graph.root);
    const entities = await copy.inspect(),
      lookup = (s: string) => findEntity(entities, s)!.id;
    await view.select(lookup("physics-camera"), view.viewport, graph.root);
    const restoredCloth = lookup("saved-cloth"),
      restoredClay = lookup("saved-clay");
    const restored = (await readSheet(copy, restoredCloth)).results;
    if (
      JSON.stringify(restored) !== JSON.stringify(expected) ||
      JSON.stringify((await sampleCells(copy, restoredClay)).results[0]) !==
        JSON.stringify(material)
    )
      throw new Error(
        "Restored particle motion, topology or plastic tensor differs from the save",
      );
    const attachments = (
      await copy.readPhysics([
        {
          kind: "soft",
          target: restoredCloth,
          piece: 1 - moving,
          elements: "attachments",
        },
      ])
    ).results[0];
    if (!attachments.items.some((a) => a.body === lookup("saved-pin")))
      throw new Error(
        "Restored attachment did not resolve to the local rigid body",
      );
    const after = await capture(view, "checkpoint-restored");
    if (
      after.length !== before.length ||
      !before.every((v, i) => v === after[i])
    )
      throw new Error("Restored framebuffer differs from the saved frame");
    await copy.applyPhysics(restoredCloth, {
      kind: "softSettings",
      piece: moving,
      enabled: true,
    });
    let displacement = 0;
    const until = Date.now() + 4500;
    while (displacement < 0.2 && Date.now() < until) {
      await copy.waitForFrame();
      displacement =
        (await readSheet(copy, restoredCloth)).results[moving].items[0]!
          .position[0] - restored[moving].items[0]!.position[0];
    }
    const continued = await capture(view, "checkpoint-resumed");
    let changed = 0;
    for (let i = 0; i < continued.length; i += 4)
      if (green(continued, i) !== green(before, i)) changed++;
    if (displacement < 0.2 || changed < 60)
      throw new Error("Restored sheet did not move in the rendered frame");
    return {
      pieces: 2,
      cells: material.total,
      revision: topology.revision,
      identicalPixels: before.length / 4,
      displacement,
      changed,
    };
  } finally {
    try {
      await view.select(id("physics-camera"), view.viewport, sourceWorld);
      await copy?.close();
    } finally {
      await client.host.destroyWorld(graph.root);
    }
  }
}
