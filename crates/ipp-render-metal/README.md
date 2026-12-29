# Native Metal rendering

The Metal RenderService consumes completed World publications through the [rendering contract](../../docs/architecture/rendering.md). It submits Camera domains and Canvas painter order using native Metal resources. Nested Camera passes complete before their consumers sample those targets. Canvas uses direct paint where possible, analytic intersections for coincident built-in curved Surfaces, and owned images for cached presentation and separated curved layers. Metal, WebGPU and GL use the same Plot view placement and [projected triangle ordering](../ipp-render-scene/src/triangle_order.rs). Blended plots share vertices across views. Metal and WebGPU keep immutable index buffers for the orders needed by each frame, so preparing one view preserves commands already encoded for another.

Rust calls the Metal framework through `objc2-metal`. A window host can give `MetalRenderService::set_presentation_layer` its `objc2-quartz-core` `CAMetalLayer`. The renderer presents the root color texture to that layer and keeps the root available for capture. The command-line Host renders offscreen.

Canvas uses four-vertex instanced triangle strips for compatible affine quads and analytic covers. Clipped polygons retain their triangle lists. The device reuses a [bounded set of CPU staging arrays](src/device/canvas.rs) across frames. Retained recordings own the data they need for replay. Transient batches share write-combined Metal buffers, which return to the upload pool only after their command buffer completes. Large retained batches own immutable GPU ranges that they can replay without uploading them again. GPUI walks ordered batches of shadows, quads, path tiles and sprites, then submits ranges of shared instance data. IPP applies that layout to consecutive compatible draws. Its curved Surface path still evaluates clip planes, depth and paint at the intersection. See [GPUI’s batch dispatch](https://github.com/zed-industries/zed/blob/a0e666ae930a85ab38947e2d49222b0ea99f1c2f/crates/gpui_apple/src/metal_renderer.rs#L757-L800) and [instanced quad draw](https://github.com/zed-industries/zed/blob/a0e666ae930a85ab38947e2d49222b0ea99f1c2f/crates/gpui_apple/src/metal_renderer.rs#L1007-L1037).

Metal batches consecutive Canvas primitives in painter order. Compatible curved draws share the Surface mapping and can read distinct paint parameters within one shader batch. For eligible upright cylinders, a compute pass solves the intersection per screen column. The renderer reuses the resulting GPU buffer for matching views and placements, with clip coverage, original curves, and authored paint evaluated per primitive. For eligible closed contours, Metal prepares a small grid of signed winding values and candidate edges when uploading the path. Each antialiasing sample tests only the remaining candidates in its cell.

The offscreen macOS Host supplies the clock, output selection, WebSocket ingress and resource I/O. It can import CEF accelerated paint for configured local HTML pages. Metal converts the callback-borrowed BGRA IOSurface into a private linear texture on the GPU, and the Host publishes only the exact completed request.

```sh
python tools/ipp.py build metal-host
target/metal-host/ipp-metal-host
IPP_EGL_LIBRARY_DIR=/path/to/angle/lib python tools/ipp.py regression --suite metal-camera
python tools/ipp.py regression --suite metal-cef
```

The paired native scenario captures Camera and nested Canvas content through Metal and hardware GLES. The CEF scenario checks accelerated pixels and resource recovery across two device contexts. The instrumentation Host records CPU draw spans and Metal command-buffer elapsed samples. The [performance guide](../../tests/performance/README.md#native-metal-and-gles) gives the paired release and diagnostic commands.

## WebKit pages

The macOS and iOS Metal Hosts can render trusted local HTML into an ordinary CanvasHtml leaf with the system WKWebView. The Host selects the provider and registers named pages. Clients use the same source name and Canvas API on both platforms. No CEF installation is required for WebKit.

```sh
python tools/ipp.py build metal-host
target/metal-host/ipp-metal-host --webkit examples/ios-gallery/web --webkit-page gallery:signal signal.html
```

Connect the generated client to the printed WebSocket URL and insert CanvasHtml with source `gallery:signal`, width 192 and height 128. The [shared scenario](../../tests/rendering/scenarios/metal-webkit.ts) shows a complete example. Repeat `--webkit-page` for additional names within the same root. Choose one engine per Host. The existing macOS `--cef` and `--cef-page` options keep their existing behavior. The [iOS gallery](../../examples/ios-gallery/README.md#webview-rendering) supplies the same page from its bundle.

[CARenderer](https://developer.apple.com/documentation/quartzcore/carenderer) composites the page layer into a private Metal texture. The [Host](../ipp-metal-host/src/webkit.rs) bounds capture work and creates a fresh view for each source or size request. Metal converts the bottom-up frame to an immutable linear image on the same command queue. The producer uses no pixel readback, window capture, input overlay or CPU fallback. A missing source or failed view leaves that leaf unavailable.

The Host targets 30 Hz for page capture by default. On macOS, add `--webkit-fps 60` to the launch command to target one capture per 60 Hz Host frame. The setting accepts integers from 1 to 60. WebKit schedules its own paints. Use `requestAnimationFrame` for smooth animations. Capturing faster cannot supply new pixels when the page itself redraws less often.

On macOS, the [dedicated AppKit window](../ipp-metal-host/src/webkit.m) reports visibility to WebKit while Metal consumes its layer. This keeps DOM timers and animation callbacks active without putting a window on the desktop. Page scripts see a visible document and can use more CPU and GPU time than a background tab.

AppKit may supply an opaque page background. UIKit can preserve page alpha. Use explicit opaque page backgrounds when matching the two platforms matters. The local tests cover HTML, CSS, JavaScript and 2D canvas. On macOS, the [native HTML scenario](../../tests/rendering/scenarios/native-cef.mjs) also checks WebGL 2, decoded H.264 playback and WebRTC video between local peers. An optional live test compares a cross-origin HTTPS iframe against a direct rendering. Use trusted pages only. Local file access is scoped to the configured directory, and page scripts can still request network resources.

### Video on macOS

WebKit can present accelerated video in a separate layer that leaves a black rectangle in the Metal texture. The Host installs an [isolated script](../ipp-metal-host/src/webkit_video.js) in each frame. For visible HTML video it imports decoded `VideoFrame` objects into WebGPU on video frame callbacks. A pointer-transparent canvas next to the original video supplies the picture to the page compositor. WebKit retains playback, audio and input. This adds a GPU pass per decoded frame. Page scripts and CSS can see the added canvas.

This requires WebGPU, WebCodecs and permission to use the video as an image. Protected media and cross-origin video without the necessary origin access can remain black. Complex stacking, transforms, native controls and players inside shadow DOM can also affect the result. Verify the actual Metal output for each site. A received WebRTC video track uses the same path. The offscreen Host supplies no camera or microphone permission UI.

### Interactive pages on macOS

Use the native HTML adapter with the same local pages and client as the CEF cockpit. The page bundle builds without a CEF installation.

```sh
python tools/ipp.py build metal-host cef-demo-pages
target/metal-host/ipp-metal-host --webkit target/cef-demo-pages --webkit-input --webkit-fps 60
```

The [gallery client](../../tools/shared-host/gallery.ts) connects to the printed presentation endpoint and registers a relative HTML file through [NativeHtmlSources](../../tools/shared-host/html.ts). The [cockpit](../../examples/demos/scenes/cockpit/browser-page.tsx) binds that source to its GUI input target. Each registration accepts input for one live page. Disconnecting releases those registrations. Named `--webkit-page` sources and UIKit pages remain display-only.

Add `--webkit-https` to an interactive macOS Host to accept absolute HTTPS URLs and HTTPS subframes. The [shared gallery Host](../../docs/development/shared-host.md) enables this with `--gallery --webkit`. Keep the presentation connection private to trusted clients since they can request sites reachable from this Mac. URLs must contain no credentials and fit in the 4096-byte address buffer. WebKit applies its normal certificate and framing policies. Remote pages use a nonpersistent data store per view. Redirects and same-tab links stay in that view. The cockpit records locations and reopens the URL on Back or Forward, so those operations do not restore form state or POST bodies.

The [macOS adapter](../ipp-metal-host/src/webkit.m) sends pointer motion, primary clicks and drags, wheel input, committed text and editing keys directly to the offscreen view. Local links return to the client for navigation. The adapter does not provide desktop context menus, popup windows, system clipboard shortcuts or marked-text composition.

Run `python tools/ipp.py test metal-webkit` on macOS to exercise both Host builds, device recovery, [interactive input](../../tests/rendering/metal-webkit-input.test.mjs) and the [cockpit demo](../../tests/gallery/scenarios/cockpit-native-browser.ts). The [WebKit adapter](../ipp-metal-host/src/webkit.m) requires a macOS GUI session or an application-owned UIKit event loop.
