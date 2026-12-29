import { readFile } from "node:fs/promises";
import { join } from "node:path";
import type * as Generated from "@ipp/host-contract";
import type {
  Client,
  Command,
  DatasetProducer,
  PickingWorldClient,
  PresentationView,
} from "@ipp/client";
import {
  Children,
  Entity,
  Resources,
  createRoot,
  signal,
  type Signal,
  type ReactWorldClient,
} from "@ipp/react";
import { Box, Layout, Style } from "@ipp/react/gui";
import {
  Label,
  TextField,
  useLabelTarget,
  FileInput,
  Row,
  Column,
  TextLine,
  GuiKit,
  Panel as Frame,
  PanelHeader,
  ProgressBar,
  ScrollArea,
  StatusBadge,
} from "@ipp/react/gui-kit";
import type { ClientContext } from "../../../tools/shared-host/client.js";
import {
  aliasId,
  componentFields,
  createEntity,
  insertComponent,
  successfulBatch,
} from "../../fixtures/commands.js";
import {
  ATTACHMENTS,
  SCENE,
  SURFACE,
  selectSystems,
} from "../../fixtures/system-selections.js";
import { readings, readingId, bindReadings } from "./gui-orbit-telemetry.js";
import { buildRoom } from "./gui-orbit-scene.js";
import { BoardAssets, boardFont } from "./gui-board.js";
import type { BoardCase } from "./gui-cases.js";
import { BoardChart, ChartColumns, type GuiChartId } from "./gui-charts.js";
import { boardFontSize } from "./gui-react-updates.js";
import {
  benchmarkSkin,
  boardSystems,
  publishCharts,
  readyBoard,
} from "./gui-rendering.js";
import {
  cameraPose,
  captionHeight,
  fov,
  panels,
  panelSize,
  screen,
  units,
  type Panel,
} from "./gui-orbit-layout.js";

const titles = [
  "Receiver controls",
  "Operator log",
  "Calibration",
  "Routing",
  "Workspace",
  "Network",
  "Schedule",
  "Station tools",
  "System health",
  "Waveform",
  "Live traces",
  "Channel mix",
];
const log = (
  <ScrollArea height={58}>
    {Array.from({ length: 32 }, (_, i) => (
      <TextLine
        key={i}
        text={"08:" + String(i + 10) + "   Station " + (i % 8) + "   Online"}
      />
    ))}
  </ScrollArea>
);

function Telemetry({
  panel,
  values,
}: {
  panel: Panel;
  values: (string | Signal<string>)[];
}) {
  const rows = panel.rows;
  if (rows < 2) return null;
  return (
    <Entity id="channels">
      <Layout kind={3} width={panelSize} height={panelSize} />
      <Children>
        <Column
          gap={0}
          width={520}
          layout={{
            margin_left: 16,
            margin_top: panel.table,
            align_x: -1,
            align_y: -1,
          }}
        >
          {Array.from({ length: rows }, (_, i) => {
            const start = 1 + (i - 1) * 5;
            const fields =
              i === 0
                ? ["CHANNEL", "RATE", "JITTER", "QUEUE", "SIGNAL", "DELAY"]
                : [
                    "Node " + String(panel.index * 20 + i).padStart(3, "0"),
                    ...values.slice(start, start + 5),
                  ];
            return (
              <Row key={i} width={520} gap={0} height={18}>
                {fields.map((text, k) => (
                  <TextLine
                    key={k}
                    {...(i && k ? { id: readingId(start + k - 1) } : {})}
                    width={86}
                    height={18}
                    text={text}
                    tone={i === 0 || k === 4 ? "accent" : "text"}
                  />
                ))}
              </Row>
            );
          })}
        </Column>
      </Children>
    </Entity>
  );
}

function Operator() {
  const { target, ref } = useLabelTarget();
  return (
    <Row>
      <Label target={target} text="Operator" required />
      <TextField ref={ref} defaultValue="Riley" />
    </Row>
  );
}

const file = (
  <FileInput
    label="Choose log file"
    adapter={{
      capabilities: { choose: true, drop: false, paste: false },
      choose: async () => [
        { id: "run", name: "run.log", size: 256, type: "text/plain" },
      ],
    }}
  />
);

const captions: Record<string, string> = {
  "glass-panel": "Receiver details",
  button: "Open link",
  "secondary-button": "Close link",
  checkbox: "Recorder",
  switch: "Live feed",
  "segmented-control": "Active station",
  "toggle-group": "Station filters",
  "radio-group": "Backup receiver",
  toggle: "Map orientation",
  icons: "Status indicators",
};
function caption(id: string) {
  return (
    captions[id] ?? id[0]!.toUpperCase() + id.slice(1).replaceAll("-", " ")
  );
}

function controls(
  p: Panel,
  contract: typeof Generated,
  sources: Map<string, string>,
) {
  return (
    <>
      <Entity id="layout">
        <Layout kind={3} width={panelSize} height={panelSize} />
        <Children>
          {p.cells.map((c) => (
            <Column
              key={c.id}
              id={"cell-" + c.id}
              width={c.width}
              height={c.height + captionHeight}
              gap={0}
              alignX="start"
              alignY="start"
              layout={{
                clip: true,
                margin_left: c.x,
                margin_top: c.y,
                align_x: -1,
                align_y: -1,
              }}
            >
              <TextLine
                text={caption(c.id)}
                height={captionHeight}
                tone="accent"
              />
              {c.id === "scroll-area" ? (
                log
              ) : c.id === "file-input" ? (
                file
              ) : c.id === "label" ? (
                <Operator />
              ) : c.id === "glass-panel" ? (
                <Frame width={202} height={130} padding="inset" gap="label">
                  <TextLine text="North terminal" />
                  <StatusBadge label="Connected" status="active" />
                  <ProgressBar label="Signal quality" value={0.82} />
                </Frame>
              ) : (
                c.body
              )}
            </Column>
          ))}
        </Children>
      </Entity>
      {p.cells
        .filter((c) => c.family === "charts")
        .map((c) => (
          <BoardChart
            key={c.id}
            id={c.id as GuiChartId}
            contract={contract}
            source={sources.get(c.id)!}
            x={c.x}
            y={c.y + captionHeight}
            width={c.width}
            height={c.height}
          />
        ))}
    </>
  );
}

export async function openOrbit(
  context: ClientContext,
  theme: BoardCase["theme"],
  font: Uint8Array<ArrayBuffer>,
  updates: "react" | "direct" | "bindings",
) {
  const { host } = context;
  const contract = context.contract as unknown as typeof Generated;
  const skin = benchmarkSkin(theme, contract);
  const wave = Uint8Array.from(
    await readFile(
      join(context.assetRoot, "gui-benchmark-drawings/waveform.ippd"),
    ),
  );
  const releases: (() => Promise<unknown> | void)[] = [];
  async function close() {
    const errors = [];
    for (const release of releases.reverse())
      try {
        await release();
      } catch (error) {
        errors.push(error);
      }
    if (errors.length) throw new AggregateError(errors, "Orbit cleanup failed");
  }
  const errors: Error[] = [];
  async function mount(p: Panel) {
    const producers: DatasetProducer[] = [];
    const sources = new Map<string, string>();
    releases.push(() =>
      Promise.all(producers.map((d) => host.datasets.destroy(d))),
    );
    await publishCharts(host, p.name, p.cells, producers, sources);
    const world = await host.createWorld({
      temporary: true,
      symbolicId: context.name + "/" + p.name,
      canvas: { extent: [panelSize, panelSize], unitsPerMetre: units },
      selectedSystems: boardSystems,
    });
    releases.push(() => host.destroyWorld(world.reference));
    const client = await host.openWorld(world.reference);
    releases.push(() => client.close());
    const root = createRoot(client as unknown as ReactWorldClient, {
      onError: (e) => errors.push(e),
    });
    releases.push(() => root.unmount());
    const board = controls(p, contract, sources);
    const assets = (
      <Resources>
        <BoardAssets font={font} wave={wave} />
        {sources.size > 0 && <ChartColumns contract={contract} />}
      </Resources>
    );
    // Keep the expensive instrument subtree mounted and focused across telemetry edits.
    const bindings =
      updates === "bindings"
        ? readings(p, 0).map((value) => signal(value))
        : undefined;
    const render = (tick: number) => {
      const values = bindings ?? readings(p, tick);
      return root.render(
        <>
          {assets}
          <Entity id="backplate">
            <Style red={0.016} green={0.024} blue={0.042} />
            <Box width={panelSize} height={panelSize} />
          </Entity>
          <GuiKit
            skin={skin}
            contract={contract}
            font={boardFont}
            fontSize={boardFontSize}
            reducedMotion
          >
            <Frame width={panelSize} height={panelSize} padding={0}>
              <PanelHeader
                title={
                  String(p.index + 1).padStart(2, "0") +
                  "   /   " +
                  titles[p.index]
                }
              >
                <TextLine id={readingId(0)} text={values[0]!} tone="accent" />
              </PanelHeader>
            </Frame>
            {board}
            <Telemetry panel={p} values={values} />
          </GuiKit>
        </>,
      );
    };
    await render(0);
    let update = bindings
      ? (tick: number) => {
          const values = readings(p, tick);
          for (let i = 0; i < bindings.length; i++)
            bindings[i]!.value = values[i]!;
          return root.flushBindings();
        }
      : render;
    return {
      p,
      client,
      world,
      update: (tick: number) => update(tick),
      async ready() {
        await readyBoard(host, client, root, errors, sources, p.name);
        // Initial resource preparation can postpone the first mount.
        if (updates === "direct") update = await bindReadings(client, p);
      },
    };
  }
  try {
    const stations: Awaited<ReturnType<typeof mount>>[] = [];
    for (const p of panels) stations.push(await mount(p));
    const parent = await host.createWorld({
      temporary: true,
      selectedSystems: selectSystems(ATTACHMENTS, SCENE, SURFACE),
    });
    releases.push(() => host.destroyWorld(parent.reference));
    const scene = await host.openWorld(parent.reference);
    releases.push(() => scene.close());
    const lights = await buildRoom(scene, contract);
    const camera = { kind: "alias", alias: 1 } as const;
    const commands: Command[] = [
      createEntity(1, "orbit-camera"),
      insertComponent(scene, "Transform", camera, cameraPose(0)),
      insertComponent(scene, "Camera", camera, {
        projection: 0,
        fov_y: fov,
        near: 0.1,
        far: 50,
      }),
    ];
    const attachment = scene.components.WorldAttachment!;
    const half = panelSize / (2 * units);
    const geometry = contract.encodeBoundingShape({
      type: "box",
      min: [-half, -half, -0.005],
      max: [half, half, 0.005],
    });
    for (const { p, world } of stations) {
      const alias = p.index + 2;
      const entity = { kind: "alias", alias } as const;
      commands.push(
        createEntity(alias, p.name),
        insertComponent(scene, "Transform", entity, {
          x: p.x,
          y: p.y,
          z: p.z,
          qy: Math.sin(p.yaw / 2),
          qw: Math.cos(p.yaw / 2),
        }),
        insertComponent(scene, "FlatSurface", entity, {
          width: 2 * half,
          height: 2 * half,
          layer_spacing: 0,
        }),
        insertComponent(scene, "PickingGeometry", entity, { geometry }),
        insertComponent(scene, "SurfaceCache", entity, {
          direct_distance: 1000,
          resolution_scale: 1,
          max_refresh_hz: 240,
        }),
        {
          kind: "insertComponent",
          entity,
          component: attachment.id,
          fields: [
            {
              offset: attachment.fields.mode!.offset,
              value: { kind: "u32", value: 1 },
            },
            {
              offset: attachment.fields.child!.offset,
              value: { kind: "world", value: world.reference },
            },
          ],
        },
      );
    }
    const result = successfulBatch(await scene.batch(commands));
    const ids = stations.map(({ p }) => aliasId(result, p.index + 2));
    const id = aliasId(result, 1);
    const output = await host.bindOutput(parent.reference, id, "camera");
    const binding = await host.setRootOutput(output, screen);
    releases.push(() => host.clearRootOutput(binding));
    const wide = contract.encodeBoundingShape({
      type: "box",
      min: [-100, -100, -100],
      max: [100, 100, 100],
    });
    return {
      binding,
      stations,
      lights,
      controlHeight:
        (skin.tokens.controlHeight * boardFontSize) / skin.tokens.em,
      ids,
      close,
      async ready() {
        await Promise.all(stations.map((s) => s.ready()));
      },
      async bounds(broad: boolean) {
        successfulBatch(
          await scene.batch(
            ids.map((id) =>
              broad
                ? insertComponent(
                    scene,
                    "BoundingGeometry",
                    { kind: "handle", id },
                    { geometry: wide },
                  )
                : {
                    kind: "removeComponent",
                    entity: { kind: "handle", id },
                    component: scene.components.BoundingGeometry!.id,
                  },
            ),
          ),
        );
      },
      async move(degrees: number, tick?: number) {
        const fields = componentFields(scene, "Transform", cameraPose(degrees));
        await Promise.all([
          ...(tick === undefined ? [] : stations.map((s) => s.update(tick))),
          scene
            .batch(
              fields.map((field) => ({
                kind: "setField",
                entity: { kind: "handle", id },
                component: scene.components.Transform!.id,
                field,
              })),
            )
            .then(successfulBatch),
        ]);
        if (errors.length) throw errors[0];
      },
      pick(view: PresentationView, x: number, y: number) {
        return (scene as PickingWorldClient).query({
          type: "GeometryPickQuery",
          view: { kind: "bound", binding: view.binding },
          x,
          y,
        });
      },
    };
  } catch (error) {
    await close();
    throw error;
  }
}
export type Orbit = Awaited<ReturnType<typeof openOrbit>>;
export type Station = { p: Panel; client: Client };
