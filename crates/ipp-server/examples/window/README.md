# Development Host window

This Host-owned adapter supplies a native EGL window, a bounded physical-input queue and main-thread event pumping. It does not add a renderer backend, advance World time or link a window toolkit into `ipp-core`. The normal GLES product remains usable offscreen.

On macOS the pipeline compiles `macos.m` with Apple clang and the system AppKit/QuartzCore frameworks into `libipp-window.dylib`, beside `gles_host`. The shared-host launcher copies and fingerprints it with the executable. `macos.rs` loads the shim only for `--window`. The renderer drops first, then EGL, then the window and shim. ANGLE owns Metal rendering through its borrowed CAMetalLayer. No new Cargo dependencies or features are needed.

## Native input

The gallery client holds the presentation lock while the window is visible. Its input worker owns the window stream and a separate generated Host connection for the selected view. It polls the platform queue independently of React, observes focus and cancellation on the physical context, and hands resize back to the presentation owner. A new connection starts with current metrics. Replacing a connection discards its pending input and invalidates marked text.

The AppKit view implements `NSTextInputClient` with a temporary marked range. Committed text and its selection remain in the focused IPP control. The worker supplies a focus token and a normalized caret rectangle for candidate positioning. A mark, commit or cancellation carries its originating token through the queue. The worker resolves the token against the live native editing fence before sending a command. Blur and queue overflow cancel capture and composition. The adapter does not provide general clipboard integration or reconversion of surrounding committed text.

`WindowEvent` in [the window boundary](mod.rs) describes the fixed shim records. Long UTF-8 edits occupy contiguous, individually decodable records within a single poll. The 256-record queue discards an overflowing burst as a unit and reports blur. Instrumentation builds can post pointer events and exercise AppKit’s text callbacks. The [native-window scenario](../../../../tests/runtime/scenarios/native-window.mjs) verifies real drawable pixels and input behavior. Live IME candidate selection still requires a system input source.

## Linux handoff

Replace `linux.rs` with the actual platform implementation. Its current `open` returns an explicit error; the offscreen Linux path is unchanged. Preserve the `Window` interface declared by the two platform modules: open on the Host thread, lend the native EGL surface handle, resize the drawable for the acknowledged viewport (including render scale), pump owned events, and release only after EGL teardown. Extend the shared EGL loader's display/config selection for the chosen Linux window system; its existing surfaceless display is only suitable for offscreen work. Keep any toolkit/library packaging in this Host distribution.

Keep the top-left origin and normalized pointer coordinates. Wheel deltas use logical pixels. Resize reports physical dimensions and display scale. Window close signals the server loop to return and release its resources. Extend the native window driver to verify the same observations on Linux.
