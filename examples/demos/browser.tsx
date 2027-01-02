/** Browser adapter: surface, physical input, asset fetch and connection lifetime. */
import { useEffect, useMemo, useRef, useState } from "react";
import { isGallerySkin } from "./shared/skin-preference.js";
import { DEMO_FONTS } from "./shared/fonts.js";
import { createRoot } from "react-dom/client";
import {
  browserRuntime,
  canvasOutput,
  type ViewQueryTarget,
  type PickingWorldClient,
} from "@ipp/client";
import { IppCanvas, type IppCanvasHandle } from "@ipp/react/web";
import { createGuiUnhandledInputGate } from "@ipp/react/gui";
import { DemoApplication, DEMO_SYSTEMS } from "./application.js";
import { browserGalleryAssets } from "./browser-assets.js";
import {
  GALLERY_RUNTIME,
  GALLERY_WEBGPU_RUNTIME,
  GALLERY_WHEEL_STEP,
} from "./shared/runtime.js";
import { installCameraControls } from "./shared/camera-controls.js";
import type { GallerySceneDefinition, GallerySceneId } from "./shared/scene.js";
import type { DemoApplicationContext } from "./application.js";

interface BrowserOptions {
  readonly title: string;
  readonly scenes: readonly GallerySceneDefinition[];
  readonly initial: GallerySceneId;
  readonly link?: DemoApplicationContext["link"];
  readonly resources?: readonly { prefix: string; path: string }[];
}

type GalleryBackend = "WebGPU" | "WebGL 2";
declare global {
  interface Window {
    ippDemoApplication?: DemoApplication;
    ippDemoCanvas?: IppCanvasHandle | undefined;
    ippDemoScene?: import("./shared/scene.js").GallerySceneMount | undefined;
  }
}

function BrowserSurface({
  options,
  backend,
  fallback,
}: {
  options: BrowserOptions;
  backend: GalleryBackend;
  fallback: () => void;
}) {
  const directory =
    backend === "WebGPU" ? GALLERY_WEBGPU_RUNTIME : GALLERY_RUNTIME;
  const runtime = useMemo(
    () => browserRuntime(new URL(directory, window.location.href)),
    [directory],
  );
  const contract = useRef<DemoApplicationContext["contract"] | undefined>(
    undefined,
  );
  const started = useRef(false);
  const assets = useMemo(
    () => browserGalleryAssets(new URL(window.location.href)),
    [],
  );
  const gate = useMemo(createGuiUnhandledInputGate, []);
  const applications = useMemo(
    () => new WeakMap<IppCanvasHandle, DemoApplication>(),
    [],
  );
  const scenePointers = useMemo(() => new Set<number>(), []);
  const [canvas, setCanvas] = useState<IppCanvasHandle>();
  const [application, setApplication] = useState<DemoApplication>();
  const [renderScale, setRenderScale] = useState(1);
  const [, changed] = useState(0);
  const [failure, setFailure] = useState<string>();
  useEffect(() => {
    if (!canvas || !contract.current) return;
    const lifetime = new AbortController();
    const params = new URLSearchParams(window.location.search);
    const skin = params.get("skin");
    const font = DEMO_FONTS.find(({ key }) => key === params.get("font"));
    const app = new DemoApplication(
      {
        canvas,
        assets,
        contract: contract.current,
        renderer: backend,
        sceneDefinitions: options.scenes,
        ...(options.link && { link: options.link }),
        generatedModuleUrl: runtime.generatedModuleUrl,
        signal: lifetime.signal,
        onError: (error) => setFailure(error.message),
        renderScaleChanged: setRenderScale,
      },
      {
        scene: options.initial,
        ...(isGallerySkin(skin) && { skin }),
        ...(font && { font: font.key }),
      },
    );
    applications.set(canvas, app);
    setApplication(app);
    window.ippDemoApplication = app;
    const unsubscribe = app.subscribe(() => {
      window.ippDemoCanvas = app.sceneCanvas;
      window.ippDemoScene = app.scene;
      changed((value) => value + 1);
    });
    void app.ready.catch((error) => {
      if (!lifetime.signal.aborted) setFailure(String(error));
    });
    return () => {
      unsubscribe();
      lifetime.abort();
      delete window.ippDemoApplication;
      delete window.ippDemoCanvas;
      delete window.ippDemoScene;
      void app.dispose().catch(console.error);
    };
  }, [canvas, assets, applications, backend, runtime, options]);
  useEffect(
    () => () => {
      const element =
        document.querySelector<HTMLCanvasElement>("#ipp-demo-canvas");
      for (const pointer of scenePointers)
        if (element?.hasPointerCapture(pointer))
          element.releasePointerCapture(pointer);
      scenePointers.clear();
    },
    [application?.sceneId, scenePointers],
  );
  useEffect(() => {
    if (
      !canvas ||
      !application ||
      ["charts", "fixed"].includes(application.navigationMode)
    )
      return;
    const element =
      document.querySelector<HTMLCanvasElement>("#ipp-demo-canvas");
    if (!element) return;
    const controls = installCameraControls(element, {
      client: canvas.client as PickingWorldClient,
      picking: application.pickingEnabled,
      pan: false,
      binding: () => canvas.view?.binding,
      cameraView: (binding) =>
        ({
          kind: "camera",
          root: { kind: "bound", binding },
          path: application.cameraPath,
        }) as ViewQueryTarget,
      navigate: (motion, binding) =>
        application.navigateCamera(motion, binding),
      flush: () => canvas.flush(),
      picked: (result, signal) => application.picked(result, signal),
      pending: () => {},
      error: (error) => setFailure(String(error)),
      admitPointer: (pointer, button, signal) =>
        gate.pointerDown(
          pointer,
          button === 0 ? "primary" : button === 1 ? "auxiliary" : "secondary",
          signal,
        ),
      admitScroll: (signal) => gate.scroll(signal),
    });
    return () => controls.dispose();
  }, [canvas, application, application?.sceneId, gate]);
  return (
    <>
      {failure && (
        <div role="alert" className="gallery-error">
          {failure}
        </div>
      )}
      <IppCanvas
        id="stage"
        className="stage"
        canvasProps={{
          id: "ipp-demo-canvas",
          style: { width: "100%", height: "100%" },
        }}
        runtime={{
          ...runtime,
          resourceUrls: (options.resources ?? []).map(({ prefix, path }) => ({
            prefix,
            baseUrl: assets.url(path),
          })),
        }}
        world={{
          create: {
            selectedSystems: DEMO_SYSTEMS,
            canvas: { extent: [960, 640], unitsPerMetre: 1 },
          },
        }}
        output={
          canvas?.client.worldReference
            ? canvasOutput(canvas.client.worldReference)
            : null
        }
        renderScale={renderScale}
        guiInput={{
          unhandledInputGate: gate,
          wheelStep: GALLERY_WHEEL_STEP,
          awaitPointerDown: true,
          onInputOutcome: (input, outcome) => {
            const pending = application?.handlePhysicalInput(input, outcome);
            if ("pointer" in input) {
              const element =
                document.querySelector<HTMLCanvasElement>("#ipp-demo-canvas");
              const pointer = Number(BigInt.asIntN(32, input.pointer));
              if (
                input.kind === "pointerDown" &&
                outcome.disposition !== "routed" &&
                application?.capturingSceneInput &&
                element
              ) {
                // Routed presses already have GUI capture. On a scene handoff,
                // a touch may have ended while the Host was deciding the press.
                try {
                  element.setPointerCapture(pointer);
                  scenePointers.add(pointer);
                } catch (error) {
                  if (
                    !(
                      error instanceof DOMException &&
                      error.name === "NotFoundError"
                    )
                  )
                    throw error;
                }
              }
              if (
                (input.kind === "pointerUp" ||
                  input.kind === "pointerCancel") &&
                scenePointers.delete(pointer) &&
                element?.hasPointerCapture(pointer)
              ) {
                element.releasePointerCapture(pointer);
              }
            }
            return pending?.catch((error) => setFailure(String(error)));
          },
        }}
        initialize={async () => {
          contract.current = await import(runtime.generatedModuleUrl);
        }}
        onReady={(handle) => {
          started.current = true;
          setCanvas(handle);
        }}
        beforeClose={(handle) => applications.get(handle)?.dispose()}
        onViewChange={(view) => {
          if (view)
            void application
              ?.resize(view.binding.viewport)
              .catch(console.error);
        }}
        onError={(error) => {
          if (!started.current && backend === "WebGPU") {
            console.info(
              "WebGPU startup failed, trying WebGL 2",
              error.message,
            );
            fallback();
          } else setFailure(error.message);
        }}
        aria-label={failure ?? options.title}
      />
    </>
  );
}

function BrowserApplication({ options }: { options: BrowserOptions }) {
  const [backend, setBackend] = useState<GalleryBackend>(() =>
    new URLSearchParams(location.search).get("renderer") !== "webgl" &&
    "gpu" in navigator &&
    navigator.gpu
      ? "WebGPU"
      : "WebGL 2",
  );
  return (
    <BrowserSurface
      options={options}
      key={backend}
      backend={backend}
      fallback={() => setBackend("WebGL 2")}
    />
  );
}

export function mountBrowserApplication(options: BrowserOptions) {
  const mount = document.getElementById("app");
  if (!mount) throw new Error("Missing application surface");
  const root = createRoot(mount);
  root.render(<BrowserApplication options={options} />);
  window.addEventListener("pagehide", () => root.unmount(), { once: true });
}
