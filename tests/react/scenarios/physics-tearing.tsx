import { useLayoutEffect } from "react";
import type {
  PhysicsWorldClient,
  PhysicsTopologyBatch,
  PhysicsVector,
} from "@ipp/client";
import {
  Entity,
  Transform,
  PhysicsParticlePoint,
  PhysicsSoftBody,
  PhysicsSoftSurface,
  UnlitMaterial,
  usePhysicsSoftEdit,
  usePhysicsTopology,
  type ReactWorldRoot,
} from "@ipp/react";
import {
  capturedImage,
  type RootPresentation,
} from "../../harness/page/presentation.js";
import { rgbaDataUrl } from "../../harness/page/images.js";
import { findEntity } from "../support/react-runtime.js";

// A vertical sheet hangs from two fixed corners. A horizontal cut frees its lower half.
const vertices: PhysicsVector[] = [1.4, 0.8, 0.2, -0.4, -1].flatMap(
  (y) =>
    [
      [-0.7, y, 0],
      [0.7, y, 0],
    ] as const,
);
const surface: [number, number, number][] = [];
for (let i = 0; i < 8; i += 2)
  surface.push([i, i + 2, i + 1], [i + 1, i + 2, i + 3]);
const edges: [number, number][] = [];
for (const [a, b, c] of surface)
  for (const [i, j] of [
    [a, b],
    [b, c],
    [c, a],
  ] as const) {
    if (!edges.some(([u, v]) => u === j && v === i)) edges.push([i, j]);
  }

export async function exercisePhysicsTopologyEventing(
  client: PhysicsWorldClient,
  root: ReactWorldRoot,
  view: RootPresentation,
  save: (label: string, url: string) => Promise<void>,
) {
  const tears: PhysicsTopologyBatch[] = [];
  let edit: ReturnType<typeof usePhysicsSoftEdit> | undefined;
  function Observe() {
    const submit = usePhysicsSoftEdit();
    usePhysicsTopology((batch) => tears.push(batch));
    useLayoutEffect(() => {
      edit = submit;
    }, [submit]);
    return null;
  }
  await root.render(
    <>
      <Observe />
      <Entity id="sheet">
        <PhysicsSoftBody
          lattice={{ vertices, surface, edges, pinned: [0, 1] }}
        />
      </Entity>
      <Entity id="sheet-surface">
        <Transform />
        <PhysicsSoftSurface body="sheet" />
        <UnlitMaterial r={0} g={1} b={0} />
      </Entity>
      <Entity id="fem">
        <PhysicsSoftBody
          lattice={{
            vertices: [
              [5, 1, 0],
              [6, 1, 0],
              [5, 1, 1],
              [5, 0, 0],
            ],
            cells: [[0, 1, 2, 3]],
            pinned: [0, 1, 2],
            fem: {
              model: "neoHookean",
              youngModulus: 1000,
              poissonRatio: 0.3,
              dampingRatio: 0.2,
            },
          }}
        />
      </Entity>
      <Entity id="fem-tip">
        <Transform />
        <PhysicsParticlePoint body="fem" particle={3} />
      </Entity>
    </>,
  );
  const state = await client.inspect(),
    body = findEntity(state, "sheet")!.id;
  async function capture(split: boolean) {
    const deadline = Date.now() + 10000;
    let last = "";
    do {
      const frame = await view.capture(),
        image = capturedImage(frame),
        data = new Uint8Array(frame.pixels);
      // Green runs across the middle column avoid any dependence on triangle order or winding.
      const runs: { start: number; end: number }[] = [];
      for (let y = 0; y < image.height; y++) {
        const i = 4 * (Math.floor(image.width / 2) + y * image.width);
        if (data[i + 1]! <= 150 || data[i]! >= 60 || data[i + 2]! >= 60)
          continue;
        const previous = runs.at(-1);
        if (previous && previous.end === y - 1) previous.end = y;
        else runs.push({ start: y, end: y });
      }
      last = JSON.stringify(runs);
      const [first, second] = runs;
      if (
        first &&
        (!split
          ? runs.length === 1 && first.end - first.start >= 64
          : second &&
            second.start - first.end >= 4 &&
            first.end - first.start >= 10 &&
            second.end - second.start >= 5)
      ) {
        await save(split ? "sheet-torn" : "sheet-intact", rgbaDataUrl(image));
        return runs;
      }
      if (Date.now() >= deadline)
        await save("sheet-failure", rgbaDataUrl(image));
    } while (Date.now() < deadline);
    throw new Error(
      "Expected " +
        (split ? "two separated pieces" : "one intact sheet") +
        ", captured green rows " +
        last,
    );
  }
  const intact = await capture(false);
  if (!edit) throw new Error("React soft body edit hook did not mount");
  const applied = await edit(body, {
    kind: "cut",
    blade: [
      [-3, 0.22, -2],
      [3, 0.22, -2],
      [0, 0.22, 3],
    ],
  });
  const torn = await capture(true);
  if (
    Math.min(
      Math.abs(torn[0]!.start - intact[0]!.start),
      Math.abs(torn.at(-1)!.end - intact[0]!.end),
    ) > 2
  )
    throw new Error("The anchored edge moved during the cut");
  const event = tears
    .find((batch) => batch.tick === applied.tick)
    ?.events.find((e) => e.body === body);
  if (
    !event ||
    applied.revision !== event.revision ||
    applied.pieceCount !== event.pieceCount ||
    event.kind !== "torn" ||
    event.pieceCount !== 2 ||
    event.particles <= vertices.length ||
    event.faces !== surface.length ||
    event.tornEdges === 0
  )
    throw new Error(
      "The cut did not publish the remeshed sheet at its acknowledged tick: " +
        JSON.stringify(tears, (_, v) =>
          typeof v === "bigint" ? String(v) : v,
        ),
    );
  const fem = findEntity(state, "fem")!.id;
  const [refined, refinedFem] = await Promise.all([
    edit(body, { kind: "remesh", piece: 0, revision: applied.revision }),
    edit(fem, { kind: "remesh", revision: 0 }),
  ]);
  if (
    refined.revision !== applied.revision + 1 ||
    refined.pieceCount !== 2 ||
    refinedFem.revision !== 1 ||
    refinedFem.pieceCount !== 1
  )
    throw new Error(
      "Concurrent remesh acknowledgements did not identify their own results",
    );
  const change = tears
    .find((b) => b.tick === refined.tick)
    ?.events.find((e) => e.body === body);
  if (
    change?.kind !== "remeshed" ||
    change.revision !== event.revision + 1 ||
    change.pieceCount !== 2 ||
    change.particles <= event.particles ||
    change.faces - event.faces !== 2 * (change.particles - event.particles)
  )
    throw new Error(
      "Triangle refinement did not add three faces per parent and retain both pieces",
    );
  const volume = tears
    .find((b) => b.tick === refinedFem.tick)
    ?.events.find((e) => e.body === fem);
  if (
    volume?.kind !== "remeshed" ||
    volume.faces !== 4 ||
    volume.particles !== 5 ||
    volume.pieceCount !== 1
  )
    throw new Error("FEM refinement changed the outer boundary");
  const stale = await Promise.allSettled([
    edit(body, { kind: "tear", piece: 0, revision: 0, edges: [0] }),
  ]);
  if (stale[0]!.status !== "rejected")
    throw new Error("Stale edge numbering accepted after tear");
  const tip = Number(
    findEntity(await client.inspect(), "fem-tip")!.components.find(
      (c) => c.component === client.components.Transform!.id,
    )!.fields.y,
  );
  if (!(tip < -0.001 && tip > -0.9))
    throw new Error("FEM tip did not deflect under load: " + tip);
  return {
    intact,
    torn,
    tearTick: String(applied.tick),
    pieces: event.pieceCount,
    particles: event.particles,
    faces: event.faces,
    refinedFaces: change.faces,
    refinedFemParticles: volume.particles,
    femTip: tip,
  };
}
