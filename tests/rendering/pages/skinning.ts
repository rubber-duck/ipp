import { nativePresentationTransport } from "../../../packages/ipp-client/src/native-presentation.js";
import type { RenderStatisticsSnapshot } from "@ipp/client/diagnostics";
import { presentationTesting } from "../../../packages/ipp-client/src/testing.js";
import { settledAsset } from "../../fixtures/assets.js";
import { clientAssetSource } from "../../../packages/ipp-client/src/asset-sources.js";
import type {
  AnimationWorldClient,
  PickingWorldClient,
  PresentedCapture,
} from "@ipp/client";
import { AnimationFixture } from "../../fixtures/animation.js";
import { check } from "../../harness/page/checks.js";
import type { HostedWorldClient } from "../../fixtures/commands.js";
import {
  summarizeImage,
  compareImages,
  rgbaDataUrl,
} from "../../harness/page/images.js";
import {
  RootPresentation,
  capturedImage,
  recoverRestoredContext,
  worldReference,
} from "../../harness/page/presentation.js";
import {
  CONSTRAINTS,
  SKINNING,
  SCENE,
  selectSystems,
} from "../../fixtures/system-selections.js";

type SkinningWorldClient = HostedWorldClient<
  PickingWorldClient & AnimationWorldClient
>;

let client: SkinningWorldClient | undefined;
let presentation: RootPresentation | undefined;
let contract: Record<string, any>;
let rigs: bigint[] = [];
let receiver: bigint | undefined;
let animation: AnimationFixture | undefined;
let controllers: bigint[] = [];
let animationSources: { walk: string; wave: string } | undefined;
const captures = new Map<
  string,
  { frame: PresentedCapture; statistics: RenderStatisticsSnapshot }
>();

export async function initialize(configuration: {
  generatedModuleUrl: string;
  workerScriptUrl: string;
  wasmUrl: string;
  nativeUrl?: string;
  nativePresentationUrl?: string;
}) {
  await close();
  const canvas = document.createElement("canvas");
  canvas.id = "skinning-canvas";
  canvas.width = 400;
  canvas.height = 300;
  document.body.replaceChildren(canvas);
  contract = await import(configuration.generatedModuleUrl);
  client = configuration.nativeUrl
    ? await contract.IppClient.connectTransport(
        nativePresentationTransport(
          configuration.nativeUrl,
          configuration.nativePresentationUrl!,
        ),
        {
          selectedSystems: selectSystems(SCENE, SKINNING, CONSTRAINTS),
          timeoutMs: 10_000,
        },
      )
    : await contract.IppClient.connectWorker(
        configuration.workerScriptUrl,
        configuration.wasmUrl,
        {
          selectedSystems: selectSystems(SCENE, SKINNING, CONSTRAINTS),
          canvas: canvas.transferControlToOffscreen(),
          timeoutMs: 10_000,
        },
      );
  const c = current();
  const {
    Entity,
    Transform,
    Camera,
    Skeleton,
    Skin,
    MeshInstance,
    UnlitMaterial,
  } = contract;
  const operations = [
    Entity.create(0),
    Transform.insert(Entity.alias(0), { x: 0, y: 1, z: 5 }),
    Camera.insert(Entity.alias(0), { projection: 1, ortho_height: 3 }),
  ];
  for (const [alias, x] of [
    [1, -0.8],
    [2, 0.8],
  ] as const) {
    const e = Entity.alias(alias);
    operations.push(
      Entity.create(alias),
      Transform.insert(e, { x }),
      Skeleton.insert(e, { source: "ipp://skeleton/rig-strip" }),
      {
        kind: "setField",
        entity: e,
        component: Skeleton.id,
        field: {
          offset: Skeleton.fields.joints.offset,
          value: {
            kind: "rows",
            value: Skeleton.encodeJoints({
              nextSlot: 32,
              rows: new Map([0, 1, 31].map((joint) => [joint, {}])),
            }),
          },
        },
      },
      Skin.insert(e, { skeleton: e, source: "ipp://skin/rig-strip" }),
      MeshInstance.insert(e, { source: "ipp://mesh/rig-strip" }),
      UnlitMaterial.insert(e),
    );
  }
  const outcome = await c.batch(operations);
  if (!outcome.ok) throw new Error(JSON.stringify(outcome));
  rigs = outcome.aliases.slice(1).map((entry) => entry.id);
  presentation = await RootPresentation.camera(
    c.host,
    worldReference(c),
    outcome.aliases[0]!.id,
    { width: canvas.width, height: canvas.height },
  );
  return {
    session: c.session,
    schemaHash: c.schemaHash,
  };
}

function current(): SkinningWorldClient {
  if (!client) throw new Error("fixture inactive");
  return client;
}

function presented(): RootPresentation {
  if (!presentation) throw new Error("fixture camera is not presented");
  return presentation;
}

/** Joint override patches keyed by joint ordinal. */
type JointOverrides = Record<
  number,
  {
    translation?: readonly number[];
    rotation?: readonly number[];
    scale?: readonly number[];
  }
>;

/** Every ordinal this fixture overrides: the two rig joints and the invalid 31. */
const OVERRIDDEN_JOINTS = [0, 1, 31];

/**
 * Replace the fixture's joint overrides through their schema row properties:
 * listed properties are written and every other property is cleared.
 */
function jointOverrides(entity: unknown, overrides: JointOverrides) {
  return OVERRIDDEN_JOINTS.flatMap((joint) =>
    contract.Skeleton.patchJoints(entity, joint, {
      translation: null,
      rotation: null,
      scale: null,
      ...overrides[joint],
    }),
  );
}

export async function pose(index: number, mode: "rest" | "bent" | "override") {
  const { Skeleton, Entity } = contract;
  const entity = Entity.handle(rigs[index]);
  const result = await current().batch([
    Skeleton.setPose_source(
      entity,
      mode === "bent" ? "ipp://pose/rig-strip-bent" : "",
    ),
    ...jointOverrides(
      entity,
      mode === "override"
        ? {
            1: {
              translation: [0, 1, 0],
              rotation: [0, 0, Math.SQRT1_2, Math.SQRT1_2],
            },
          }
        : {},
    ),
  ]);
  if (!result.ok) throw new Error("pose change rejected");
  return result;
}

export async function capture(label: string, draws = 2, shadowDraws = 0) {
  const c = current();
  const view = presented();
  const after = (await c.waitForFrame()).tick;
  const deadline = performance.now() + 10_000;
  let shadowsReady = shadowDraws === 0;
  let lastReadiness: unknown;
  while (performance.now() < deadline) {
    const frame = await view.capture();
    const tick = view.sourceTick(frame);
    const statistics = await view.diagnostics.statistics();
    lastReadiness = {
      drawCalls: frame.drawCalls,
      failedDrawCalls: frame.failedDrawCalls,
      shadowDrawCalls: statistics.shadows.shadowDrawCalls,
    };
    if (statistics.shadows.shadowDrawCalls !== shadowDraws) {
      shadowsReady = false;
      await c.waitForFrame(tick);
      continue;
    }
    if (tick >= after && frame.drawCalls === draws) {
      if (shadowsReady) {
        captures.set(label, { frame, statistics });
        return {
          tick,
          drawCalls: frame.drawCalls,
          triangles: frame.triangles,
          failedDrawCalls: frame.failedDrawCalls,
          statistics,
          summary: summarizeImage(capturedImage(frame)),
          resources: (await c.inspect()).resources,
        };
      }
      // Forward and depth programs load independently. Statistics are sampled
      // after this capture, so only accept a subsequent frame after observing
      // every caster; this frame may still precede the new shadow program.
      shadowsReady = true;
    } else {
      shadowsReady = false;
    }
    await c.waitForFrame(tick);
  }
  throw new Error(
    `skinning frame readiness timed out: expected ${draws} draws and ${shadowDraws} shadow draws; last ${JSON.stringify(lastReadiness)}`,
  );
}

export function captureMetadata(label: string) {
  const {
    frame: { pixels: _, ...metadata },
    statistics,
  } = captures.get(label) ?? missingCapture();
  return { ...metadata, statistics };
}
function missingCapture(): never {
  throw new Error("missing capture");
}
function frame(label: string) {
  return capturedImage((captures.get(label) ?? missingCapture()).frame);
}
export function captureDataUrl(label: string) {
  return rgbaDataUrl(frame(label));
}
export function difference(a: string, b: string) {
  return compareImages(frame(a), frame(b));
}
export function regionDifference(
  a: string,
  b: string,
  left: number,
  right: number,
) {
  const first = frame(a),
    second = frame(b);
  const ap = new Uint8Array(first.pixels),
    bp = new Uint8Array(second.pixels);
  let changed = 0;
  for (let y = 0; y < first.height; y++)
    for (let x = left; x < right; x++) {
      const i = (y * first.width + x) * 4;
      if ([0, 1, 2].some((c) => Math.abs(ap[i + c]! - bp[i + c]!) > 5))
        changed++;
    }
  return changed;
}
export function pixel(label: string, x: number, y: number) {
  const f = frame(label);
  const i = (y * f.width + x) * 4;
  return Array.from(new Uint8Array(f.pixels).slice(i, i + 3));
}
export async function applyInvalidPose() {
  const { Skeleton, Scalar, Entity } = contract;
  const entity = Entity.handle(rigs[0]);
  // Ordinal 31 is addressable but names no joint of the two-joint rig.
  const result = await current().batch([
    Scalar.insert(entity, { value: 123 }),
    ...Skeleton.patchJoints(entity, 31, { translation: [0, 0, 0] }),
  ]);
  const inspect = await current().inspect();
  const scalar = inspect.entities
    .find((value) => value.id === rigs[0])!
    .components.find((value) => value.component === Scalar.id)!.fields.value;
  return { result, scalar };
}
export async function recover(draws = 2) {
  const view = presented();
  const previous = await view.capture();
  presentationTesting(view.diagnostics).loseContext();
  presentationTesting(view.diagnostics).restoreContext();
  await recoverRestoredContext(view);
  const deadline = performance.now() + 10_000;
  while (performance.now() < deadline) {
    const next = await view.capture();
    if (
      next.view.surface.context > previous.view.surface.context &&
      next.drawCalls === draws
    )
      return;
  }
  throw new Error("context recovery timed out");
}
export async function close() {
  if (client) await client.close();
  client = undefined;
  presentation = undefined;
  rigs = [];
  receiver = undefined;
  animation = undefined;
  controllers = [];
  animationSources = undefined;
  captures.clear();
}

/** Asset payloads are independent of the World command-message byte bound. */
export function largeRigEncoding() {
  const count = 30_000;
  const skeleton = contract.encodeSkeletonAsset(
    Array.from({ length: count }, () => ({ parent: null })),
  );
  const pose = contract.encodePoseAsset(
    Array.from({ length: count }, () => ({})),
  );
  return {
    count: new DataView(skeleton.buffer).getUint32(8, true),
    skeletonBytes: skeleton.length,
    poseBytes: pose.length,
    messageBytes: contract.MAX_MESSAGE_BYTES,
  };
}

/** Four palette entries map nonconsecutive ordinals above 255 through the real data plane. */
export async function uploadedFourJointScene() {
  const {
    Entity,
    Transform,
    Skeleton,
    Skin,
    MeshInstance,
    UnlitMaterial,
    WIRE,
    encodeSkeletonAsset,
    encodePoseAsset,
    encodeSkinAsset,
    encodeSkinnedMesh,
  } = contract;
  const identity = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
  const skeleton = encodeSkeletonAsset(
    Array.from({ length: 300 }, () => ({ parent: null })),
  );
  const ordinals = [2, 257, 281, 299];
  const translations = [
    [-0.8, 0, 0],
    [0.8, 0, 0],
    [0, 1, 0],
    [0, 3, 0],
  ];
  const pose = encodePoseAsset(
    Array.from({ length: 300 }, (_, joint) => ({
      translation: translations[ordinals.indexOf(joint)] ?? [0, 0, 0],
    })),
  );
  const binding = encodeSkinAsset(
    ordinals.map((joint) => ({ joint, inverseBind: identity })),
  );
  const mesh = encodeSkinnedMesh({
    positions: [
      [-0.25, -0.25, 0],
      [0.25, -0.25, 0],
      [-0.25, 0.25, 0],
      [0.25, 0.25, 0],
    ],
    joints: Array.from({ length: 4 }, () => [0, 1, 2, 3]),
    weights: Array.from({ length: 4 }, () => [0.0625, 0.125, 0.1875, 0.125]),
    indices: [0, 1, 2, 1, 3, 2],
  });
  for (const [kind, asset, bytes] of [
    [WIRE.ASSET_SKELETON, 101n, skeleton],
    [WIRE.ASSET_POSE, 102n, pose],
    [WIRE.ASSET_SKIN, 103n, binding],
    [WIRE.ASSET_MESH, 104n, mesh],
    [
      WIRE.ASSET_SKIN,
      106n,
      encodeSkinAsset(
        [...ordinals].reverse().map((joint) => ({
          joint,
          inverseBind: identity.map((value, index) =>
            index === 12 ? 1 : value,
          ),
        })),
      ),
    ],
  ] as const) {
    const receipt = clientAssetSource(current().session, kind, asset);
    await current().registerAsset(receipt, bytes.buffer);
  }
  const invalid = skeleton.slice();
  new DataView(invalid.buffer).setUint32(12, 0, true); // self-parent
  const rejected = clientAssetSource(
    current().session,
    WIRE.ASSET_SKELETON,
    105n,
  );
  await current().registerAsset(rejected, invalid.buffer);
  const e = Entity.alias(0);
  const outcome = await current().batch([
    ...rigs.map((id) => Entity.delete(Entity.handle(id))),
    Entity.create(0),
    Transform.insert(e),
    Skeleton.insert(e, {
      source: clientAssetSource(current().session, WIRE.ASSET_SKELETON, 101n)
        .source,
      pose_source: clientAssetSource(current().session, WIRE.ASSET_POSE, 102n)
        .source,
    }),
    Skin.insert(e, {
      skeleton: e,
      source: clientAssetSource(current().session, WIRE.ASSET_SKIN, 103n)
        .source,
    }),
    MeshInstance.insert(e, {
      source: clientAssetSource(current().session, WIRE.ASSET_MESH, 104n)
        .source,
    }),
    UnlitMaterial.insert(e, { r: 0, g: 1, b: 0 }),
    Entity.create(1),
    Transform.insert(Entity.alias(1)),
    Skin.insert(Entity.alias(1), {
      skeleton: e,
      source: clientAssetSource(current().session, WIRE.ASSET_SKIN, 106n)
        .source,
    }),
    MeshInstance.insert(Entity.alias(1), {
      source: clientAssetSource(current().session, WIRE.ASSET_MESH, 104n)
        .source,
    }),
    UnlitMaterial.insert(Entity.alias(1), { r: 0, g: 0, b: 1 }),
  ]);
  if (!outcome.ok) throw new Error("four-joint scene rejected");
  rigs = outcome.aliases.map((entry) => entry.id);
  return { rejected: await settledAsset(current(), rejected) };
}

/** Lit geometry and its depth silhouette must agree with an analytic rigid bake. */
export async function lightingScene() {
  const { Entity, Transform, MeshInstance, PbrMaterial, Light } = contract;
  const yaw = Math.atan(0.5) / 2;
  const result = await current().batch([
    ...rigs.map((id) =>
      PbrMaterial.insert(Entity.handle(id), { roughness: 0.8 }),
    ),
    Entity.create(10),
    Transform.insert(Entity.alias(10), { y: 1, z: -1 }),
    MeshInstance.insert(Entity.alias(10), {
      source: "ipp://mesh/cube?width=5&height=3&length=0.05",
    }),
    PbrMaterial.insert(Entity.alias(10), {
      r: 0.6,
      g: 0.6,
      b: 0.6,
      roughness: 0.9,
      cast_shadows: false,
    }),
    Entity.create(11),
    Transform.insert(Entity.alias(11), {
      x: 2,
      y: 1,
      z: 4,
      qy: Math.sin(yaw),
      qw: Math.cos(yaw),
    }),
    Light.insert(Entity.alias(11), {
      kind: 2,
      intensity: 60,
      inner_cone: 0.5,
      outer_cone: 0.9,
      cast_shadows: true,
    }),
  ]);
  if (!result.ok) throw new Error("lit rig scene rejected");
  receiver = result.aliases.find((entry) => entry.alias === 10)!.id;
}

export async function receiveShadows(enabled: boolean) {
  const { Entity, PbrMaterial } = contract;
  if (receiver === undefined) throw new Error("missing receiver");
  const result = await current().batch([
    PbrMaterial.setReceive_shadows(Entity.handle(receiver), enabled),
  ]);
  if (!result.ok) throw new Error("receiver edit rejected");
}

export async function bakeBentRig() {
  const { Entity, components, MeshInstance, WIRE, encodeSkinnedMesh } =
    contract;
  const positions = [],
    colors = [],
    normals = [],
    indices = [];
  for (let row = 0; row < 9; row++) {
    const y = row / 4,
      weight = Math.max(0, Math.min(1, y - 0.5));
    for (const x of [-0.25, 0.25]) {
      positions.push([
        x * (1 - weight) + (1 - y) * weight,
        y * (1 - weight) + (1 + x) * weight,
        0,
      ]);
      colors.push([1 - row / 8, 0.15, row / 8]);
      // Independently invert the blended XY matrix for the normal transform.
      const a = 1 - weight,
        b = weight,
        determinant = a * a + b * b;
      normals.push([(0.6 * a) / determinant, (0.6 * b) / determinant, 0.8]);
    }
    if (row < 8) {
      const a = row * 2;
      indices.push(a, a + 1, a + 2, a + 1, a + 3, a + 2);
    }
  }
  const bytes = encodeSkinnedMesh({
    positions,
    colors,
    normals,
    indices,
    joints: Array.from({ length: 18 }, () => [0, 0, 0, 0]),
    weights: Array.from({ length: 18 }, () => [1, 0, 0, 0]),
  });
  const upload = clientAssetSource(current().session, WIRE.ASSET_MESH, 110n);
  await current().registerAsset(upload, bytes.buffer);
  const result = await current().batch([
    {
      kind: "removeComponent",
      entity: Entity.handle(rigs[0]),
      component: components.Skin.id,
    },
    MeshInstance.setSource(
      Entity.handle(rigs[0]),
      clientAssetSource(current().session, WIRE.ASSET_MESH, 110n).source,
    ),
  ]);
  if (!result.ok) throw new Error("rig bake rejected");
}

/** Smooth authored normals exercise skinning composed with main's normal stream. */
export async function authoredNormals() {
  const { Entity, MeshInstance, WIRE, encodeSkinnedMesh } = contract;
  const positions = [],
    colors = [],
    joints = [],
    weights = [],
    indices = [];
  for (let row = 0; row < 9; row++) {
    const y = row / 4,
      weight = Math.max(0, Math.min(1, y - 0.5));
    for (const x of [-0.25, 0.25]) {
      positions.push([x, y, 0]);
      colors.push([1 - row / 8, 0.15, row / 8]);
      joints.push([1, 0, 0, 0]); // built-in binding uses reversed joint order
      weights.push([1 - weight, weight, 0, 0]);
    }
    if (row < 8) {
      const a = row * 2;
      indices.push(a, a + 1, a + 2, a + 1, a + 3, a + 2);
    }
  }
  const bytes = encodeSkinnedMesh({
    positions,
    colors,
    joints,
    weights,
    indices,
    normals: positions.map(() => [0.6, 0, 0.8]),
  });
  const upload = clientAssetSource(current().session, WIRE.ASSET_MESH, 111n);
  await current().registerAsset(upload, bytes.buffer);
  const result = await current().batch(
    rigs.map((id) =>
      MeshInstance.setSource(
        Entity.handle(id),
        clientAssetSource(current().session, WIRE.ASSET_MESH, 111n).source,
      ),
    ),
  );
  if (!result.ok) throw new Error("smooth rig rejected");
}

/** Uses the same production controls/observations as native property scenarios. */
export async function animationScene() {
  if (animation)
    await Promise.all(
      controllers.map((id) => animation!.client.deleteAnimationController(id)),
    );
  controllers = [];
  await pose(0, "rest");
  await pose(1, "rest");
  animation = new AnimationFixture(
    current(),
    { encodeAnimationClip: contract.encodeAnimationClip },
    async () => {},
  );
  let walk = animationSources?.walk;
  let wave = animationSources?.wave;
  if (!walk || !wave) {
    walk = await animation.upload(
      {
        duration: 4,
        tracks: [
          {
            joints: [0, 1],
            keys: [
              {
                time: 0,
                value: {
                  kind: "pose",
                  value: [
                    { translation: [0, 0, 0] },
                    { translation: [0, 1, 0] },
                  ],
                },
              },
              {
                time: 2,
                value: {
                  kind: "pose",
                  value: [
                    { translation: [0, 0, 0] },
                    {
                      translation: [0, 1, 0],
                      rotation: [0, 0, Math.SQRT1_2, Math.SQRT1_2],
                    },
                  ],
                },
              },
            ],
          },
        ],
      },
      501n,
    );
    wave = await animation.upload(
      {
        duration: 2,
        tracks: [
          {
            joints: [1],
            keys: [
              {
                time: 0,
                value: { kind: "pose", value: [{ translation: [0, 1, 0] }] },
              },
              {
                time: 2,
                value: {
                  kind: "pose",
                  value: [
                    {
                      translation: [0, 1, 0],
                      rotation: [0, 0, Math.SQRT1_2, Math.SQRT1_2],
                    },
                  ],
                },
              },
            ],
          },
        ],
      },
      503n,
    );
    animationSources = { walk, wave };
  }
  controllers = [
    await animation.controller([
      {
        source: walk,
        track: 0,
        target: rigs[0]!,
        property: { joints: [0, 1] },
      },
    ]),
    await animation.controller([
      { source: wave, track: 0, target: rigs[1]!, property: { joints: [1] } },
    ]),
  ];
  await animation.seekPaused(controllers[0]!, 1);
  await animation.seekPaused(controllers[1]!, 2);
  return animationSnapshot();
}

export async function animationSnapshot() {
  check(animation, "animation fixture missing");
  const inspection = await animation.inspect();
  return {
    controllers: controllers.map((id) => animation!.state(inspection, id)),
    events: animation.events,
  };
}

async function waitForTransition(
  id: bigint,
  predicate: (elapsed: number) => boolean,
) {
  check(animation, "animation fixture missing");
  const deadline = performance.now() + 10_000;
  for (;;) {
    await animation.client.waitForFrame();
    const snapshot = animation.state(await animation.inspect(), id);
    if (snapshot.transition && predicate(snapshot.transition.elapsed))
      return snapshot;
    check(
      snapshot.transition !== undefined,
      "animation transition completed before the requested sample",
    );
    check(performance.now() < deadline, "animation transition timed out");
  }
}

/** Real pose clips exercise full and partial joint coverage through WebGL. */
export async function animationTransitions() {
  check(animation, "animation fixture missing");
  // Clips add their change from a reference sample. The run clip holds the
  // run pose except for the rest pose at its one-second reference, so every
  // destination start time (restart, a matched quarter phase, a preserved
  // endpoint) adds the run pose's change from rest.
  const target = {
    kind: "pose" as const,
    value: [
      { translation: [0.3, 0, 0] as [number, number, number] },
      {
        translation: [0, 1, 0] as [number, number, number],
        rotation: [0, 0, -Math.SQRT1_2, Math.SQRT1_2] as [
          number,
          number,
          number,
          number,
        ],
      },
    ],
  };
  const run = await animation.upload(
    {
      duration: 2,
      tracks: [
        {
          joints: [0, 1],
          keys: [
            { time: 0, value: target, interpolation: { kind: "step" } },
            {
              time: 1,
              value: {
                kind: "pose",
                value: [{ translation: [0, 0, 0] }, { translation: [0, 1, 0] }],
              },
              interpolation: { kind: "step" },
            },
            { time: 1.5, value: target, interpolation: { kind: "step" } },
            { time: 2, value: target },
          ],
        },
      ],
    },
    502n,
  );
  const walk = controllers[0]!;
  const partialWave = controllers[1]!;
  const pausedWalk = animation.state(await animation.inspect(), walk);
  await animation.client.updateAnimationController(walk, {
    ...pausedWalk.description,
    speed: 1,
  });
  await animation.client.transitionAnimationController(walk, {
    description: {
      drivers: [
        {
          source: run,
          track: 0,
          target: rigs[0]!,
          property: { joints: [0, 1] },
          additive: true,
          referenceTime: 1,
        },
      ],
      speed: 0,
    },
    duration: 2,
    easing: "smoothstep",
    startTime: { policy: "matchPhase" },
  });
  await animation.client.controlAnimationController(walk, { action: "play" });
  await waitForTransition(walk, (elapsed) => elapsed > 0.15);
  await animation.client.controlAnimationController(walk, { action: "pause" });
  const walkRun = animation.state(await animation.inspect(), walk);

  await animation.client.transitionAnimationController(partialWave, {
    description: {
      drivers: [
        {
          source: run,
          track: 0,
          target: rigs[1]!,
          property: { joints: [0, 1] },
          additive: true,
          referenceTime: 1,
        },
      ],
      speed: 0,
    },
    duration: 2,
    easing: "linear",
    startTime: { policy: "preserve" },
  });
  await animation.client.controlAnimationController(partialWave, {
    action: "play",
  });
  await waitForTransition(partialWave, (elapsed) => elapsed > 0.15);
  await animation.client.controlAnimationController(partialWave, {
    action: "pause",
  });
  const waveRun = animation.state(await animation.inspect(), partialWave);
  return { walkRun, waveRun };
}

export async function interruptAnimationTransition() {
  check(animation, "animation fixture missing");
  const id = controllers[0]!;
  const currentDescription = animation.state(
    await animation.inspect(),
    id,
  ).description;
  await animation.client.transitionAnimationController(id, {
    description: currentDescription,
    duration: 0.4,
    easing: "smoothstep",
    startTime: { policy: "restart" },
  });
  return animation.state(await animation.inspect(), id);
}

export async function completeAnimationTransitions() {
  check(animation, "animation fixture missing");
  for (const id of controllers)
    await animation.client.controlAnimationController(id, { action: "play" });
  const deadline = performance.now() + 10_000;
  for (;;) {
    await animation.client.waitForFrame();
    const inspection = await animation.inspect();
    if (
      controllers.every(
        (id) => animation!.state(inspection, id).transition === undefined,
      )
    )
      return animationSnapshot();
    check(
      performance.now() < deadline,
      "animation transitions did not complete",
    );
  }
}

export async function explicitTransitionPoses(
  firstRootX: number,
  firstAngle: number,
  secondRootX: number,
  secondAngle: number,
) {
  check(animation, "animation fixture missing");
  for (const id of controllers)
    await animation.client.controlAnimationController(id, { action: "stop" });
  const { Entity } = contract;
  const poses: [bigint, number, number][] = [
    [rigs[0]!, firstRootX, firstAngle],
    [rigs[1]!, secondRootX, secondAngle],
  ];
  const commands = poses.flatMap(([id, rootX, angle]) =>
    jointOverrides(Entity.handle(id), {
      0: { translation: [rootX, 0, 0] },
      1: {
        translation: [0, 1, 0],
        rotation: [0, 0, Math.sin(angle / 2), Math.cos(angle / 2)],
      },
    }),
  );
  check(
    (await current().batch(commands)).ok,
    "explicit transition poses rejected",
  );
}

export async function animationWeight(weight: number, additive = false) {
  check(animation, "animation fixture missing");
  const id = controllers[1]!;
  const inspection = await animation.inspect();
  const description = animation.state(inspection, id).description;
  await animation.client.updateAnimationController(id, {
    ...description,
    drivers: description.drivers.map((driver) => ({
      ...driver,
      weight,
      additive,
      referenceTime: 0,
    })),
  });
}

export async function animationStop(index: number) {
  check(animation, "animation fixture missing");
  animation.client.playback(controllers[index]!, { action: "stop" });
  return animationSnapshot();
}

export async function explicitAngle(index: number, angle: number) {
  const { Entity } = contract;
  const result = await current().batch(
    jointOverrides(Entity.handle(rigs[index]), {
      1: {
        translation: [0, 1, 0],
        rotation: [0, 0, Math.sin(angle / 2), Math.cos(angle / 2)],
      },
    }),
  );
  check(result.ok, "explicit angle rejected");
}

export async function replaceAnimatedSkeleton() {
  check(animation, "animation fixture missing");
  const { Skeleton, Entity } = contract;
  const result = await current().batch([
    Skeleton.insert(Entity.handle(rigs[0]), {
      source: "ipp://skeleton/rig-strip",
    }),
    {
      kind: "setField",
      entity: Entity.handle(rigs[0]),
      component: Skeleton.id,
      field: {
        offset: Skeleton.fields.joints.offset,
        value: {
          kind: "rows",
          value: Skeleton.encodeJoints({
            nextSlot: 32,
            rows: new Map([0, 1, 31].map((joint) => [joint, {}])),
          }),
        },
      },
    },
  ]);
  check(result.ok, "skeleton replacement rejected");
  const observation = await animationSnapshot();
  check(
    observation.controllers[0]!.state === "stopped",
    "old animation reached replacement skeleton",
  );
  check(
    observation.events.some(
      (e) => e.controller.id === controllers[0] && e.kind === "invalidated",
    ),
    "invalidation event missing",
  );
  return observation;
}

/** Shared geometry definitions follow joint pairs while mesh bounds remain conservative. */
export async function geometryScene() {
  const { Entity, BoundingGeometry, PickingGeometry, encodeBoundingShape } =
    contract;
  const geometry = encodeBoundingShape({
    type: "pill",
    joints: [0, 1],
    radius: 0.12,
  });
  const receipt = clientAssetSource(current().session, 6, 601n);
  await current().registerAsset(receipt, geometry.buffer);
  const commands = [];
  for (const id of rigs) {
    const entity = Entity.handle(id);
    commands.push(
      BoundingGeometry.insert(entity),
      PickingGeometry.insert(entity, {
        source: clientAssetSource(current().session, 6, 601n).source,
        is_rendered: true,
        has_color_override: true,
        r: 0,
        g: 1,
        b: 0,
      }),
    );
  }
  check((await current().batch(commands)).ok, "geometry scene rejected");
  return rigs;
}

export async function geometryPose() {
  const { Entity, Transform } = contract;
  const entity = Entity.handle(rigs[0]);
  check(
    (
      await current().batch([
        Transform.insert(entity, { x: -0.6, z: 0.2, sx: 1.5, sy: 0.5, sz: 1 }),
        ...jointOverrides(entity, {
          0: { rotation: [0, 0, Math.SQRT1_2, Math.SQRT1_2] },
        }),
      ])
    ).ok,
    "geometry pose rejected",
  );
}

export async function geometryPick(x: number, y: number) {
  const result = await current().query({
    type: "GeometryPickQuery",
    view: { kind: "bound", binding: presented().binding },
    x: 0.5 + x / 4,
    y: 0.5 - (y - 1) / 3,
  });
  return result;
}

export async function geometryCull(withBounds: boolean) {
  const {
    Entity,
    Transform,
    PickingGeometry,
    BoundingGeometry,
    encodeBoundingShape,
  } = contract;
  check(
    (
      await current().batch([
        Transform.setX(Entity.handle(rigs[1]), 10),
        PickingGeometry.setIs_rendered(Entity.handle(rigs[1]), false),
        ...(withBounds
          ? []
          : [
              BoundingGeometry.insert(Entity.handle(rigs[1]), {
                // Unproven authored bounds keep the object eligible. Removing
                // authored bounds now restores the required generated fallback.
                geometry: encodeBoundingShape({
                  type: "sphere",
                  radius: 0.001,
                }),
              }),
            ]),
      ])
    ).ok,
    "culling edit rejected",
  );
}

export async function geometryReplaceSkeleton() {
  const { Entity, Skeleton } = contract;
  check(
    (
      await current().batch([
        Skeleton.insert(Entity.handle(rigs[0]), {
          source: "ipp://skeleton/rig-strip",
        }),
      ])
    ).ok,
    "skeleton replacement rejected",
  );
}
