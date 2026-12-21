# Performance benchmarks

Opt-in benchmarks exercise real IPP update, protocol, Blender import and rendering paths. Their timed runs (`python tools/ipp.py benchmark`) are excluded from every regression profile; normal correctness tests still cover the optimized runtime. The [GUI stress workload](gui-stress.md) is also a correctness suite: the `gui` regression group runs it untimed as `test:gui-stress:browser` and `test:gui-stress:native`. Profiling captures live in [`tests/profiling/`](../profiling/).

Use the [stress scene guide](stress.md) for maintained native/GLES and browser commands, scene contents, captures, allocation counters and profiling. The generator creates both the original physics scene and its baked replay, so large binary assets need not be checked in.

The `instrumentation` feature adds stage timing and allocation counters without changing runtime behavior; it is absent from normal builds, which timing runs measure. Timing windows disable counters, and allocation windows run separately. Core measurements identify the Host, World incarnation, composition, System and phase; equally composed Worlds remain distinct, and shared work is explicitly unattributed to a World. Captured metadata survives World retirement until capture release, while live prepared indices remain stable. [Profiling source](../../crates/ipp-core/src/profiling/mod.rs) owns counter semantics, storage retention and the single-evaluation-thread capture contract; consumers must read exported metadata rather than infer identity from offsets. Native hardware GLES timing is the primary rendering baseline; software browser timing does not predict hardware performance.

## Native Metal and GLES

The [GUI renderer stress board](gui-rendering.md) compares individual controls, chart families, open overlays and the complete GUI across all gallery skins and flat, cylindrical and spherical presentation.

Use the matched release Hosts on an idle Mac with hardware ANGLE. The gallery workload mounts each registered demo and includes Charts with buffered and streaming data. Each repetition alternates the two backends and starts owned offscreen Hosts with the same assets and application settings.

```sh
export IPP_EGL_LIBRARY_DIR=/path/to/angle/lib
python tools/ipp.py benchmark native --scene metal-camera --repetitions 3
python tools/ipp.py benchmark native --scene metal-gallery --repetitions 3 --frames 60
python tools/ipp.py benchmark native --scene metal-gallery --instrumented --repetitions 1 --frames 40
python tools/ipp.py benchmark native --scene metal-gallery --cases shapes,platformer,particles,cockpit --repetitions 3 --frames 60
```

The release report measures presentation sequence changes per second and intervals between completed-frame responses. Those intervals include Host scheduling and transport, and presentation sequences count Host submissions. GPU diagnostic windows use command-buffer elapsed time on Metal and frame queries on GLES. Inspect each backend's available samples and clock scope separately. The reports retain source and executable identity, per-case samples, asset hashes and frame captures. Animated gallery captures document the rendered workloads. The paired correctness suite supplies deterministic pixel assertions.

The [native iPhone gallery](../../examples/ios-gallery/README.md) runs these scenes on a UIKit Metal surface with a USB-connected authoring client.

## Native WebGPU comparison

The offscreen WebGPU Host uses wgpu's native Metal adapter. The direct Metal, GLES and WebGPU Hosts use independently generated native clients, the same fixtures and physical viewport. The Camera benchmark includes textured and posed meshes, skinning, lighting and particles. The gallery exercises complete applications, including a streaming chart variant. The [GUI board](gui-rendering.md) animates a small mark over 74 specimens across three skins and four projections. The runners rotate backend order and keep pixel readback outside release timing. Each report records binary identities, raw intervals and completed captures.

```sh
export IPP_EGL_LIBRARY_DIR=/path/to/angle/lib
python tools/ipp.py test metal-camera webgpu-camera
python tools/ipp.py benchmark native --scene webgpu-camera --repetitions 3
python tools/ipp.py benchmark native --scene metal-gallery --renderer all --repetitions 3
python tools/ipp.py benchmark native --scene gui-rendering --renderer all --cases all --repetitions 2
```

Release FPS counts increments of the selected Host's presentation sequence per wall-clock second. Camera textures whose complete visual inputs are unchanged can be sampled again in a new root draw. For a small edit to an isolated Canvas, direct Metal and WebGPU redraw the damaged area and overlapping paint. The gallery's moving content can differ between captures taken at independent Host times. Use the native composition pixel tests for deterministic checks.

## Measurements

- [Native WebGPU, Metal and GLES on the Apple M4](webgpu-results.md)
- [Expanded feature coverage baseline](feature-results.md)
- [Chart and data measurements](chart-data-results.md)
- [Native results and camera culling](native-results.md)
- [Initial stress results](stress-results.md)
- [Joint, material and response reuse](reuse.md)
- [Per-frame allocation sweep](allocations.md)
- [Original pointer experiment](pointer-results.md)

These reports preserve the original machine, revision and methodology. Historical commands refer to the experiment's former tooling; use the current guide for new runs. Their numbered modes and toggles were in-process comparison switches that have since been removed; the runtime keeps only the selected implementation. Retained output records source/build/fixture identity so new measurements can be compared without confusing instrumented and ordinary builds. The September 2026 performance pass also used ephemeral scratch scripts and raw captures that are no longer available. Its artifact inventory and dispositions are recorded in Beads task `ipp-2pv8.2`; maintained workloads below produce new evidence with current runtime behavior, not reproductions of the missing scripts or exact historical numbers. Patched generated WebGL bridges and CPU-side GPU waits from those experiments are not maintained device diagnostics or GPU timer measurements.

The [retained Surface rendering guide](retained-gui.md) compares analytic and retained browser text presentation and defines the pending iPhone 14 Pro GUI procedure.

The [React GUI stress benchmark](gui-stress.md) runs one GUI-enabled build per revision through a fixed logical workload on real browser/WebGL or native/GLES paths, with separate timing, capture, work and allocation windows.

The [2D Plot coverage benchmark](plot-coverage.md) measures uncapped hardware scaling across line, marker, bar, pie, area, band and paint combinations.

The [chart and data stress benchmark](chart-data.md) measures bounded source/binding scales and dense Plot frames through a normal release native Host, with separate memory observations and paired local allocation diagnostics.

The [cockpit Surface comparison](scenarios/cockpit-surfaces.ts) mounts the actual demo through the maintained native gallery. Run `python tools/ipp.py benchmark native --scene cockpit-surfaces --egl-dir /lib64 --frames 180 --repetitions 4 --output target/performance/cockpit-surfaces`. It alternates analytic and textured presentation in the same ordinary release GLES Host at 1600×900, retaining the animated scene, resources and unthrottled texture policy. The fixture removes and restores the four curved panes' SurfaceCache components; the demo's current Off option still authors that component. The benchmark starts its owned offscreen Host with `--uncapped`, removing the default 60 Hz Host schedule; this EGL pbuffer has no display swap/vsync. Each mode warms for at least one second and 60 completed-frame requests. Ordinary timing windows last at least five seconds and the requested `--frames` count. Reports include completed sequence deltas divided by elapsed time (throughput), plus request-to-completed-frame latency including transport, with captures and statistics outside each window. A separate `--instrumented --frames 50` run records GPU queries with CPU tracing and physical-call counting disabled and emits no ordinary latency results. Diagnostic windows use the requested frame count without the five-second minimum, to stay within the 256-record GPU capture budget; check dropped-record and availability fields. Profiling stops before any pixel capture; unfinished queries remain explicitly unavailable rather than prolonging the window with readback and transfer. Frame responses acknowledge submitted draws, not GPU retirement, so use steady-state throughput together with separate GPU observations. Retain ordinary throughput and diagnostic GPU reports separately. Still captures pause authored animation controllers and include a higher-resolution texture reference; the live system-monitor history remains dynamic and must be excluded from pixel-error comparisons. Reports preserve device, source/build identities, repeats, assets and owned-process evidence. Use an idle machine and interpret this device's results without extrapolating to other GPUs.

The [gallery CPU trace](../profiling/gallery-gui-trace.md) captures bounded World, System and fixed CPU spans through the real worker or native Host. Its maintained command exercises a physical browser slider drag or a native public gallery option update, retains completed images, and exports Chrome Trace/Perfetto JSON with exact identities, dropped-span counts and clock-correlation bounds. Optional worker CPU profiles remain separate until their clock relation is measured. Record the actual renderer and compositor arrangement; hardware WebGL does not establish hardware page composition.

Cockpit reports also retain optional Linux `/proc` CPU ticks and raw DRM client engine counters immediately outside each frame-sampling loop. Normalize their deltas by the recorded completed draw-sequence delta, including intervening draws. Host process CPU includes all its threads; graphics-engine busy time is driver-reported per client and excludes the client's CPU time. Preserve missing or decreasing counters as unavailable, and deduplicate DRM client identities. GPU query intervals, driver busy time and request latency have different scopes; cadence-sized query outliers must not be presented as isolated shader cost.

The [Blender streaming harness](blender-stream.md) compares full and indexed imports, checks command page bounds and pending source delivery, and captures matching completed frames. [Stress profiling](stress.md) supports worker CPU/allocation sampling and save/load stage measurements on verified hardware WebGL.
