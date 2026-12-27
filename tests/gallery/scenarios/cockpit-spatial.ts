import assert from "node:assert/strict";
import type { CockpitDriver } from "./cockpit.js";
import {
  assertCylinder,
  assertFlat,
  COCKPIT_ANCHORS,
} from "../cockpit-oracle.js";
import { assertPanelFrame } from "./cockpit-framing.js";

export async function exerciseCockpitSpatial(driver: CockpitDriver) {
  const initial = await driver.state();
  const viewport = await driver.cameraViewport();
  const rotor = initial.scene.entities.find(
    (e) => e.metadata.symbolicId === "cockpit-carousel",
  );
  assert.ok(rotor);
  assert.equal(initial.panelWorlds.length, 4);
  for (const name of COCKPIT_ANCHORS) {
    const panel = initial.scene.entities.find(
      (e) => e.metadata.symbolicId === name,
    );
    assert.equal(
      panel?.link.parent,
      rotor.id,
      `${name} directly follows the shared rotor`,
    );
  }
  assert.ok(
    !initial.scene.entities.some((e) =>
      e.components.some(
        (c) => c.component === initial.componentIds.MeshInstance,
      ),
    ),
    "Floating panels require no imported meshes",
  );
  for (const [surface, projection] of [
    ["curved", 10],
    ["curved", 8.8],
    ["flat", 12],
  ] as const) {
    await driver.options({ surface, projection });
    await driver.advance(0.3);
    const state = await driver.state();
    (surface === "curved" ? assertCylinder : assertFlat)(
      state.scene,
      state.componentIds,
      projection,
    );
    assert.deepEqual(state.panelWorlds, initial.panelWorlds);
    const frame = await driver.capture(`floating-${surface}-${projection}`);
    assertPanelFrame(state, 0, viewport, frame);
  }
  return { viewport };
}
