import assert from "node:assert/strict";
import { slots } from "./gui-board.js";
import { families } from "./gui-cases.js";

export const screen = { width: 1500, height: 1000, devicePixelRatio: 1 };
export const panelSize = 552;
export const units = 220;
const radius = 12;
export const fov = (38 * Math.PI) / 180;
const slope = Math.tan(fov / 2);
const aspect = screen.width / screen.height;
export const radians = (degrees: number) => (degrees * Math.PI) / 180;
export function cameraPose(degrees: number) {
  const a = radians(degrees % 360);
  return {
    x: radius * Math.sin(a),
    z: radius * Math.cos(a),
    qy: Math.sin(a / 2),
    qw: Math.cos(a / 2),
  };
}

// Every gallery specimen gets a front-on pass. Stagger the radii, heights
// and azimuths so other windows pass both edges of the camera frustum.
const stations = [
  "actions",
  "editing",
  "values",
  "selection",
  "navigation",
  "containers",
  "dates-media",
  "overlays",
  "feedback",
  "paint",
  "signals",
  "distribution",
];
const radii = [
  7.84, 7.25, 7.63, 7.91, 6.85, 8, 7.77, 7.12, 6.64, 8.03, 6.82, 7.97,
];
// Organize the paired controls by function. A shared baseline keeps the
// segmented bar and individual toggles directly comparable across skins.
const actions = [
  "button",
  "secondary-button",
  "checkbox",
  "switch",
  "segmented-control",
  "toggle-group",
  "radio-group",
  "toggle",
  "icons",
];
export const captionHeight = 19;
export const spacing = 360 / stations.length;
export const panels = stations.map((name, index) => {
  const degrees = index * spacing;
  const yaw = radians(degrees);
  const r = radii[index]!;
  const columns = [43, 43];
  const cells = slots
    .filter(
      (s) =>
        s.family === name ||
        (s.family === "charts" &&
          (["bars", "pie", "band"].includes(s.id)
            ? name === "distribution"
            : name === "signals")),
    )
    .sort((a, b) =>
      name === "actions"
        ? actions.indexOf(a.id) - actions.indexOf(b.id)
        : b.height - a.height,
    )
    .map((s, i) => {
      const lane =
        name === "actions" ? i % 2 : columns[0]! <= columns[1]! ? 0 : 1;
      const y = columns[lane]!;
      const height =
        name === "actions" ? 36 : s.height + (name === "dates-media" ? 10 : 12);
      columns[lane] = y + height + captionHeight + 5;
      assert.ok(columns[lane]! <= panelSize, name + " overflow");
      return {
        ...s,
        height,
        x: 16 + lane * 266,
        y,
        width: s.id === "segmented-control" ? 162 : 254,
      };
    });
  const table = Math.max(...columns) + 6;
  return {
    name,
    index,
    degrees,
    yaw,
    x: r * Math.sin(yaw),
    y:
      ((((index * 5) % 9) - 4) *
        ((radius - r) * slope - panelSize / (2 * units) - 0.02)) /
      4,
    z: r * Math.cos(yaw),
    cells,
    table,
    rows: Math.max(0, Math.floor((panelSize - table - 8) / 18)),
  };
});
export type Panel = (typeof panels)[number];
assert.deepEqual(
  panels.flatMap((p) => p.cells.map((c) => c.id)).sort(),
  slots.map((s) => s.id).sort(),
);
assert.equal(new Set(slots.map((s) => s.family)).size, families.length);

// Independent inverse of the orbit camera. Canvas Y points down, world Y up.
export function project(p: Panel, degrees: number, x: number, y: number) {
  const a = radians(degrees);
  const dx = (x - panelSize / 2) / units;
  const wx = p.x + dx * Math.cos(p.yaw),
    wz = p.z - dx * Math.sin(p.yaw);
  const depth = radius - wx * Math.sin(a) - wz * Math.cos(a);
  return [
    0.5 + (wx * Math.cos(a) - wz * Math.sin(a)) / (2 * slope * depth * aspect),
    0.5 - (p.y + (panelSize / 2 - y) / units) / (2 * slope * depth),
  ] as const;
}

export function outside(panel: Panel, degrees: number) {
  const corners = [0, panelSize].flatMap((x) =>
    [0, panelSize].map((y) => project(panel, degrees, x, y)),
  );
  return ([0, 1] as const).some(
    (axis) =>
      corners.every((c) => c[axis] < -1e-5) ||
      corners.every((c) => c[axis] > 1.00001),
  );
}
