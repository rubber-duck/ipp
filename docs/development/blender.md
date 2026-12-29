# Blender Development Environment

[Strategy](../plans/blender-integration.md) · [Authoring](../architecture/authoring.md) · [Addon guide](../../integrations/blender/README.md)

This guide owns development prerequisites, local launchers and certificate setup. The addon guide owns installation and operation; [exporter scope](../../integrations/blender/ipp_blender/EXPORTER.md) owns translation support. Environment probes supplement the real addon → browser → IPP rendering suite.

## Local Blender installation

Use Blender 5.3. On Apple Silicon, install the native application first and set `BLENDER_BIN=/Applications/Blender.app/Contents/MacOS/Blender` if Blender is outside your PATH. Pages CI and local Linux x64 builds share the [archive and checksum](../../tools/pipeline/toolchains.json) used by pipeline setup. Without `BLENDER_BIN`, the pipeline prefers its checkout-local installation under `target/tools/`, then searches PATH.

Run setup on the target machine to download and verify the addon wheels for Blender Python 3.13 using the [Linux x64](../../integrations/blender/wheels-linux-x64.json) or [macOS arm64](../../integrations/blender/wheels-macos-arm64.json) lock. General repository tools use the [build-guide toolchain](building.md).

```sh
python tools/ipp.py setup blender
python tools/ipp.py doctor --build gallery-site
```

Background extraction uses main-thread data APIs. Blocking command loops do not run Blender timers; explicitly pump the same addon export/flush logic used by the GUI. GUI behavior needs a normal application event loop.

## Running the maintained suites

After `python tools/ipp.py setup node`, install Chromium/dependencies as described in the [build guide](building.md) and prepare [trusted test certificates](#local-certificates-and-viewer-onboarding):

```sh
python tools/ipp.py test blender
python tools/ipp.py test particles-blender
python tools/ipp.py dev blender-viewer
```

The [suite registry](../../tools/pipeline/suites.json) builds viewer/addon prerequisites, checks isolated extension installation and runs real Blender HTTPS/WSS export with browser state/frame assertions. It also includes disk export/restore and separate particle export coverage. The [fixture guide](../../tests/fixtures/blender/README.md) owns source provenance and regeneration.

For the independent subworld adapter checkpoint, run `python tools/ipp.py regression --suite blender-headless` for native WebSocket and worker-WASM link, correction, OutputRef and graph checks, and `python tools/ipp.py regression --suite blender-disk-headless` for real Blender export, reference-only disk import and worker reload. These headless selections do not establish live viewer presentation, joint-pose pixels or GUI responsiveness.

Adapter disposal fences new revisions, drains submitted work and releases acknowledged controllers and owned clip publications before completing; it does not close the borrowed runtime session or destroy its World. The headless transport scenarios hold real controller and asset-publication acknowledgements while checking repeated disposal and preservation of caller-owned state. Their detached data-URI clip fixture isolates runtime cleanup, not live addon HTTPS/WSS delivery.

On this VM, `/home/dev/.local/bin/ipp-browser-env python tools/ipp.py test blender` supplies private Chromium libraries/fonts from `/home/dev/.local/opt/ipp-browser-support`. Ordinary installations use Playwright's system dependencies. This wrapper changes the child environment only.

## GUI on a virtual display

The VM's `/home/dev/.local/bin/blender-xvfb` owns an Xvfb display and Blender's GUI loop, selects Mesa/llvmpipe and cleans up both processes on exit/cancellation:

```sh
/home/dev/.local/bin/blender-xvfb --factory-startup
```

Use the checked native framebuffer capture rather than assuming `Window.screenshot` contains rendered pixels. Repeat the maintained local smoke probe with an isolated configuration:

```sh
IPP_BLENDER_PROBE_OUTPUT=/home/dev/.local/state/ipp-blender/gui-smoke \
BLENDER_USER_CONFIG=/home/dev/.local/state/ipp-blender/gui-smoke/config \
/home/dev/.local/bin/blender-xvfb --factory-startup -noaudio --window-geometry 0 0 1280 800 \
  --python-exit-code 17 \
  --python /home/dev/.local/opt/ipp-blender-support/probes/gui_smoke.py
```

The probe writes a native image and structured results. Software rendering establishes event-loop/fixture behavior; it does not establish hardware acceleration or artist responsiveness. Check actual VM/container topology and host GPU use before configuring shared access or passthrough. Display-free `gpu.init()` alone does not prove viewport capture.

## Installed Blender Lab MCP

The VM has an isolated Blender Lab MCP installation under `/home/dev/.local/opt/ipp-blender-mcp-next`, pinned to official revision `dbbf836ad4b1025f14a2b3b504c43903f39e0b04`. `/home/dev/.local/bin/ipp-blender-mcp` launches its stdio bridge and a persistent background Blender with the profile under `/home/dev/.local/share/ipp-blender-mcp-next/blender-profile`. Logs live under `/home/dev/.local/state/ipp-blender-mcp-next/session-*`.

This is optional interactive tooling, outside production and CI. Preserve its isolated environment; similarly named third-party packages are not interchangeable. The launcher supplies required online mode and stops its children when the connection closes. Save `.blend` files explicitly to retain edits across sessions. The [upstream update](https://projects.blender.org/lab/blender_mcp/commits/branch/main) fixes truncated large socket responses and refreshes the bundled 5.2 API/manual references. The original installation/profile remain available for rollback. Updating the launcher affects new connections; already attached sessions keep their original Blender and bridge until reconnected.

Use persistent `execute_blender_code` with a JSON-serializable `result`; `*_for_cli` operations start separate processes. Background mode has no normal editor navigation and rejects deferred `check_is_finished`. Inspect both `isError` and structured `status`, since transport success alone does not prove Python success.

```sh
/home/dev/.local/opt/ipp-blender-mcp-next/venv/bin/python /home/dev/.local/opt/ipp-blender-mcp-next/validate.py
python3 /home/dev/.local/opt/ipp-blender-support/probes/gui_mcp_smoke.py
```

These local probes check persistence, save/reopen, expected failures, image content and child cleanup. The 5.2.3 background bridge also passed direct mesh/shape-key editing, subdivision and shrinkwrap evaluation, save/reopen of those modifiers, a Cycles CPU render and a complete 5 MB response. Background sculpt mode still cannot satisfy `bpy.ops.sculpt.brush_stroke.poll()` because it lacks the required editor context; use a real GUI/3D viewport for brush-stroke workflows. Direct `bpy`/BMesh topology editing, modifiers, rigging, shape keys and offline rendering remain available without that editor context. These capabilities do not establish character art quality; inspect the actual model topology and rendered proportions separately. The GUI probe copies the isolated profile. Convert useful investigations into maintained repository scenarios; Blender-rendered thumbnails do not prove IPP output.

## Local certificates and viewer onboarding

The addon uses configured certificate/key paths when supplied and reports invalid credentials. Otherwise it generates and retains a self-signed localhost certificate. Artists need no certificate-generation tools. A browser-visible HTTPS origin serves onboarding, assets and WSS; browser trust, CORS/Origin policy and local-network permission are separate requirements.

Automated tests use mkcert and actual browser trust. Install mkcert and the platform trust-store support (Linux Chromium commonly needs NSS/certutil), then:

```sh
python tools/ipp.py setup certificates
# Explicit one-time trust installation in the browser's environment:
python tools/ipp.py setup certificates --install-trust
```

[Certificate tooling](../../tools/pipeline/blender_addon.py) creates/reuses ignored `target/blender/certificates`. `MKCERT_BIN` selects mkcert; `CAROOT` overrides the default `~/.local/share/ipp/blender-ca`. Never commit private keys. A half-present certificate/key pair fails explicitly; restore it or select a new directory. CI demonstrates its isolated trust-store setup.

Interactive onboarding opens the addon's HTTPS page so the user can accept a permitted certificate warning before redirecting to the viewer. This neither installs a CA nor grants trust in other profiles. Policies forbidding exceptions require configured trusted credentials. External browsers need their own trust and a tunnel preserving the certificate name. Certificate bypass flags do not validate onboarding.

Validate redirect, page/worker fetch, WSS, ETag/If-Match access and certificate replacement in the actual browser. Historical VM probes live under `/home/dev/.local/state/ipp-blender/`; their success is scoped to the recorded build/profile. Repeat affected checks after environment upgrades, and retain browser/Blender identities, logs and captures under the [testing policy](integration-testing.md).

The [opt-in performance scene](../../tests/performance/stress.md) combines baked rigid bodies, Rigify walking, parented lights and live/baked particles. Generate and profile it with `python tools/ipp.py benchmark`; it is excluded from regression runs.

For hardware WebGL on this VM, pass `--hardware vulkan` (ANGLE/RADV) or `--hardware gl-egl` (ANGLE/radeonsi) to the pipeline command and run it with the `ipp-browser-env` wrapper; pipeline runs without a device option use the first available hardware backend, otherwise software. Node commands run outside the pipeline read `IPP_BROWSER_ANGLE` directly. Both have been verified on the Radeon RX 9070 XT. Follow the [hardware profiling commands](../../tests/performance/stress.md#hardware-webgl-and-addon-profiles) to repeat the renderer check; a successful default headless launch alone can still use SwiftShader.

The [streaming performance harness](../../tests/performance/blender-stream.md) exercises the opt-in fresh-import path and compares full and streamed timing and images. Ordinary live updates continue to use full revisions.
