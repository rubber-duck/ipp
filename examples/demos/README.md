# IPP demos

The demos are one engine-rendered application shared by the browser and persistent native GLES sessions. Its Canvas GUI selects the scene, appearance, text font and rendering resolution, with compact controls contributed by each scene. In Display, select **Cartoon** and **Lilita One** for game-style controls. Shure Tech Mono, Noto Sans and Lilita One can each be paired with any skin. Browser links can select the pair on entry with `?skin=cartoon&font=lilita-one#charts`. The font follows scene navigation and native session reload, including scene controls, cockpit panels and chart labels; icons and terminal cells retain their dedicated monospaced font. The application prepares a replacement scene before changing the visible Camera Surface and explicitly retires the previous scene and its owned Worlds.

The browser provides its canvas, physical input, connection and asset reads. Native development uses the same application declarations, assets and controllers through the [shared development Host](../../docs/development/shared-host.md). Hosts own clocks and animation; applications observe acknowledged state and completed output frames.

Display → FPS history opens a rolling chart of completed engine frames. Its ordinary Data Service stream exposes elapsed seconds, FPS and mean frame interval; sampling uses presentation metadata without pixel readback. The monitor includes its own small drawing cost and stops when hidden.

Open `/examples/demos/#cockpit` for **Floating panels**. The four curved screens host display controls, the live system monitor, a terminal and a browser. Drag a header or scroll over unused panel space to rotate the carousel. You can also choose a screen from **Controls**. Drag the background to look around and use **Reset view** to face forward. The first panel sets the radius, switches between curved and flat surfaces and controls texture caching. The terminal starts on request in the browser. The browser panel supports the local pages on the web and on native Hosts with CEF enabled.

Run the browser application from the repository root:

```sh
python tools/ipp.py dev gallery
```

The gallery prefers WebGPU and falls back to WebGL 2 when WebGPU is unavailable. Open **Display** to see the active renderer.

When the [site build](../../docs/development/building.md) includes the separate Sandcastle distribution, choose **Open Sandcastle** from the scene menu to launch its world editor.

Open `/examples/demos/cartoon-controls/` on the same development server for the Cartoon control gallery. Use the section picker or arrows to browse the interactive controls. Each section has a shareable URL fragment.

Run a persistent native application after starting a compatible shared Host:

```sh
node tools/shared-host/shared-host.mjs gallery charts --name demos
```

The [development guide](../../tools/shared-host/README.md) describes actions, inspection, frame capture and source reload. Scene implementations stay independent of DOM and filesystem access through their asset adapter and target-matched Host contract. The [authoring architecture](../../docs/architecture/authoring.md#shared-scene-gallery) owns the application and scene lifecycle contract.
