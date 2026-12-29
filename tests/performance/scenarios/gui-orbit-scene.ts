import assert from "node:assert/strict";
import type { Client, Command } from "@ipp/client";
import type * as Generated from "@ipp/host-contract";
import {
  aliasId,
  createEntity,
  insertComponent,
  successfulBatch,
} from "../../fixtures/commands.js";
import {
  panels,
  panelSize,
  units,
  radians,
  spacing,
} from "./gui-orbit-layout.js";

const source = "ipp://mesh/cube?width=1&height=1&length=1";
type Vector = [number, number, number];

// Freestanding station lights between the displays are independently pickable.
// Their mesh, unlike a Surface, has no GUI route or attached Canvas.
export async function buildRoom(scene: Client, contract: typeof Generated) {
  const commands: Command[] = [];
  let last = 0;
  function box(
    position: Vector,
    dimensions: Vector,
    yaw: number,
    color: Vector,
  ) {
    const alias = ++last;
    const entity = { kind: "alias", alias } as const;
    const [x, y, z] = position,
      [sx, sy, sz] = dimensions,
      [r, g, b] = color;
    commands.push(
      createEntity(alias, "room-" + alias),
      insertComponent(scene, "Transform", entity, {
        x,
        y,
        z,
        sx,
        sy,
        sz,
        qy: Math.sin(yaw / 2),
        qw: Math.cos(yaw / 2),
      }),
      insertComponent(scene, "MeshInstance", entity, { source }),
      insertComponent(scene, "UnlitMaterial", entity, { r, g, b }),
    );
    return entity;
  }
  box([0, -2.16, 0], [32, 0.12, 32], 0, [0.009, 0.015, 0.025]);
  for (let i = -14; i <= 14; i += 2) {
    const line: Vector = [0.024, 0.043, 0.061];
    box([i, -2.1, 0], [0.012, 0.01, 32], 0, line);
    box([0, -2.1, i], [32, 0.01, 0.012], 0, line);
  }
  const geometry = contract.encodeBoundingShape({
    type: "box",
    min: [-0.5, -0.5, -0.5],
    max: [0.5, 0.5, 0.5],
  });
  const lights = panels.map((p) => {
    const yaw = radians(p.degrees + spacing / 2);
    const x = 6 * Math.sin(yaw),
      z = 6 * Math.cos(yaw);
    const post: Vector = [0.045, 0.08, 0.12];
    const bottom = p.y - panelSize / (2 * units);
    box([p.x, (bottom - 2.1) / 2, p.z], [0.14, bottom + 2.1, 0.1], p.yaw, post);
    box([p.x, -2.06, p.z], [1.3, 0.1, 0.56], p.yaw, post);
    box([x, -1.14, z], [0.09, 2.1, 0.09], yaw, post);
    box([x, -0.16, z], [0.38, 0.08, 0.38], yaw, post);
    const beacon = box(
      [x, 0, z],
      [0.26, 0.24, 0.26],
      yaw + Math.PI / 4,
      p.index % 3 ? [0.1, 0.75, 0.79] : [1, 0.65, 0.12],
    );
    commands.push(
      insertComponent(scene, "PickingGeometry", beacon, { geometry }),
    );
    return beacon.alias;
  });
  const result = successfulBatch(await scene.batch(commands));
  const deadline = performance.now() + 10000;
  for (;;) {
    const state = await scene.inspect();
    const mesh = state.resources.find(
      (r) => r.kind === 1 && r.source === source,
    );
    if (mesh?.status === "loaded") break;
    assert.ok(
      mesh?.status !== "failed" && performance.now() < deadline,
      "Station mesh unavailable",
    );
    await scene.waitForFrame(state.tick);
  }
  return lights.map((alias) => aliasId(result, alias));
}
