/**
 * Declarations of the GUI kit's containers (panel, separator, expander, window
 * controls and data grid): which entities, components, links, themes and
 * animation each composition writes, through the real reconciler against the
 * recording World in `gui-kit-support.ts`. Rendered appearance is the skin
 * lab's evidence (`tests/gui/skin-lab/specimens/`); these tests pin the structure,
 * the theme references and the token arithmetic.
 */
import assert from "node:assert/strict";
import test from "node:test";
import { createElement as h } from "react";
import { commitCounters } from "../src/reconciler/statistics.js";
import { Children, createRoot, Entity } from "../src/index.js";
import {
  DataGrid,
  GuiKit,
  Expander,
  GUI_KIT_ICONS,
  LabelledSeparator,
  Panel,
  PanelBody,
  PanelFooter,
  PanelHeader,
  SecondaryButton,
  ScrollArea,
  Separator,
  TextLine,
  WindowHeader,
  WindowSidebar,
  windowStackLayout,
  WindowControl,
  WindowControls,
  type DataGridColumn,
  type DataGridProps,
  type DataGridRow,
  type ExpanderProps,
} from "../src/gui-kit.js";
import {
  TOKENS,
  PART,
  STATE,
  CHECKED,
  PRESSED,
  contract,
  FONT,
  KitWorld,
  render,
  skinFixture,
  themeRows,
  settle,
  near,
} from "./gui-kit-support.js";

test("Panel and Separator take the container and line themes", async () => {
  const { world } = await render(
    h(
      Panel,
      { id: "section", layout: { width: 200 } },
      h(Separator, { id: "rule", tone: "rule" }),
      h(Separator, { id: "divider", vertical: true }),
    ),
  );
  assert.equal(world.skin("section"), "container");
  assert.equal(world.fields("section", "GuiLayout").get("kind"), 2);
  assert.equal(world.fields("section", "GuiLayout").get("width"), 200);
  // The frame leaves content padding to its body.
  for (const side of ["left", "right", "top", "bottom"])
    assert.equal(
      world.fields("section", "GuiLayout").get(`padding_${side}`),
      0,
    );
  assert.equal(world.fields("section", "GuiFont").get("font_size"), 16);
  assert.deepEqual(world.children("section"), ["rule", "divider"]);
  assert.equal(world.skin("rule"), "rule");
  assert.equal(world.fields("rule", "GuiLayout").get("height"), 1.25);
  assert.equal(world.skin("divider"), "division");
  assert.equal(world.fields("divider", "GuiLayout").get("width"), 1.25);
  assert.deepEqual(themeRows(world, "container").rows[0]![1], {
    part: PART.background,
    color: TOKENS.page,
    border_width: TOKENS.lineWidth,
    border_color: TOKENS.accent,
  });
});

test("ScrollArea fits padded content and shares an enclosing Panel surface", async () => {
  const { world, root, draw } = await render(
    h(
      ScrollArea,
      { id: "area", maxHeight: 240 },
      h(TextLine, { text: "Short form" }),
    ),
  );
  try {
    const layout = world.fields("area", "GuiLayout");
    assert.equal(layout.get("fit_height"), true);
    assert.equal(layout.get("max_height"), 240);
    assert.equal(layout.get("clip"), true);
    assert.equal(world.skin("area"), "frame");
    assert.equal(
      world.fields("area/body", "GuiLayout").get("gap"),
      TOKENS.inset,
    );
    for (const side of ["left", "right", "top", "bottom"])
      assert.equal(
        world.fields("area/body", "GuiLayout").get(`padding_${side}`),
        TOKENS.inset,
      );
    assert.equal(world.fields("area", "GuiScrollView").get("bar_thickness"), 0);
    world.value("area", "GuiScrollView", {
      offset_x: 0,
      offset_y: 0,
      viewport_x: 200,
      viewport_y: 240,
      content_x: 200,
      content_y: 480,
      capacity_x: 0,
      capacity_y: 240,
    });
    await settle(root);
    assert.equal(
      world.fields("area", "GuiScrollView").get("bar_thickness"),
      TOKENS.bar,
    );
    assert.equal(
      world.fields("area/body", "GuiLayout").get("padding_right"),
      TOKENS.inset + 3 * TOKENS.bar,
    );
    world.value("area", "GuiScrollView", {
      offset_x: 0,
      offset_y: 0,
      viewport_x: 200,
      viewport_y: 80,
      content_x: 200,
      content_y: 80,
      capacity_x: 0,
      capacity_y: 0,
    });
    await settle(root);
    assert.equal(world.fields("area", "GuiScrollView").get("bar_thickness"), 0);
    assert.equal(
      world.fields("area/body", "GuiLayout").get("padding_right"),
      TOKENS.inset,
    );
    await draw(
      h(
        Panel,
        { id: "outer-panel" },
        h(ScrollArea, { id: "area" }, h(TextLine, { text: "Inside" })),
      ),
    );
    assert.equal(world.skin("area"), "gridBody");
    assert.equal(
      world.fields("area/body", "GuiLayout").get("padding_left"),
      TOKENS.inset,
    );
    assert.equal(
      world.fields("outer-panel", "GuiLayout").get("padding_left"),
      0,
    );
    await draw(
      h(
        Panel,
        { id: "outer-panel", padding: 0 },
        h(PanelHeader, { title: "Header" }),
        h(ScrollArea, { id: "area" }, h(TextLine, { text: "Padded body" })),
      ),
    );
    assert.equal(world.skin("area"), "gridBody");
    for (const side of ["left", "right", "top", "bottom"])
      assert.equal(
        world.fields("area/body", "GuiLayout").get(`padding_${side}`),
        TOKENS.inset,
      );
    await draw(
      h(
        Panel,
        {
          id: "outer-panel",
          padding: TOKENS.inset / 2,
          layout: { padding_left: 0 },
        },
        h(ScrollArea, { id: "area" }, h(TextLine, { text: "Balanced insets" })),
      ),
    );
    assert.equal(
      world.fields("area/body", "GuiLayout").get("padding_top"),
      TOKENS.inset / 2,
    );
    assert.equal(
      world.fields("area/body", "GuiLayout").get("padding_left"),
      TOKENS.inset,
    );
    await draw(
      h(
        ScrollArea,
        { id: "area", padding: 0, gap: 0, fitHeight: false, framed: false },
        h(TextLine, { text: "Flush fill" }),
      ),
    );
    assert.equal(world.fields("area", "GuiLayout").get("fit_height"), false);
    assert.equal(world.fields("area/body", "GuiLayout").get("padding_left"), 0);
    assert.equal(world.fields("area/body", "GuiLayout").get("gap"), 0);
    assert.equal(world.skin("area"), "gridBody");
    await draw(
      h(ScrollArea, { id: "area" }, h(TextLine, { text: "Defaults restored" })),
    );
    assert.equal(world.fields("area", "GuiLayout").get("fit_height"), true);
    assert.equal(
      world.fields("area/body", "GuiLayout").get("padding_left"),
      TOKENS.inset,
    );
    assert.equal(
      world.fields("area/body", "GuiLayout").get("gap"),
      TOKENS.inset,
    );
    assert.equal(world.skin("area"), "frame");
  } finally {
    await root.unmount();
  }
});

test("Expander declares its content after its header only while expanded", async () => {
  const content = h(Entity, { id: "gain" });
  const expander = (props: Omit<ExpanderProps, "children">) =>
    h(Expander, props, content);
  const { world, draw } = await render(
    expander({
      id: "advanced",
      label: "Advanced settings",
      summary: "3 options",
    }),
  );
  assert.equal(world.fields("advanced/header", "GuiButton").get("label"), "");
  assert.equal(
    world.fields("advanced/header", "GuiBehavior").get("semantic_label"),
    "Advanced settings",
  );
  assert.equal(
    world.fields("advanced/header", "GuiBehavior").get("enabled"),
    true,
  );
  assert.equal(world.skin("advanced/header"), "expanderHeader");
  assert.equal(world.fields("advanced/header", "GuiLayout").get("height"), 40);
  assert.deepEqual(world.children("advanced/header"), [
    "advanced/strut",
    "advanced/chevron",
    "advanced/label",
    "advanced/summary",
  ]);
  assert.equal(
    world.fields("advanced/chevron", "CanvasText").get("text"),
    GUI_KIT_ICONS.collapsed,
  );
  assert.deepEqual(world.tone("advanced/label"), TOKENS.accent);
  assert.deepEqual(world.tone("advanced/summary"), TOKENS.neutral);
  assert.equal(world.entities.has("gain"), false);

  // Controlled: the content follows the header in its container.
  await draw(
    expander({ id: "advanced", label: "Advanced settings", expanded: true }),
  );
  assert.deepEqual(world.children("advanced"), ["advanced/header", "gain"]);
  assert.equal(
    world.fields("advanced/chevron", "CanvasText").get("text"),
    GUI_KIT_ICONS.expanded,
  );
  assert.equal(world.entities.has("advanced/summary"), false);

  await draw(
    expander({
      id: "advanced",
      label: "Advanced settings",
      expanded: false,
      disabled: true,
    }),
  );
  assert.equal(world.entities.has("gain"), false);
  assert.equal(
    world.fields("advanced/header", "GuiBehavior").get("enabled"),
    false,
  );
  assert.deepEqual(world.tone("advanced/label"), TOKENS.neutral);

  // Uncontrolled: the initial expansion.
  const { world: open } = await render(
    expander({ id: "other", label: "Other", defaultExpanded: true }),
  );
  assert.deepEqual(open.children("other"), ["other/header", "gain"]);
});

test("Panel parts: a header strip with window controls, a labelled division and a footer row", async () => {
  const pressed: string[] = [];
  const press = (name: string) => () => pressed.push(name);
  const panel = (minimized: boolean) =>
    h(
      Panel,
      {
        id: "monitor",
        minimized,
        padding: 0,
        layout: { width: 400, height: 300 },
      },
      h(
        PanelHeader,
        { id: "monitor/header", title: "SIGNAL MONITOR" },
        h(
          WindowControls,
          minimized
            ? { id: "monitor/controls", onRestore: press("restore") }
            : {
                id: "monitor/controls",
                onMinimize: press("minimize"),
                onMaximize: press("maximize"),
                onClose: press("close"),
              },
        ),
      ),
      !minimized && [
        h(LabelledSeparator, {
          key: "events",
          id: "monitor/events",
          label: "EVENTS",
        }),
        h(
          PanelFooter,
          {
            key: "footer",
            id: "monitor/footer",
            leading: h(TextLine, {
              id: "monitor/count",
              text: "2 EVENTS",
            }),
          },
          h(SecondaryButton, {
            id: "monitor/clear",
            label: "CLEAR",
            onPress: press("clear"),
          }),
        ),
      ],
    );
  const { world, root, draw } = await render(panel(false), { fontSize: 32 });
  assert.equal(world.skin("monitor"), "container");
  assert.deepEqual(world.children("monitor"), [
    "monitor/header",
    "monitor/events",
    "monitor/footer",
  ]);

  // The header is a control-height strip: the title at the inset, the docked
  // buttons as far from its end as from its edges, then a division.
  const header = world.fields("monitor/header/row", "GuiLayout");
  assert.equal(header.get("height"), 80);
  assert.equal(header.get("padding_left"), 32);
  assert.equal(header.get("padding_right"), 32);
  assert.deepEqual(world.tone("monitor/header/title"), TOKENS.accent);
  assert.equal(
    world.fields("monitor/header/title", "GuiLayout").get("flex"),
    1,
  );
  assert.equal(world.skin("monitor/header/separator"), "division");
  assert.deepEqual(world.children("monitor/controls"), [
    "monitor/controls/minimize",
    "monitor/controls/maximize",
    "monitor/controls/close",
  ]);
  const controls = world.fields("monitor/controls", "GuiLayout");
  assert.equal(controls.get("width"), (3 * 32 + 2 * 8) * 2);
  assert.equal(controls.get("height"), 48);
  for (const kind of ["minimize", "maximize", "close"] as const) {
    const id = `monitor/controls/${kind}`;
    assert.equal(
      world.fields(id, "GuiButton").get("label"),
      GUI_KIT_ICONS[kind],
    );
    assert.equal(world.skin(id), "dockedIcon");
    assert.equal(world.fields(id, "GuiFont").get("font_size"), 48);
    assert.equal(world.fields(id, "GuiLayout").get("width"), 64);
    assert.equal(world.fields(id, "GuiLayout").get("height"), 48);
  }
  assert.equal(
    world.fields("monitor/controls/close", "GuiBehavior").get("semantic_label"),
    "Close",
  );
  assert.equal(
    world.fields("monitor/controls/maximize", "GuiLayout").get("margin_left"),
    16,
  );

  // A labelled division: a stub, the accent label and the rest of the line.
  assert.deepEqual(world.children("monitor/events"), [
    "monitor/events/stub",
    "monitor/events/label",
    "monitor/events/line",
  ]);
  assert.equal(world.fields("monitor/events", "GuiLayout").get("height"), 48);
  assert.equal(
    world.fields("monitor/events/stub", "GuiLayout").get("width"),
    32,
  );
  assert.equal(world.fields("monitor/events/line", "GuiLayout").get("flex"), 1);
  assert.equal(world.skin("monitor/events/line"), "division");
  assert.deepEqual(world.tone("monitor/events/label"), TOKENS.accent);

  // The footer fits its actions and keeps the shared content inset.
  const footer = world.fields("monitor/footer/row", "GuiLayout");
  assert.equal(footer.get("fit_height"), true);
  assert.equal(
    world.fields("monitor/footer/row/leading", "GuiLayout").get("flex"),
    1,
  );
  assert.equal(footer.get("padding_left"), 32);
  assert.equal(footer.get("padding_right"), 32);
  assert.equal(world.skin("monitor/clear"), "secondarySmall");
  assert.equal(world.fields("monitor/clear", "GuiLayout").get("height"), 64);
  assert.equal(
    world.fields("monitor/clear", "GuiLayout").get("fit_width"),
    true,
  );

  // Presses reach the application's callbacks.
  world.effect("monitor/controls/close", { kind: "pressed" });
  world.effect("monitor/clear", { kind: "pressed" });
  await settle(root);
  assert.deepEqual(pressed, ["close", "clear"]);

  // Minimised: the same frame unlit, as tall as its header, the title in the
  // text colour and no division.
  await draw(panel(true));
  assert.equal(world.skin("monitor"), "containerUnlit");
  assert.equal(world.fields("monitor", "GuiLayout").get("height"), 80);
  assert.deepEqual(world.tone("monitor/header/title"), TOKENS.text);
  assert.deepEqual(world.children("monitor"), ["monitor/header"]);
  assert.deepEqual(world.children("monitor/controls"), [
    "monitor/controls/restore",
  ]);
  assert.equal(world.fields("monitor/controls", "GuiLayout").get("width"), 64);
});

test("WindowControl stands free at the control height and takes the amber variant", async () => {
  const { world } = await render([
    h(WindowControl, { key: 1, id: "free", kind: "close", docked: false }),
    h(WindowControl, { key: 2, id: "docked", kind: "close", amber: true }),
    h(WindowControl, {
      key: 3,
      id: "off",
      kind: "close",
      docked: false,
      amber: true,
      disabled: true,
    }),
  ]);
  assert.equal(world.skin("free"), "secondaryIcon");
  assert.equal(world.fields("free", "GuiLayout").get("width"), 68);
  assert.equal(world.fields("free", "GuiLayout").get("height"), 40);
  assert.equal(world.fields("free", "GuiBehavior").get("enabled"), true);
  assert.equal(world.skin("docked"), "dockedIconAmber");
  assert.equal(world.skin("off"), "secondaryIconAmber");
  assert.equal(world.fields("off", "GuiBehavior").get("enabled"), false);
  // The docked amber look is the amber secondary look with square corners.
  assert.deepEqual(themeRows(world, "dockedIconAmber").rows, [
    [
      0,
      {
        part: PART.background,
        corner_cut: [0, 0, 0, 0],
        border_color: TOKENS.amber,
      },
    ],
  ]);
});

const COLUMNS: readonly DataGridColumn[] = [
  { key: "node", title: "NODE", width: 100 },
  { key: "signal", title: "SIGNAL", width: 96, align: "end" },
  { key: "status", title: "STATUS" },
];

const record = (node: string, signal: string, status: string): DataGridRow => ({
  key: node.toLowerCase(),
  cells: { node, signal, status },
});

const ROWS = [
  record("Alpha", "65%", "Online"),
  record("Bravo", "42%", "Standby"),
  record("Charlie", "88%", "Online"),
];

const grid = (props: Partial<DataGridProps>) =>
  h(DataGrid, {
    id: "grid",
    columns: COLUMNS,
    rows: ROWS,
    ...props,
  } as DataGridProps);

test("DataGrid lays out header, rows and lines; rows are Buttons the application selects", async () => {
  const pressed: string[] = [];
  const requested: unknown[] = [];
  const { world, root, draw } = await render(
    grid({
      sort: { column: "signal", direction: "descending" },
      selected: "bravo",
      focusedCell: { row: "bravo", column: "signal" },
      onRowPress: (key) => pressed.push(key),
      onRowContextMenu: (key, event) => requested.push([key, event.point]),
      footer: "1-3 of 3",
    }),
  );
  // The grid holds its rows: header, three rows and the footer line.
  assert.equal(world.fields("grid", "GuiLayout").get("height"), 36 * 4 + 24);
  assert.deepEqual(world.children("grid"), ["grid/table", "grid/footer"]);
  assert.deepEqual(world.children("grid/table"), [
    "grid/lines",
    "grid/header",
    "grid/body",
    "grid/bottom-line",
  ]);
  assert.equal(world.skin("grid/bottom-line"), "quiet");
  assert.equal(world.fields("grid/bottom-line", "GuiLayout").get("align_y"), 1);

  // Column lines once for the table, centred on each inner boundary; columns
  // take their width or share the rest.
  const lines = world.fields("grid/lines", "GuiLayout");
  assert.equal(lines.get("padding_left"), 4);
  assert.equal(lines.get("padding_right"), 0);
  assert.equal(world.fields("grid/lines/node", "GuiLayout").get("width"), 100);
  assert.equal(world.fields("grid/lines/status", "GuiLayout").get("flex"), 1);
  assert.deepEqual(world.children("grid/lines/status"), []);
  assert.equal(world.skin("grid/lines/node/line"), "quiet");
  const line = world.fields("grid/lines/node/line", "GuiLayout");
  assert.equal(line.get("width"), 1.25);
  assert.equal(line.get("margin_right"), -0.625);

  // The header: small accent titles, all at the start, and the sort marker.
  assert.deepEqual(world.tone("grid/header/signal/text"), TOKENS.accent);
  assert.equal(
    world.fields("grid/header/signal/text", "CanvasText").get("font_size"),
    13,
  );
  assert.equal(
    world.fields("grid/header/signal/label", "GuiLayout").get("align_x"),
    -1,
  );
  assert.equal(
    world.fields("grid/header/signal/sort", "CanvasText").get("text"),
    GUI_KIT_ICONS.sortDescending,
  );
  near(
    world.fields("grid/header/signal/sort", "GuiLayout").get("margin_left"),
    4,
  );
  assert.equal(world.entities.has("grid/header/node/sort"), false);

  // Rows: docked Buttons the row height tall, the selected one selected;
  // numbers end their cells.
  assert.deepEqual(world.children("grid/body"), [
    "grid/row/alpha",
    "grid/row/bravo",
    "grid/row/charlie",
  ]);
  assert.equal(world.skin("grid/row/bravo"), "gridRow");
  assert.equal(world.fields("grid/row/bravo", "GuiLayout").get("height"), 36);
  assert.equal(
    world.fields("grid/row/bravo", "GuiButton").get("selected"),
    true,
  );
  assert.equal(
    world.fields("grid/row/alpha", "GuiButton").get("selected"),
    false,
  );
  assert.equal(
    world.entity("grid/row/alpha").components.has("GuiBehavior"),
    false,
  );
  assert.deepEqual(world.children("grid/row/bravo"), [
    "grid/row/bravo/cells",
    "grid/row/bravo/line",
  ]);
  const cells = world.fields("grid/row/bravo/cells", "GuiLayout");
  assert.equal(cells.get("padding_left"), 4);
  assert.equal(cells.get("padding_bottom"), 1.25);
  assert.equal(
    world.fields("grid/row/bravo/signal", "GuiLayout").get("width"),
    96,
  );
  const end = world.fields("grid/row/bravo/signal/label", "GuiLayout");
  assert.equal(end.get("align_x"), 1);
  assert.equal(end.get("margin_right"), 16);
  const start = world.fields("grid/row/bravo/node/label", "GuiLayout");
  assert.equal(start.get("align_x"), -1);
  assert.equal(start.get("margin_left"), 16);
  assert.deepEqual(world.tone("grid/row/bravo/node/text"), TOKENS.text);
  assert.equal(
    world.fields("grid/row/bravo/node/text", "CanvasText").get("font_size"),
    16,
  );

  // The focused cell's edge sits on its four lines.
  assert.equal(world.skin("grid/row/bravo/signal/focus"), "cellFocus");
  const focus = world.fields("grid/row/bravo/signal/focus", "GuiLayout");
  assert.equal(focus.get("margin_left"), -0.75);
  assert.equal(focus.get("margin_right"), -0.75);
  assert.equal(focus.get("margin_top"), -1.375);
  assert.equal(world.entities.has("grid/row/alpha/signal/focus"), false);

  // The row look: nothing at rest, a legible press, and the selected row's
  // tint with the accent bar over the first line.
  const rows = new Map(
    themeRows(world, "gridRow").rows.map(([, row]) => [row.part, row]),
  );
  assert.deepEqual(rows.get(PART.background), {
    part: PART.background,
    color: [0, 0, 0, 0],
    border_width: 0,
    corner_cut: [0, 0, 0, 0],
  });
  assert.deepEqual(rows.get(PRESSED), { part: PRESSED, color: [0, 0, 0, 0] });
  for (const state of [STATE.idle, STATE.hovered, STATE.pressed])
    assert.deepEqual(rows.get(PART.background + state + CHECKED), {
      part: PART.background + state + CHECKED,
      fill_mode: 1,
      gradient_start: [4.625, 0],
      gradient_end: [4.635, 0],
      gradient_color0: TOKENS.accent,
      gradient_color1: TOKENS.rowTint,
    });

  // The footer's small text at the cell inset.
  assert.equal(
    world.fields("grid/footer/text", "CanvasText").get("text"),
    "1-3 of 3",
  );
  assert.equal(
    world.fields("grid/footer", "GuiLayout").get("padding_left"),
    20,
  );

  // A press names its row; the application owns the selection.
  world.effect("grid/row/charlie", { kind: "pressed" });
  await settle(root);
  assert.deepEqual(pressed, ["charlie"]);
  // A context request names its row and keeps its point.
  world.effect("grid/row/alpha", { kind: "contextRequested", point: [40, 70] });
  await settle(root);
  assert.deepEqual(requested, [["alpha", [40, 70]]]);
  assert.deepEqual(pressed, ["charlie"]);
  assert.equal(
    world.fields("grid/row/bravo", "GuiButton").get("selected"),
    true,
  );

  // Rows that do not take focus, for a grid a group drives.
  await draw(grid({ focusableRows: false }));
  assert.equal(
    world.fields("grid/row/alpha", "GuiBehavior").get("focusable"),
    false,
  );
  assert.equal(
    world.fields("grid/row/bravo", "GuiButton").get("selected"),
    false,
  );
  assert.equal(world.entities.has("grid/footer"), false);
  assert.equal(world.fields("grid", "GuiLayout").get("height"), 36 * 4);

  // A grid that flexes takes its container's height instead.
  const { world: flexed } = await render(grid({ layout: { flex: 1 } }));
  assert.equal(flexed.fields("grid", "GuiLayout").get("height"), -1);
  assert.equal(flexed.fields("grid", "GuiLayout").get("flex"), 1);
});

test("DataGrid preserves row identities across fresh snapshots, cell edits and callback replacements", async (t) => {
  const world = new KitWorld();
  const root = createRoot(world);
  t.after(() => root.unmount());
  const provider = {
    id: "ipp-kit",
    contract: contract(),
    skin: skinFixture(),
    font: FONT,
    fontSize: 16,
  };
  const presses: string[] = [];
  const first = (key: string) => presses.push("first/" + key);
  const latest = (key: string) => presses.push("latest/" + key);
  const draw = (signal: string, onRowPress = first) =>
    root.render(
      h(
        GuiKit,
        provider,
        h(
          Entity,
          { id: "panel" },
          h(
            Children,
            null,
            grid({
              rows: [
                record("Alpha", signal, "Online"),
                record("Bravo", "42%", "Standby"),
              ],
              onRowPress,
            }),
          ),
        ),
      ),
    );
  await draw("65%");
  await settle(root);
  const alpha = world.entity("grid/row/alpha");
  const bravo = world.entity("grid/row/bravo");
  const batch = t.mock.method(world, "batch");
  await draw("66%");
  assert.equal(world.entity("grid/row/alpha"), alpha);
  assert.equal(world.entity("grid/row/bravo"), bravo);
  assert.equal(
    world.fields("grid/row/alpha/signal/text", "CanvasText").get("text"),
    "66%",
  );
  assert.deepEqual(
    batch.mock.calls.flatMap(({ arguments: [operations] }) =>
      operations.map(({ kind }) => kind),
    ),
    ["setField"],
  );
  await draw("66%", latest);
  world.effect("grid/row/bravo", { kind: "pressed" });
  await settle(root);
  assert.deepEqual(presses, ["latest/bravo"]);
  assert.equal(batch.mock.callCount(), 1);
});

test("DataGrid describes only changing text inside refreshed rows", async (t) => {
  const world = new KitWorld();
  const root = createRoot(world);
  t.after(() => root.unmount());
  const provider = {
    id: "ipp-kit",
    contract: contract(),
    skin: skinFixture(),
    font: FONT,
    fontSize: 16,
  };
  const columns = Array.from({ length: 5 }, (_, i) => ({
    key: String(i),
    title: String(i),
  }));
  const draw = async (version: number, special = false) => {
    const rows = Array.from({ length: 24 }, (_, row) => ({
      key: String(row),
      cells: Object.fromEntries(
        columns.map(({ key }) => [
          key,
          special && row === 7 && key === "2"
            ? "changed"
            : `${row}/${key}/${version}`,
        ]),
      ),
    }));
    const before = commitCounters.described;
    await root.render(
      h(
        GuiKit,
        provider,
        h(Entity, { id: "panel" }, h(Children, null, grid({ rows, columns }))),
      ),
    );
    return commitCounters.described - before;
  };
  await draw(0);
  await settle(root);
  const batch = t.mock.method(world, "batch");
  const unchanged = await draw(0);
  assert.equal(batch.mock.callCount(), 0);

  assert.equal(await draw(1), unchanged + 120);
  assert.equal(batch.mock.callCount(), 1);
  assert.equal(batch.mock.calls[0]!.arguments[0].length, 120);
  for (let row = 0; row < 24; row++) {
    for (const { key } of columns) {
      assert.equal(
        world.fields(`grid/row/${row}/${key}/text`, "CanvasText").get("text"),
        `${row}/${key}/1`,
      );
    }
  }

  assert.equal(await draw(1, true), unchanged + 1);
  assert.equal(batch.mock.callCount(), 2);
  assert.equal(batch.mock.calls[1]!.arguments[0].length, 1);
  assert.equal(
    world.fields("grid/row/7/2/text", "CanvasText").get("text"),
    "changed",
  );
});

test("DataGrid scrolls, virtualises, edits a cell and shows the empty state", async () => {
  const many = Array.from({ length: 9 }, (_, index) =>
    record(`Node${index}`, `${index}%`, "Online"),
  );
  const scrollHandles: unknown[] = [];
  const { world, root, draw } = await render(
    grid({
      rows: many,
      scroll: true,
      scrollRef: (handle) => {
        if (handle) scrollHandles.push(handle);
      },
      layout: { height: 200 },
    }),
  );
  // The body's ScrollView hands its handle to the application.
  await settle(root);
  assert.equal(scrollHandles.length > 0, true);
  // A scrolling body takes the height it is given and keeps its bar in a
  // column of its own after the last column.
  assert.equal(world.fields("grid", "GuiLayout").get("height"), 200);
  const body = world.fields("grid/body", "GuiScrollView");
  assert.equal(body.get("bar_thickness"), 8);
  assert.equal(body.get("bar_inset"), 8);
  assert.equal(body.get("bar_end_inset"), 0);
  assert.equal(world.skin("grid/body"), "gridBody");
  assert.equal(
    world.fields("grid/body/rows", "GuiLayout").get("padding_right"),
    24,
  );
  assert.equal(world.children("grid/body/rows").length, 9);
  assert.equal(
    world.fields("grid/lines", "GuiLayout").get("padding_right"),
    24,
  );
  assert.equal(world.children("grid/lines/status").length, 2);
  assert.equal(
    world.fields("grid/header/cells", "GuiLayout").get("padding_right"),
    24,
  );
  assert.equal(
    world.fields("grid/row/node0/cells", "GuiLayout").get("padding_right"),
    0,
  );
  assert.equal(
    world.fields("grid/bottom-line", "GuiLayout").get("margin_right"),
    24,
  );
  const gridBody = new Map(
    themeRows(world, "gridBody").rows.map(([, row]) => [row.part, row]),
  );
  assert.deepEqual(gridBody.get(PART.background), {
    part: PART.background,
    border_width: 0,
    color: [0, 0, 0, 0],
  });

  // A virtual list realises the rows the runtime asks for, the row height each.
  await draw(
    h(DataGrid, {
      id: "grid",
      columns: COLUMNS,
      rowCount: 500,
      row: (index: number) => record(`Node${index}`, "1%", "Online"),
      layout: { height: 200 },
    }),
  );
  const list = world.fields("grid/body", "GuiVirtualList");
  assert.equal(list.get("item_count"), 500);
  assert.equal(list.get("item_extent"), 36);
  assert.equal(list.get("bar_inset"), 8);

  // The editing cell holds a text input in the square text input look that
  // takes focus when it appears; Enter reports its text.
  const edits: unknown[] = [];
  await draw(
    grid({
      editingCell: { row: "bravo", column: "signal" },
      onCellEdit: (cell, text) => edits.push(cell, text),
    }),
  );
  await settle(root);
  assert.equal(world.entities.has("grid/row/bravo/signal/text"), false);
  assert.equal(world.skin("grid/row/bravo/signal/editor"), "cellEditor");
  assert.equal(
    world.fields("grid/row/bravo/signal/editor", "GuiTextInput").get("text"),
    "42%",
  );
  assert.deepEqual(world.actions, [
    ["grid/row/bravo/signal/editor", { kind: "focus" }],
  ]);
  assert.deepEqual(themeRows(world, "cellEditor").rows, [
    [0, { part: PART.background, corner_cut: [0, 0, 0, 0] }],
  ]);
  world.effect(
    "grid/row/bravo/signal/editor",
    { kind: "submitted", text: "41%" },
    "GuiTextInput",
  );
  await settle(root);
  assert.deepEqual(edits, [{ row: "bravo", column: "signal" }, "41%"]);

  // Without rows the body shows the empty state, as tall as it needs.
  await draw(grid({ rows: [], scroll: true, emptyText: "No nodes" }));
  assert.deepEqual(world.children("grid/body"), ["grid/body/empty"]);
  assert.equal(
    world.fields("grid/body/empty/text", "CanvasText").get("text"),
    "No nodes",
  );
  assert.equal(world.fields("grid", "GuiLayout").get("height"), 36 + 40 + 32);
  assert.equal(world.fields("grid/lines", "GuiLayout").get("padding_right"), 0);
  const empty = world.fields("grid/body", "GuiLayout");
  assert.deepEqual(
    ["top", "right", "bottom", "left"].map((side) =>
      empty.get(`padding_${side}`),
    ),
    [16, 16, 16, 4 + 16],
  );

  // Rows that replace the empty state lose its inset: the body is the same
  // entity, and its row forms name their padding as well.
  for (const scroll of [false, true]) {
    await draw(grid({ rows: [], scroll }));
    await draw(grid({ scroll }));
    const rows = world.fields("grid/body", "GuiLayout");
    assert.deepEqual(
      ["top", "right", "bottom", "left"].map((side) =>
        rows.get(`padding_${side}`),
      ),
      [0, 0, 0, 0],
      scroll ? "scrolled rows" : "rows",
    );
    assert.equal(rows.get("margin_top"), 36);
  }
});

test("padded panel content and explicit framed bodies preserve identities when layout intent changes", async () => {
  const scene = (framed: boolean) =>
    h(
      Panel,
      {
        id: "content-panel",
        width: 320,
        gap: framed ? 0 : 6,
        ...(framed
          ? {
              padding: 0,
              height: 140,
              fitHeight: false,
              layout: { padding_right: 3 },
            }
          : {}),
      },
      h(PanelHeader, { id: "content-panel/header", title: "Header" }),
      h(
        PanelBody,
        { id: "content-panel/body", ...(framed ? { padding: 0, gap: 0 } : {}) },
        h(TextLine, { id: "content-panel/text", text: "Body" }),
      ),
    );
  const { world, draw } = await render(scene(false), { fontSize: 32 });
  const panel = world.entity("content-panel");
  const body = world.entity("content-panel/body");
  const fields = (id: string) => world.fields(id, "GuiLayout");
  assert.equal(fields("content-panel").get("width"), 320);
  assert.equal(fields("content-panel").get("fit_height"), true);
  assert.equal(fields("content-panel").get("height"), -1);
  assert.equal(fields("content-panel").get("gap"), 6);
  assert.equal(fields("content-panel/body").get("gap"), TOKENS.inset * 2);
  assert.deepEqual(world.children("content-panel"), [
    "content-panel/header",
    "content-panel/body",
  ]);
  assert.deepEqual(world.children("content-panel/body"), [
    "content-panel/text",
  ]);
  for (const id of ["content-panel", "content-panel/body"])
    for (const side of ["top", "right", "bottom", "left"])
      assert.equal(
        fields(id).get(`padding_${side}`),
        id === "content-panel" ? 0 : TOKENS.inset * 2,
      );
  await draw(scene(true));
  assert.equal(world.entity("content-panel"), panel);
  assert.equal(world.entity("content-panel/body"), body);
  assert.equal(fields("content-panel").get("height"), 140);
  assert.equal(fields("content-panel").get("fit_height"), false);
  assert.equal(fields("content-panel").get("padding_left"), 0);
  assert.equal(fields("content-panel").get("padding_top"), 0);
  assert.equal(
    fields("content-panel").get("padding_right"),
    3,
    "raw per-side padding wins over named zero padding",
  );
  assert.equal(fields("content-panel/body").get("padding_left"), 0);
  assert.equal(fields("content-panel/body").get("gap"), 0);
  await draw(scene(false));
  assert.equal(fields("content-panel").get("height"), -1);
  assert.equal(fields("content-panel").get("fit_height"), true);
  assert.equal(fields("content-panel").get("padding_right"), 0);
  assert.equal(
    fields("content-panel/body").get("padding_left"),
    TOKENS.inset * 2,
  );
  assert.equal(fields("content-panel/body").get("gap"), TOKENS.inset * 2);
});

test("Window stacks scroll a bounded set behind a pinned surface", () => {
  const windows = ["a", "b", "c", "d", "e"].map((id) => ({ id }));
  const options = {
    windows,
    front: "b",
    x: 1,
    y: 1,
    z: 2,
    width: 8,
    height: 6,
    unitsPerMetre: 60,
    behind: 2,
    headerHeight: 36,
    depthStep: 0.25,
    sideStep: 0.25,
  };
  const first = windowStackLayout({ ...options, position: 0.3 });
  assert.equal(first.position, 0.3);
  assert.equal(first.max, 2);
  assert.deepEqual(
    first.slots.map(({ window, depth, x, y, z }) => [
      window.id,
      depth,
      x,
      y,
      z,
    ]),
    [
      ["c", 2, 1.5, 2.2, 1.5],
      ["a", 1, 1.25, 1.6, 1.75],
      ["b", 0, 1, 1, 2],
    ],
  );
  const end = windowStackLayout({ ...options, position: 100 });
  assert.equal(end.position, 2);
  assert.deepEqual(
    end.slots.map((s) => s.window.id),
    ["e", "d", "b"],
  );
  assert.deepEqual(end.slots.at(-1), first.slots.at(-1));
  const pick = windowStackLayout({ ...options, front: "e", position: -2 });
  assert.equal(pick.position, 0);
  assert.equal(pick.slots.at(-1)?.window, windows[4]);
  assert.deepEqual(windowStackLayout({ ...options, windows: [] }).slots, []);
  assert.throws(
    () => windowStackLayout({ ...options, front: "missing" }),
    RangeError,
  );
  assert.throws(
    () => windowStackLayout({ ...options, windows: [...windows, ...windows] }),
    RangeError,
  );
  assert.throws(
    () => windowStackLayout({ ...options, depthStep: 0 }),
    RangeError,
  );
});

test("Window header keeps its status beside a clipped title and the rail starts below it", async () => {
  const { world } = await render([
    h(WindowHeader, {
      key: "a",
      id: "head",
      title: "A long title",
      width: 240,
      height: 36,
      status: { label: "Running", tone: "accent" },
    }),
    h(
      WindowSidebar,
      { key: "b", id: "rail", top: 36, width: 48, height: 220 },
      h(WindowControl, { id: "close", kind: "close" }),
    ),
    h(WindowSidebar, {
      key: "c",
      id: "compact",
      top: 36,
      width: 220,
      height: 48,
      horizontal: true,
    }),
  ]);
  assert.equal(world.fields("head/title", "GuiLayout").get("clip"), true);
  assert.equal(
    world.fields("head/status", "CanvasText").get("text"),
    "Running",
  );
  assert.equal(
    world.fields("head", "GuiBehavior").get("semantic_label"),
    "A long title, Running",
  );
  assert.equal(world.fields("rail", "CanvasStyle").get("y"), 36);
  assert.equal(world.fields("rail", "GuiLayout").get("kind"), 2);
  assert.equal(world.fields("compact", "GuiLayout").get("kind"), 1);
  assert.deepEqual(world.children("rail"), ["close"]);
});
