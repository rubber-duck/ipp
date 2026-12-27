import assert from "node:assert/strict";
import type { CockpitDriver, CockpitState } from "./cockpit.js";
import {
  cameraCoordinates,
  cockpitFields,
  surfaceSample,
  type CockpitViewport,
} from "../cockpit-oracle.js";
import type { RgbaImage } from "../../../tools/shared-host/images.js";

/** Project actual surface corners independently into the presented camera slot. */
export function assertPanelFrame(
  state: CockpitState,
  index: number,
  viewport: CockpitViewport,
  frame: RgbaImage,
) {
  const { scene, componentIds: ids } = state;
  const camera = cockpitFields(scene, "gallery-camera", ids.Transform!);
  const lens = cockpitFields(scene, "gallery-camera", ids.Camera!);
  const width = frame.width * viewport[2],
    height = frame.height * viewport[3];
  const focal = height / (2 * Math.tan(Number(lens.fov_y) / 2));
  for (const u of [0, 0.5, 1])
    for (const v of [0, 1]) {
      const point = surfaceSample(scene, ids, index, u, v).position;
      const [x, y, z] = cameraCoordinates(point, camera);
      assert.ok(
        z! < 0 &&
          Math.abs((x! * focal) / z!) < width / 2 &&
          Math.abs((y! * focal) / z!) < height / 2,
        `Panel ${index} at (${u},${v}) fits its camera slot`,
      );
    }
  // Sample the central part of the panel so surrounding controls cannot satisfy this check.
  const half = Math.floor((1.7 * focal) / Number(state.options.projection));
  const cx = Math.floor(frame.width * viewport[0] + width / 2);
  const cy = Math.floor(frame.height * viewport[1] + height / 2);
  let ink = 0;
  for (let y = cy - half; y < cy + half; y++)
    for (let x = cx - half; x < cx + half; x++) {
      const offset = 4 * (y * frame.width + x);
      if (frame.pixels[offset + 1]! > 92 && frame.pixels[offset + 2]! > 110)
        ink++;
    }
  assert.ok(
    ink > half,
    `Panel ${index} renders visible content (${ink} pixels)`,
  );
}

export async function exerciseCockpitFraming(driver: CockpitDriver) {
  const viewport = await driver.cameraViewport();
  const initial = await driver.state();
  for (const [index, projection] of [8.8, 10, 12, 10, 12].entries()) {
    const carousel = index % 4;
    await driver.options({ carousel, projection });
    await driver.advance(0.6);
    const frame = await driver.capture(
      `panel-${carousel}-radius-${projection}`,
    );
    const state = await driver.state();
    assert.deepEqual(state.panelWorlds, initial.panelWorlds);
    assertPanelFrame(state, carousel, viewport, frame);
  }
  return { viewport };
}
