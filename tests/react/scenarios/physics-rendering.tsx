import {
  Entity,
  Transform,
  MeshInstance,
  UnlitMaterial,
  PhysicsCollider,
  PhysicsRigidBody,
  createRoot,
} from "@ipp/react";
import {
  exercisePhysicsInteractions,
  type PhysicsMeshCodec,
} from "./physics-interactions.js";
import { exercisePhysicsRestore } from "./physics-restore.js";
import { exercisePhysicsControls } from "./physics-controls.js";
import { exercisePhysicsExtensions } from "./physics-extensions.js";
import { exercisePhysicsTopologyEventing } from "./physics-tearing.js";
import type { AssetWorldClient, PhysicsWorldClient } from "@ipp/client";
import type { HostedWorldClient } from "../../fixtures/commands.js";
import {
  aliasId,
  createEntity,
  insertComponent,
} from "../../fixtures/commands.js";
import {
  RootPresentation,
  worldReference,
  capturedImage,
} from "../../harness/page/presentation.js";
import { rgbaDataUrl } from "../../harness/page/images.js";
import { findEntity } from "../support/react-runtime.js";

/** A half-metre cube falls from Y=1 onto a floor whose top is Y=-1. */
export async function renderPhysics(
  client: HostedWorldClient<AssetWorldClient & PhysicsWorldClient>,
  codec: PhysicsMeshCodec,
  save: (label: string, url: string) => Promise<void>,
) {
  const cameraRef = { kind: "alias", alias: 1 } as const;
  const camera = aliasId(
    await client.batch([
      createEntity(1, "physics-camera"),
      insertComponent(client, "Transform", cameraRef, { z: 5 }),
      insertComponent(client, "Camera", cameraRef, {
        projection: 1,
        ortho_height: 4,
        near: 0.1,
        far: 20,
      }),
    ]),
    1,
  );
  const view = await RootPresentation.camera(
    client.host,
    worldReference(client),
    camera,
    { width: 128, height: 128 },
  );
  const root = createRoot(client);
  const scene = (falling: boolean) => (
    <>
      <Entity id="physics-floor">
        <Transform y={-1.5} />
        <PhysicsRigidBody kind="fixed" />
        <PhysicsCollider shape={{ kind: "cuboid", half: [3, 0.5, 3] }} />
      </Entity>
      <Entity id="physics-cube">
        <Transform y={1} />
        <PhysicsRigidBody kind={falling ? "dynamic" : "fixed"} />
        <PhysicsCollider shape={{ kind: "cuboid", half: [0.25, 0.25, 0.25] }} />
        <MeshInstance source="ipp://mesh/cube?width=0.5&height=0.5&length=0.5" />
        <UnlitMaterial r={1} g={0} b={0} />
      </Entity>
    </>
  );
  const capture = async (label: string) => {
    const deadline = Date.now() + 10000;
    do {
      const frame = await view.capture();
      const image = capturedImage(frame);
      const pixels = new Uint8Array(frame.pixels);
      let count = 0,
        ys = 0;
      for (let i = 0; i < pixels.length; i += 4) {
        if (pixels[i]! > 160 && pixels[i + 1]! < 70 && pixels[i + 2]! < 70) {
          count++;
          ys += Math.floor(i / 4 / image.width);
        }
      }
      if (count > 100) {
        await save(label, rgbaDataUrl(image));
        return ys / count;
      }
    } while (Date.now() < deadline);
    throw new Error("No visible red cube in completed physics frames");
  };
  try {
    await root.render(scene(false));
    const initial = await capture("initial");
    await root.render(scene(true));
    let y = 1;
    const deadline = Date.now() + 10000;
    do {
      await client.waitForFrame();
      const state = await client.inspect();
      const height = findEntity(state, "physics-cube")?.components.find(
        (c) => c.component === client.components.Transform!.id,
      )?.fields.y;
      if (typeof height === "number") y = height;
    } while (Math.abs(y + 0.75) > 0.02 && Date.now() < deadline);
    if (Math.abs(y + 0.75) > 0.02)
      throw new Error("Cube did not reach floor: " + y);
    const settled = await capture("settled");
    // 128 pixels / 4 metres, travelling 1.75 metres vertically.
    if (Math.abs(Math.abs(settled - initial) - 56) > 3)
      throw new Error(
        "Incorrect rendered physics displacement: " + (settled - initial),
      );
    const interactions = await exercisePhysicsInteractions(
      client,
      root,
      view,
      codec,
      save,
    );
    const tearing = await exercisePhysicsTopologyEventing(
      client,
      root,
      view,
      save,
    );
    const extensions = await exercisePhysicsExtensions(
      client,
      root,
      view,
      save,
    );
    const controls = await exercisePhysicsControls(client, root, view, save);
    const restored = await exercisePhysicsRestore(client, root, view, save);
    return {
      initial,
      settled,
      y,
      interactions,
      tearing,
      extensions,
      controls,
      restored,
    };
  } finally {
    await root.clear();
    await root.unmount();
    await view.close();
  }
}
