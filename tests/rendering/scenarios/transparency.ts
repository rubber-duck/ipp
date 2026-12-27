import type {
  AssetWorldClient,
  Client,
  Command,
  HostClientBase,
} from "@ipp/client";
import { clientAssetSource } from "../../../packages/ipp-client/src/asset-sources.js";
import { encodeShaderDefinition } from "../../../packages/ipp-client/src/dynamic-properties.js";
import {
  aliasId,
  componentFields,
  createEntity,
  insertComponent,
  successfulBatch,
} from "../../fixtures/commands.js";
import {
  ATTACHMENTS,
  CANVAS,
  PARTICLES,
  SCENE,
  SURFACE,
  selectSystems,
} from "../../fixtures/system-selections.js";
import { check, until } from "../../harness/page/checks.js";

/** A green panel passes a red custom mesh and a blue sprite in an attached World. */
export async function exerciseTransparency(host: HostClientBase<Client>) {
  const root = await host.createWorld({
    selectedSystems: selectSystems(SCENE, ATTACHMENTS, SURFACE),
  });
  const objects = await host.createWorld({
    selectedSystems: selectSystems(SCENE, PARTICLES),
  });
  const panel = await host.createWorld({
    selectedSystems: selectSystems(CANVAS),
    canvas: { extent: [64, 32], unitsPerMetre: 32 },
  });
  try {
    const scene = await host.openWorld(root.reference);
    const child = await host.openWorld(objects.reference);
    const sign = await host.openWorld(panel.reference);
    const ref = (alias: number) => ({ kind: "alias", alias }) as const;
    const shader = clientAssetSource(child.session, 13, 1n);
    await (child as AssetWorldClient).registerAsset(
      shader,
      encodeShaderDefinition({
        parameters: {},
        backends: {
          ipp: {
            fragment:
              "vec4 materialFragment() { return vec4(1.0, 0.0, 0.0, 0.5); }",
          },
        },
      }).buffer,
    );
    const batch = successfulBatch(
      await child.batch([
        createEntity(1, "blended-mesh"),
        insertComponent(child, "Transform", ref(1), {
          x: -0.5,
          sx: 0.45,
          sy: 0.45,
          sz: 0.05,
        }),
        insertComponent(child, "MeshInstance", ref(1), {
          source: "ipp://mesh/cube?width=1&height=1&length=1",
        }),
        insertComponent(child, "CustomMaterial", ref(1), {
          source: shader.source,
          alpha_mode: 2,
          casts_shadows: true,
        }),
        insertComponent(child, "PbrMaterial", ref(1), {
          r: 0,
          g: 0,
          b: 1,
          cast_shadows: true,
        }),
        createEntity(2, "alpha-sprite"),
        insertComponent(child, "Transform", ref(2), { x: 0.5, z: -1 }),
        insertComponent(child, "ParticleEmitter", ref(2), {
          burst: 1,
          rate: 0,
          speed: 0,
          lifetime: 1000,
          size: 0.45,
        }),
        insertComponent(child, "ParticleSprite", ref(2), {
          r: 0,
          g: 0,
          b: 1,
          opacity: 0.5,
          end_opacity: 0.5,
          end_size: 1,
        }),
      ]),
    );
    successfulBatch(
      await sign.batch([
        createEntity(1, "green-panel"),
        insertComponent(sign, "CanvasStyle", ref(1), {
          red: 0,
          green: 1,
          blue: 0,
          alpha: 1,
        }),
        insertComponent(sign, "CanvasBox", ref(1), { width: 64, height: 32 }),
      ]),
    );
    const attachment = scene.components.WorldAttachment!;
    const attach = (
      alias: number,
      world: typeof objects.reference,
      mode: number,
    ): Command => ({
      kind: "insertComponent",
      entity: ref(alias),
      component: attachment.id,
      fields: [
        {
          offset: attachment.fields.child!.offset,
          value: { kind: "world", value: world },
        },
        {
          offset: attachment.fields.mode!.offset,
          value: { kind: "u32", value: mode },
        },
      ],
    });
    const main = successfulBatch(
      await scene.batch([
        createEntity(1, "camera"),
        insertComponent(scene, "Camera", ref(1), {
          projection: 1,
          ortho_height: 2,
        }),
        createEntity(2, "panel"),
        insertComponent(scene, "Transform", ref(2), { z: -0.5 }),
        insertComponent(scene, "FlatSurface", ref(2), { width: 2, height: 1 }),
        attach(2, panel.reference, 1),
        createEntity(3, "objects"),
        insertComponent(scene, "Transform", ref(3), { z: -1 }),
        attach(3, objects.reference, 0),
        createEntity(4, "spot"),
        insertComponent(scene, "Transform", ref(4), { x: -0.5, z: 1 }),
        insertComponent(scene, "Light", ref(4), {
          kind: 2,
          intensity: 20,
          range: 10,
          inner_cone: 0.5,
          outer_cone: 0.85,
          cast_shadows: true,
        }),
      ]),
    );
    const output = await host.bindOutput(
      root.reference,
      aliasId(main, 1),
      "camera",
    );
    const viewport = { width: 96, height: 64, devicePixelRatio: 1 };
    const view = await host.presentation.select(
      await host.presentation.surface(),
      await host.setRootOutput(output, viewport),
    );
    try {
      await until(
        async () =>
          (await child.inspect()).resources.find(
            (r) => r.source === shader.source,
          )?.status,
        (status) => status === "loaded",
        "transparent material",
      );
      const sample = async () => {
        const capture = await host.presentation.capture(view, {
          afterOutputs: [output, { kind: "canvas", world: panel.reference }],
        });
        check(capture.failedDrawCalls === 0, "transparency draw failed");
        const pixel = (x: number) => [
          ...new Uint8Array(capture.pixels, (32 * 96 + x) * 4, 3),
        ];
        return { mesh: pixel(32), sprite: pixel(64) };
      };
      const movePanel = async (z: number) => {
        successfulBatch(
          await scene.batch([
            {
              kind: "setField",
              entity: { kind: "handle", id: aliasId(main, 2) },
              component: scene.components.Transform!.id,
              field: componentFields(scene, "Transform", { z })[0]!,
            },
          ]),
        );
        return sample();
      };
      const front = await sample();
      const between = await movePanel(-1.5);
      const behind = await movePanel(-2.5);
      const green = (rgb: number[]) =>
        rgb[0]! < 5 && rgb[1]! > 250 && rgb[2]! < 5;
      check(
        green(front.mesh) && green(front.sprite),
        `front Surface ${JSON.stringify(front)}`,
      );
      check(
        between.mesh[0]! > 160 &&
          between.mesh[1]! > 80 &&
          green(between.sprite),
        `mesh before Surface ${JSON.stringify(between)}`,
      );
      check(
        behind.sprite[2]! > 160 && behind.sprite[1]! > 160,
        `sprite before Surface ${JSON.stringify(behind)}`,
      );

      // The shader has no shadow entry. As an opaque caster it must select the same
      // PBR candidate in both passes as an entity with no custom material.
      const entity = { kind: "handle", id: aliasId(batch, 1) } as const;
      const component = child.components.CustomMaterial!.id;
      successfulBatch(
        await child.batch([
          {
            kind: "setField",
            entity,
            component,
            field: componentFields(child, "CustomMaterial", {
              alpha_mode: 0,
            })[0]!,
          },
        ]),
      );
      const fallback = await sample();
      successfulBatch(
        await child.batch([{ kind: "removeComponent", entity, component }]),
      );
      const pbr = await sample();
      check(
        fallback.mesh[2]! > fallback.mesh[1]! + 20 &&
          fallback.mesh.every(
            (channel, i) => Math.abs(channel - pbr.mesh[i]!) < 3,
          ),
        `fallback ${fallback.mesh} versus PBR ${pbr.mesh}`,
      );
      return { front, between, behind, fallback, pbr };
    } finally {
      await host.presentation.clear(view);
    }
  } finally {
    await host.destroyWorld(root.reference);
    await host.destroyWorld(objects.reference);
    await host.destroyWorld(panel.reference);
  }
}
