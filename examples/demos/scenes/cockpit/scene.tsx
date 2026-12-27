import { startBrowserTerminal, type BrowserTerminal } from "@ipp/terminal";
import { GALLERY_RUNTIME } from "../../shared/runtime.js";
import type { GalleryDiagnosticsMonitor } from "../../frame-rate.js";
import type { FrameRateContract } from "../../frame-rate-panel.js";
import type {
  AnimationWorldClient,
  AnimationMotionControl,
  PickingWorldClient,
  CameraWorldClient,
  Client,
  WorldReference,
  GuiTarget,
  LifecycleTargetWatch,
} from "@ipp/client";
import {
  CanvasWorld,
  Children,
  CylinderSurface,
  Entity,
  FlatSurface,
  Transform,
  type CanvasWorldHandle,
} from "@ipp/react";
import { mountGalleryScene } from "../../shared/scene-mount.js";
import type {
  GalleryOptions,
  GallerySceneDefinition,
  GallerySceneContext,
  GallerySceneMount,
} from "../../shared/scene.js";
import {
  COCKPIT_DEFAULTS,
  COCKPIT_SCREEN_DISTANCE,
  COCKPIT_PANE_COUNT,
  cockpitOptions,
  type CockpitOptions,
} from "./options.js";
import { CockpitControls, CockpitPane, PANEL_DENSITY } from "./panels.js";
import { CockpitSkin } from "./skin.js";
import { DEMO_FONT_RESOURCES, DEMO_ICON_FONT } from "../../shared/fonts.js";
import type { GuiKitContract } from "@ipp/react/gui-kit";
import { initializeCamera, setCameraPose } from "../../shared/camera.js";
import { GALLERY_SYSTEMS } from "../../shared/scene.js";
import {
  carouselScreenMounts,
  readPose,
  TRANSFORM_FIELDS,
  PANEL_WIDTH,
} from "./placement.js";

import {
  CarouselRotation,
  CarouselQuality,
  CAROUSEL_ASSET,
  CAROUSEL_SPRING_FREQUENCY,
  CAROUSEL_SPRING_DAMPING,
  CAROUSEL_ENTITY,
  carouselStep,
} from "./carousel.js";
import { CockpitCarouselInput } from "./carousel-input.js";
import type { CockpitNavigationSource } from "./control-screen.js";
import { monitorInView } from "./monitor-visibility.js";

const PANEL_SYSTEMS = [
  "ipp.animation",
  "ipp.asset-dependencies",
  "ipp.lifecycle-publisher",
  "ipp.gui",
  "ipp.gui-layout",
  "ipp.canvas",
  "ipp.data-bindings",
  "ipp.plot",
] as const;
// Keep the panel height legible while leaving room to grab a neighbour.
const VERTICAL_FOV = 0.54;

function CockpitWorld({
  context,
  state,
  update,
  report,
  ready,
  startTerminal,
  monitor,
  wheelTarget,
  navigation,
}: {
  navigation: CockpitNavigationSource;
  monitor?: GalleryDiagnosticsMonitor | undefined;
  context: GallerySceneContext;
  state: CockpitOptions;
  update(patch: GalleryOptions): void | Promise<void>;
  report(error: unknown): void;
  startTerminal?: (() => Promise<void>) | undefined;
  ready(index: number, handle: CanvasWorldHandle | null): void;
  wheelTarget(
    index: number,
    role: "grip" | "content",
    target: GuiTarget | null,
  ): void;
}) {
  const contract = context.contract as unknown as GuiKitContract;
  const placements = carouselScreenMounts(state.projection);
  const transform = context.canvas.client.components.Transform!;
  const pane = (index: number) => {
    const placement = placements[index]!;
    const size = placement.extent;
    const width = size[0] * PANEL_DENSITY;
    const height = size[1] * PANEL_DENSITY;
    const name = `cockpit-screen-${index}`;
    return (
      <Entity key={name} id={name}>
        <Transform {...placement.pose} />
        <CarouselQuality
          index={index}
          navigation={navigation}
          caching={state.surfaceCaching}
          refreshHz={state.surfaceRefreshHz}
          textureSize={state.surfaceTextureSize}
        />
        {state.surface === "curved" ? (
          <CylinderSurface
            width={size[0]}
            height={size[1]}
            curvature={placement.curvature}
            layer_spacing={state.exploded ? 0.06 : 0}
          />
        ) : (
          <FlatSurface
            width={size[0]}
            height={size[1]}
            layer_spacing={state.exploded ? 0.06 : 0}
          />
        )}
        <CanvasWorld
          presentation={{ anchor: name }}
          create={{ selectedSystems: PANEL_SYSTEMS, temporary: true }}
          extent={[width, height]}
          unitsPerMetre={PANEL_DENSITY}
          ref={(handle) => ready(index, handle)}
          onReady={(handle) => ready(index, handle)}
          onError={report}
        >
          <CockpitSkin
            contract={contract}
            assets={context.assets}
            state={state}
          >
            <CockpitPane
              index={index}
              startTerminal={startTerminal}
              browserHost={context.canvas.host}
              navigation={navigation}
              wheelTarget={(role, target) => wheelTarget(index, role, target)}
              width={width}
              height={height}
              state={state}
              update={update}
              monitor={monitor}
              application={context.application}
              contract={context.contract as unknown as FrameRateContract}
            />
          </CockpitSkin>
        </CanvasWorld>
      </Entity>
    );
  };
  return (
    <Entity id={CAROUSEL_ENTITY}>
      <Transform />
      <CarouselRotation
        component={transform.id}
        offsets={["qx", "qy", "qz", "qw"].map(
          (field) => transform.fields[field]!.offset,
        )}
        step={carouselStep(placements[0]!.extent[0], state.projection)}
      />
      <Children>
        {Array.from({ length: COCKPIT_PANE_COUNT }, (_, index) => pane(index))}
      </Children>
    </Entity>
  );
}

function compact(inspection: Awaited<ReturnType<Client["inspect"]>>) {
  return {
    ...inspection,
    entities: inspection.entities.map((entity) => ({
      ...entity,
      components: entity.components.map((component) => ({
        ...component,
        fields: Object.fromEntries(
          Object.entries(component.fields).filter(
            ([, value]) => !(value instanceof Uint8Array),
          ),
        ),
        propertyDescriptors: undefined,
      })),
    })),
  };
}

async function waitResources(
  client: Client,
  signal: AbortSignal,
): Promise<void> {
  const deadline = performance.now() + 30_000;
  for (;;) {
    signal.throwIfAborted();
    const inspection = await client.inspect();
    const failed = inspection.resources.find(
      (resource) => resource.status === "failed",
    );
    if (failed)
      throw new Error(
        `Cockpit resource failed: ${failed.source}: ${failed.error}`,
      );
    if (inspection.resources.every((resource) => resource.status === "loaded"))
      return;
    if (performance.now() > deadline)
      throw new Error("Cockpit resource readiness timed out");
    await new Promise<void>((resolve) => setTimeout(resolve, 25));
  }
}

export const cockpitScene: GallerySceneDefinition = {
  id: "cockpit",
  label: "Floating panels",
  shortLabel: "Panels",
  description:
    "Swipe through curved controls, live performance charts, a terminal and a browser.",
  cameraNavigation: "yaw",
  controls: CockpitControls,
  defaultOptions: { ...COCKPIT_DEFAULTS },
  actions: ["carousel", "projection", "resetCamera"],
  resources: DEMO_FONT_RESOURCES,
  world: () => ({ create: { selectedSystems: GALLERY_SYSTEMS } }),
  async mount(context, options) {
    const client = context.canvas.client as CameraWorldClient &
      AnimationWorldClient &
      PickingWorldClient;
    const camera = await initializeCamera(client);
    let currentFov = VERTICAL_FOV;
    const resetCamera = () =>
      setCameraPose(
        client,
        camera,
        [0, 0, 0],
        [0, 0, -COCKPIT_DEFAULTS.projection],
        currentFov,
      );
    await resetCamera();
    const transform = client.components.Transform!;
    const cameraPose = readPose({});
    if (!client.worldReference)
      throw new Error("Panels require an explicit World");
    const output = await context.canvas.host.bindOutput(
      client.worldReference,
      camera,
      "camera",
    );
    const panels = new Map<number, WorldReference>();
    const observers: Client[] = [];
    let terminal: BrowserTerminal | undefined;
    let terminalStarting: Promise<void> | undefined;
    let terminalDisposed = false;
    const startTerminal =
      typeof Worker === "undefined"
        ? undefined
        : () => {
            if (terminal) return terminal.ready;
            return (terminalStarting ??= (async () => {
              if (terminalDisposed)
                throw new Error("Cockpit terminal is disposed");
              const world = panels.get(2);
              if (!world) throw new Error("Terminal panel is not ready");
              const observer = await context.canvas.host.openWorld(world);
              try {
                const target = (await observer.inspect()).entities.find(
                  (entity) => entity.metadata.symbolicId === "cockpit-terminal",
                );
                if (!target)
                  throw new Error("Terminal input target is missing");
                if (terminalDisposed)
                  throw new Error("Cockpit terminal is disposed");
                const asset = (name: string) =>
                  context.assets.url(`/target/terminal-build/${name}`);
                terminal = startBrowserTerminal(
                  context.canvas.host,
                  asset("terminal-worker.js"),
                  context.generatedModuleUrl ??
                    new URL(
                      `${GALLERY_RUNTIME}generated.js`,
                      window.location.href,
                    ).href,
                  {
                    world,
                    target: target.id,
                    fontSource: context.assets.url(DEMO_ICON_FONT),
                    fontMetricsUrl: asset("terminal-font.json"),
                    fontSize: 16,
                    lineHeight: 20,
                    transparentBackground: true,
                    wasm: asset("ghostty-vt.wasm"),
                    callbacksWasm: asset("ghostty-callbacks.wasm"),
                    bashkit: asset("bashkit.wasm"),
                    shell: {
                      cwd: "/home/demo",
                      files: {
                        "/home/demo/readme.txt":
                          "Welcome to the IPP terminal.\nThis shell runs locally in your browser.\nTry pipelines, vi notes.txt, or ANSI colors with printf.\n",
                      },
                    },
                  },
                  (error) => context.onError?.(error),
                );
                await terminal.ready;
              } catch (error) {
                await terminal?.close().catch(() => {});
                terminal = undefined;
                throw error;
              } finally {
                await observer.close();
              }
            })().finally(() => {
              terminalStarting = undefined;
            }));
          };
    const gripIds: bigint[] = [];
    const wheelTargets = new Map<string, GuiTarget>();
    const panelHandles = new Map<number, CanvasWorldHandle>();
    let monitorActive = true;
    let monitorDisposed = false;
    let forwardCamera = true;
    let monitorEpoch = 0;
    let monitorTimer: ReturnType<typeof setTimeout> | undefined;
    let cameraWatch: LifecycleTargetWatch | undefined;
    const viewport = context.canvas.viewport;
    let viewAspect = viewport
      ? viewport.width / viewport.height
      : Number.POSITIVE_INFINITY;
    const listeners = new Set<(renderShell?: boolean) => void>();
    const navigationListeners = new Set<() => void>();
    let resolvePanels!: () => void;
    let rejectPanels!: (error: unknown) => void;
    const panelReady = new Promise<void>((resolve, reject) => {
      resolvePanels = resolve;
      rejectPanels = reject;
    });
    void panelReady.catch(() => {});
    const report = (failure: unknown) => {
      rejectPanels(failure);
      if (context.signal.aborted) return;
      context.onError?.(
        failure instanceof Error ? failure : new Error(String(failure)),
      );
    };
    const onReady = (index: number, handle: CanvasWorldHandle | null) => {
      if (!handle) {
        panelHandles.delete(index);
        return;
      }
      panelHandles.set(index, handle);
      panels.set(index, handle.world);
      if (panels.size === COCKPIT_PANE_COUNT) resolvePanels();
    };
    const notifyNavigation = () => {
      for (const listener of navigationListeners) listener();
    };
    const notify = () => {
      for (const listener of listeners) listener();
      notifyNavigation();
      scheduleMonitor();
    };
    const notifySelection = () => {
      notifyNavigation();
      for (const listener of listeners) listener(false);
    };
    const setMonitorActive = (active: boolean) => {
      if (monitorActive === active) return;
      monitorActive = active;
      notifyNavigation();
    };
    const wakeMonitor = () => {
      ++monitorEpoch;
      clearTimeout(monitorTimer);
      setMonitorActive(true);
    };
    // Poll only a moving carousel's endpoint, never an unchanged frame. Host
    // motion remains authoritative; elapsed client time cannot prove settling.
    const scheduleMonitor = () => {
      if (monitorDisposed) return;
      wakeMonitor();
      if (!carouselReady || !forwardCamera || context.signal.aborted) return;
      const epoch = monitorEpoch;
      monitorTimer = setTimeout(() => {
        void (async () => {
          const state = await readMotion();
          if (epoch !== monitorEpoch || context.signal.aborted) return;
          const focus = Number(mount.options.carousel);
          if (
            trackingKind ||
            Math.abs(state.time - focus) > 0.001 ||
            Math.abs(state.motion?.velocity ?? 0) > 0.001
          ) {
            scheduleMonitor();
            return;
          }
          setMonitorActive(
            Boolean(mount.options.exploded) ||
              monitorInView(
                state.time,
                Number(mount.options.projection),
                PANEL_WIDTH,
                VERTICAL_FOV,
                viewAspect,
              ),
          );
        })().catch((error) => {
          if (!monitorDisposed && !context.signal.aborted) report(error);
        });
      }, 200);
    };
    const {
      carousel: initialFocus,
      carouselDragging: _initialDrag,
      ...initialSettings
    } = cockpitOptions({ ...COCKPIT_DEFAULTS, ...options });
    let selectedFocus = initialFocus;
    let trackingFocus: number | undefined;
    const navigation: CockpitNavigationSource = {
      monitorActive: () => monitorActive,
      focus: () => trackingFocus ?? selectedFocus,
      subscribe(listener) {
        navigationListeners.add(listener);
        return () => {
          navigationListeners.delete(listener);
        };
      },
    };
    const update = (patch: GalleryOptions) => mount.update(patch);
    const monitor = await context.diagnostics?.acquire();
    const base: GallerySceneMount = await (async () => {
      return mountGalleryScene(context, {
        output,
        options: initialSettings,
        render: (value) => (
          <CockpitWorld
            context={context}
            state={cockpitOptions({ ...value, carousel: navigation.focus() })}
            update={update}
            report={report}
            ready={onReady}
            startTerminal={startTerminal}
            navigation={navigation}
            wheelTarget={(index, role, target) => {
              const key = `${index}/${role}`;
              if (target) wheelTargets.set(key, target);
              else wheelTargets.delete(key);
            }}
            monitor={monitor}
          />
        ),
        actions: {
          carousel: (direction) =>
            retarget(
              boundFocus(
                Math.round(navigation.focus()) + (Number(direction) || 1),
              ),
            ),
          projection: (value) => mount.update({ projection: Number(value) }),
          resetCamera,
        },
      });
    })().catch(async (failure) => {
      try {
        await monitor?.close();
      } catch (cleanup) {
        throw new AggregateError(
          [failure, cleanup],
          "Cockpit diagnostics setup and release failed",
        );
      }
      throw failure;
    });
    let carouselController: bigint | undefined;
    let carouselReady = false;
    let trackingEpoch = 0;
    let trackingKind: "drag" | "wheel" | undefined;
    const pendingTracking = new Set<Promise<void>>();
    const boundFocus = (focus: number) =>
      Math.max(0, Math.min(COCKPIT_PANE_COUNT - 1, focus));
    const sendMotion = (
      motion: Omit<AnimationMotionControl, "min" | "max">,
    ) => {
      if (carouselController === undefined)
        throw new Error("Carousel controller is not ready");
      const pending = client.controlAnimationController(carouselController, {
        action: "motion",
        motion: { ...motion, min: 0, max: COCKPIT_PANE_COUNT - 1 },
      });
      pendingTracking.add(pending);
      void pending.then(
        () => pendingTracking.delete(pending),
        (error) => {
          pendingTracking.delete(pending);
          if (!context.signal.aborted) report(error);
        },
      );
      return pending;
    };
    const spring = (target: number, velocity?: number) =>
      sendMotion({
        mode: {
          kind: "spring",
          target: boundFocus(target),
          frequency: CAROUSEL_SPRING_FREQUENCY,
          damping: CAROUSEL_SPRING_DAMPING,
        },
        ...(velocity === undefined ? {} : { velocity }),
      });
    const retarget = async (focus: number, declarations?: GalleryOptions) => {
      context.signal.throwIfAborted();
      const epoch = ++trackingEpoch;
      mount.sceneInput?.cancel();
      trackingFocus = undefined;
      trackingKind = undefined;
      selectedFocus = focus;
      wakeMonitor();
      notifySelection();

      if (declarations) await base.update(declarations);
      await ready;
      if (epoch !== trackingEpoch || context.signal.aborted) return;
      await spring(focus);
      if (epoch === trackingEpoch) scheduleMonitor();
    };
    const readMotion = async () => {
      const page = await client.inspectPage({ collection: "controllers" });
      const state = page.controllers?.find(
        (entry) => entry.id === carouselController,
      );
      if (!state) throw new Error("Carousel controller was retired");
      return state;
    };
    const track = async (
      focus: number,
      kind: "drag" | "wheel",
      current: () => boolean,
      velocity = 0,
    ) => {
      if (!current()) return;
      wakeMonitor();
      trackingFocus = boundFocus(focus);
      trackingKind = kind;
      notifyNavigation();
      // Gesture samples update one persistent Host controller. Pane trees never
      // rerender to advance motion, and retargeting preserves native velocity.
      if (kind === "drag")
        void sendMotion({
          mode: { kind: "hold" },
          position: trackingFocus,
          velocity,
        });
      else
        void sendMotion({
          mode: {
            kind: "spring",
            target: trackingFocus,
            frequency: 7,
            damping: 1,
          },
        });
    };
    const settle = async (
      focus: number,
      current: () => boolean,
      velocity?: number,
    ) => {
      const ending = ++trackingEpoch;
      if (pendingTracking.size) await Promise.allSettled([...pendingTracking]);
      if (!current() || ending !== trackingEpoch || context.signal.aborted)
        return;
      const selected = boundFocus(Math.round(focus));
      await spring(selected, velocity);
      if (!current() || ending !== trackingEpoch || context.signal.aborted)
        return;
      trackingKind = undefined;
      trackingFocus = undefined;
      selectedFocus = selected;
      notifySelection();
      scheduleMonitor();
    };
    const ready = Promise.all([base.ready, panelReady]).then(async () => {
      for (const [, world] of [...panels].sort((a, b) => a[0] - b[0])) {
        context.signal.throwIfAborted();
        observers.push(await context.canvas.host.openWorld(world));
      }
      for (const [index, observer] of observers.entries()) {
        const { entities } = await observer.inspect();
        const grip = entities.find(
          (entity) => entity.metadata.symbolicId === `cockpit-grip-${index}`,
        );
        const content = entities.find(
          (entity) => entity.metadata.symbolicId === `cockpit-content-${index}`,
        );
        if (!grip || !content)
          throw new Error("Cockpit pane wheel targets are missing");
        gripIds.push(grip.id);
      }
      const rotation = (await client.inspect()).controllers?.find(
        (controller) =>
          controller.description.drivers.some((driver) =>
            driver.source.includes(CAROUSEL_ASSET),
          ),
      );
      if (!rotation) throw new Error("Cockpit carousel rotation is not ready");
      carouselController = rotation.id;
      await client.controlAnimationController(rotation.id, {
        action: "seek",
        time: selectedFocus,
      });
      await client.controlAnimationController(rotation.id, {
        action: "playAtSpeed",
        speed: 0,
      });
      await context.canvas.flush();
      await Promise.all(
        [client, ...observers].map((observer) =>
          waitResources(observer, context.signal),
        ),
      );
      carouselReady = true;
      cameraWatch = await client.watchLifecycle(
        [
          {
            kind: "value",
            entity: camera,
            component: transform.id,
            fields: TRANSFORM_FIELDS.map(
              (name) => transform.fields[name]!.offset,
            ).sort((a, b) => a - b),
          },
        ],
        (event) => {
          if (event.kind !== "value") return;
          forwardCamera =
            event.values !== null &&
            TRANSFORM_FIELDS.every((name) => {
              const value = event.values?.find(
                (field) => field.offset === transform.fields[name]!.offset,
              )?.value;
              return (
                typeof value === "number" &&
                Math.abs(value - Number(cameraPose[name])) < 1e-6
              );
            });
          scheduleMonitor();
        },
      );
      scheduleMonitor();
    });
    void ready.catch(report);
    const unsubscribeBase = base.subscribe?.(notify);
    const mount: GallerySceneMount = {
      ...base,
      ready,
      localActions: ["carousel"],
      get options() {
        return {
          ...base.options,
          carousel: navigation.focus(),
          carouselDragging: trackingKind === "drag",
        };
      },
      sceneInput: new CockpitCarouselInput({
        signal: context.signal,
        ready: () => carouselReady,
        camera: async () => {
          const page = await client.inspectPage({
            collection: "entities",
            target: camera,
          });
          const fields = page.entities
            .find((entity) => entity.id === camera)
            ?.components.find(
              (component) => component.component === transform.id,
            )?.fields;
          if (!fields)
            throw new Error("Cockpit camera transform is unavailable");
          return readPose(fields);
        },
        client: context.presentationClient ?? client,
        view: () => {
          if (!context.cameraView)
            throw new Error("Cockpit drag requires a qualified Camera view");
          return context.cameraView();
        },
        panes: () =>
          observers.map((observer, index) => ({
            client: observer,
            grip: gripIds[index]!,
          })),
        ownsWheelHit: ({ hit }) => {
          if (!hit) return false;
          const prefix = context.cameraPath?.() ?? [];
          if (hit.path.length !== prefix.length + 1) return false;
          const sameToken = (
            actual: (typeof hit.path)[number],
            expected: (typeof hit.path)[number],
          ) =>
            actual.parent.id === expected.parent.id &&
            actual.parent.incarnation === expected.parent.incarnation &&
            actual.anchor === expected.anchor &&
            actual.incarnation === expected.incarnation &&
            actual.revision === expected.revision;
          if (
            !prefix.every((token, index) => sameToken(hit.path[index]!, token))
          )
            return false;
          return observers.some((_, index) => {
            const handle = panelHandles.get(index);
            const attachment = handle?.attachment;
            const target = hit.target;
            if (
              !handle ||
              !attachment ||
              target.world.id !== handle.world.id ||
              target.world.incarnation !== handle.world.incarnation ||
              !sameToken(hit.path.at(-1)!, attachment)
            )
              return false;
            return ["grip", "content"].some((role) => {
              const live = wheelTargets.get(`${index}/${role}`);
              return (
                live &&
                target.entity === live.entity &&
                target.component === live.component &&
                target.incarnation === live.incarnation &&
                target.world.id === live.world.id &&
                target.world.incarnation === live.world.incarnation
              );
            });
          });
        },
        focus: () => Number(mount.options.carousel),
        step: () => carouselStep(PANEL_WIDTH, Number(mount.options.projection)),
        wheel: (focus, current) => track(focus, "wheel", current),
        releaseWheel: async (focus, current) => {
          if (pendingTracking.size)
            await Promise.allSettled([...pendingTracking]);
          if (!current()) return;
          const state = await readMotion();
          if (!current()) return;
          // The spring's current velocity includes the arriving wheel stream;
          // preserve it once, including a trackpad's own decaying tail.
          await settle(focus + (state.motion?.velocity ?? 0) * 0.12, current);
        },
        begin: async (current) => {
          wakeMonitor();
          ++trackingEpoch;
          if (pendingTracking.size)
            await Promise.allSettled([...pendingTracking]);
          if (!current()) return Number(mount.options.carousel);
          await sendMotion({ mode: { kind: "hold" }, velocity: 0 });
          const state = await readMotion();
          if (!current()) return state.time;
          trackingFocus = state.time;
          trackingKind = "drag";
          notifyNavigation();
          return state.time;
        },
        onError: report,
        update: async (
          focus,
          dragging,
          current = () => !context.signal.aborted,
          velocity = 0,
        ) => {
          if (!current()) return;
          if (dragging) await track(focus, "drag", current, velocity);
          else await settle(focus, current, velocity);
        },
      }),
      controller: {
        navigation,
        get panels() {
          return [...panels].map(([index, world]) => ({ index, world }));
        },
      },
      subscribe(listener) {
        listeners.add(listener);
        return () => {
          listeners.delete(listener);
        };
      },
      async resize(viewport) {
        const aspect = viewport.width / viewport.height;
        viewAspect = aspect;
        scheduleMonitor();
        // Reserve an 8% margin around the widest angular span at minimum radius.
        const fov =
          2 *
          Math.atan(
            Math.max(
              Math.tan(VERTICAL_FOV / 2),
              (Math.tan(PANEL_WIDTH / (2 * COCKPIT_SCREEN_DISTANCE.min)) *
                1.08) /
                aspect,
            ),
          );
        const result = await client.batch([
          {
            kind: "setField",
            entity: { kind: "handle", id: camera },
            component: client.components.Camera!.id,
            field: {
              offset: client.components.Camera!.fields.fov_y!.offset,
              value: { kind: "f32", value: fov },
            },
          },
        ]);
        if (!result.ok) throw new Error(result.error.reason);
        currentFov = fov;
      },
      update(patch: GalleryOptions) {
        const {
          carousel,
          carouselDragging: _dragging,
          ...settings
        } = cockpitOptions({ ...mount.options, ...patch });
        const changesSettings = Object.keys(patch).some(
          (key) => key !== "carousel" && key !== "carouselDragging",
        );
        return retarget(carousel, changesSettings ? settings : undefined);
      },
      async inspect() {
        return {
          options: mount.options,
          scene: compact(await client.inspect()),
          panels: await Promise.all(
            observers.map(async (observer) => ({
              world: observer.worldReference,
              ...compact(await observer.inspect()),
            })),
          ),
        };
      },
      async dispose() {
        monitorDisposed = true;
        ++monitorEpoch;
        clearTimeout(monitorTimer);
        mount.sceneInput?.cancel();
        panelHandles.clear();
        wheelTargets.clear();
        ++trackingEpoch;
        trackingFocus = undefined;
        trackingKind = undefined;
        await Promise.allSettled([...pendingTracking]);
        rejectPanels(new Error("Cockpit disposed"));
        const failures: unknown[] = [];
        await ready.catch(() => {});
        // Readiness may have admitted the watch while disposal was waiting.
        ++monitorEpoch;
        clearTimeout(monitorTimer);
        try {
          await cameraWatch?.remove();
        } catch (failure) {
          failures.push(failure);
        }
        terminalDisposed = true;
        await terminalStarting?.catch(() => {});
        try {
          await terminal?.close();
        } catch (failure) {
          failures.push(failure);
        }
        for (const observer of observers) {
          try {
            await observer.close();
          } catch (failure) {
            failures.push(failure);
          }
        }
        try {
          await base.dispose();
        } catch (failure) {
          failures.push(failure);
        }
        try {
          await monitor?.close();
        } catch (failure) {
          failures.push(failure);
        }
        unsubscribeBase?.();
        listeners.clear();
        navigationListeners.clear();
        if (failures.length)
          throw new AggregateError(failures, "Cockpit cleanup failed");
      },
    };
    return mount;
  },
};

export default cockpitScene;
