import assert from "node:assert/strict";
import { writeFile } from "node:fs/promises";
import { basename, join } from "node:path";
import { gzipSync } from "node:zlib";
import type { HostProfiling } from "../../../packages/ipp-client/src/profiling.js";
import type { RenderDiagnostics } from "@ipp/client/diagnostics";
import type { ClientContext } from "../../../tools/shared-host/client.js";
import { waitUntil } from "../../../tools/shared-host/input-time.js";
import type { NativeInput } from "../../../tools/shared-host/native-input.js";
import { encodePng } from "../../../tools/shared-host/png.js";
import { image } from "../../../tools/shared-host/presentation.js";
import type { GalleryBenchmarkConfig } from "../scenarios/gallery.js";
import type { BoardCase } from "../scenarios/gui-cases.js";
import { openOrbit, type Orbit } from "../scenarios/gui-orbit.js";
import { inspectReadings } from "../scenarios/gui-orbit-telemetry.js";
import {
  targets,
  exercise,
  type InputSample,
} from "../scenarios/gui-orbit-input.js";
import {
  project,
  outside,
  panels,
  screen,
  spacing,
  captionHeight,
  type Panel,
} from "../scenarios/gui-orbit-layout.js";
import { canvasOutput } from "@ipp/client";
import { compareImages } from "../../harness/page/images.js";

const json = (value: unknown) =>
  JSON.stringify(value, (_, v) => (typeof v === "bigint" ? String(v) : v), 2);
function distribution(values: number[]) {
  const sorted = values.toSorted((a, b) => a - b);
  return {
    count: values.length,
    mean: values.reduce((a, b) => a + b, 0) / values.length,
    p50: sorted[Math.ceil(values.length * 0.5) - 1],
    p95: sorted[Math.ceil(values.length * 0.95) - 1],
    max: sorted.at(-1),
  };
}

function checkBodies(p: Panel, pixels: ArrayBuffer) {
  const u = new Uint32Array(pixels);
  return Object.fromEntries(
    p.cells.map((c) => {
      const [x0, y0] = project(p, p.degrees, c.x, c.y + captionHeight);
      const [x1, y1] = project(
        p,
        p.degrees,
        c.x + c.width,
        c.y + captionHeight + c.height,
      );
      assert.ok(
        x0 >= 0 && y0 >= 0 && x1 <= 1 && y1 <= 1,
        c.id + " clipped head on",
      );
      const colors = new Map<number, number>();
      let count = 0;
      for (
        let y = Math.ceil(y0 * screen.height) + 1;
        y < Math.floor(y1 * screen.height) - 1;
        y++
      ) {
        for (
          let x = Math.ceil(x0 * screen.width) + 1;
          x < Math.floor(x1 * screen.width) - 1;
          x++
        ) {
          const value = u[y * screen.width + x]!;
          colors.set(value, 1 + (colors.get(value) ?? 0));
          count++;
        }
      }
      const ink = count - Math.max(...colors.values());
      assert.ok(ink >= 8, c.id + " empty at " + p.degrees);
      return [c.id, ink];
    }),
  );
}

type OrbitFrame = () => Promise<{ sequence: bigint }>;

async function inputPose(
  orbit: Orbit,
  steps: number,
  i: number,
  input: NativeInput,
  frame: OrbitFrame,
  release?: number,
) {
  const degrees = ((i % steps) * 360) / steps;
  const begin = performance.now();
  const [{ reply, receivedAt }] = await Promise.all([
    input
      .dispatch({
        kind: "pointerMove",
        pointer: 1n,
        point: [0.5 + 0.18 * Math.sin(i / 16), 0.5 + 0.24 * Math.cos(i / 11)],
      })
      .then((reply) => ({ reply, receivedAt: performance.now() })),
    orbit.move(degrees, i),
  ]);
  const { outcome: pointer, dispatchedAt, acknowledgedAt } = reply;
  assert.equal(pointer.rejected, 0);
  const acknowledged = performance.now();
  const f = await frame();
  const end = performance.now();
  return {
    degrees,
    sequence: f.sequence,
    disposition: pointer.disposition,
    begin,
    dispatchDelayMs: begin - (release ?? begin),
    pointerDispatchMs: dispatchedAt - begin,
    workerAckMs: acknowledgedAt - dispatchedAt,
    deliveryMs: receivedAt - acknowledgedAt,
    pointerAckMs: receivedAt - begin,
    ackMs: acknowledged - begin,
    workMs: end - begin,
    completionMs: end - (release ?? begin),
  };
}

// Read back between windows. A full lap can exceed the bounded Host trace
// buffer, and paging an artifact while timing a pose would distort the result.
async function traceOrbit(
  orbit: Orbit,
  steps: number,
  input: NativeInput,
  frame: OrbitFrame,
  profiler: HostProfiling,
  glCalls: boolean,
  path: (suffix: string) => string,
) {
  const gpu = process.env.IPP_GUI_ORBIT_GPU ?? "frame";
  assert.ok(
    gpu === "off" || gpu === "frame" || gpu === "passes" || gpu === "all",
    "Invalid GPU scope selection",
  );
  const segments = [];
  const windowSize = 12;
  for (let first = 1; first <= steps; first += windowSize) {
    const last = Math.min(first + windowSize - 1, steps);
    const id = await profiler.start({
      counters: true,
      gpu,
      glCalls,
      trace: { maxEvents: 250_000 },
      maxArtifactBytes: 128 * 1024 * 1024,
    });
    try {
      const poses = [];
      for (let i = first; i <= last; i++) {
        const pose = await inputPose(orbit, steps, i, input, frame);
        poses.push({ ...pose, sequence: String(pose.sequence) });
      }
      const capture = await profiler.stop();
      const file = `trace-${first}.json.gz`;
      await writeFile(
        path(file),
        gzipSync(JSON.stringify({ poses, capture }), { level: 1 }),
      );
      assert.ok(capture.trace?.events.length, file);
      assert.equal(capture.trace.droppedEvents, "0", file);
      segments.push({
        first,
        last,
        file: basename(path(file)),
        events: capture.trace.events.length,
        gpuDropped: capture.gpu?.droppedRecords,
      });
    } finally {
      await profiler.release(id);
    }
  }
  return segments;
}

// Absolute deadlines include timer jitter. Never skip a late pose, move its
// deadline or start another pose before the preceding draw has completed.
async function pacedOrbit(
  orbit: Orbit,
  steps: number,
  laps: number,
  input: NativeInput,
  frame: OrbitFrame,
) {
  const period = 1000 / 60;
  const count = laps * steps;
  const poses = [];
  await input.send({ kind: "blur" });
  for (let i = -12; i <= 0; i++) {
    await orbit.move((i * 360) / steps, i);
    await frame();
  }
  const start = performance.now();
  for (let i = 1; i <= count; i++) {
    const release = start + (i - 1) * period;
    await waitUntil(release);
    poses.push(await inputPose(orbit, steps, i, input, frame, release));
  }
  const elapsedMs = performance.now() - start;
  const summary = {
    laps,
    count,
    elapsedMs,
    rate: (1000 * count) / Math.max(elapsedMs, count * period),
    routed: poses.filter((p) => p.disposition === "routed").length,
    missedDeadlines: poses.filter((p) => p.completionMs > period).length,
    overBudget: poses.filter((p) => p.workMs > period).length,
    dispatchDelayMs: distribution(poses.map((p) => p.dispatchDelayMs)),
    pointerAckMs: distribution(poses.map((p) => p.pointerAckMs)),
    pointerDispatchMs: distribution(poses.map((p) => p.pointerDispatchMs)),
    workerAckMs: distribution(poses.map((p) => p.workerAckMs)),
    deliveryMs: distribution(poses.map((p) => p.deliveryMs)),
    routedAckMs: distribution(
      poses
        .filter((p) => p.disposition === "routed")
        .map((p) => p.pointerAckMs),
    ),
    workMs: distribution(poses.map((p) => p.workMs)),
    completionMs: distribution(poses.map((p) => p.completionMs)),
  };
  assert.ok(summary.routed > 0, "No pointer moves reached a control");
  return { summary, poses };
}

export async function measureOrbit(
  context: ClientContext,
  config: GalleryBenchmarkConfig,
  theme: BoardCase["theme"],
  font: Uint8Array<ArrayBuffer>,
  diagnostics: RenderDiagnostics,
  key: string,
  profiler: HostProfiling | undefined,
) {
  const updates = process.env.IPP_GUI_ORBIT_UPDATES ?? "react";
  const fixedGestures = process.env.IPP_GUI_ORBIT_FIXED_GESTURES === "1";
  assert.ok(
    updates === "react" || updates === "direct" || updates === "bindings",
    "Expected react, bindings or direct updates",
  );
  const laps = Number(process.env.IPP_GUI_ORBIT_PACED_LAPS ?? 0);
  assert.ok(
    Number.isInteger(laps) && laps >= 0 && laps <= 8,
    "Expected 0..8 paced laps",
  );
  const trace = process.env.IPP_GUI_ORBIT_TRACE === "1";
  assert.ok(!trace || profiler, "Orbit tracing requires --instrumented");
  const orbit = await openOrbit(context, theme, font, updates);
  const { host } = context;
  const path = (suffix: string) => join(config.output, key + "-" + suffix);
  const save = (file: string, data: unknown) =>
    writeFile(path(file + ".json"), json(data));
  try {
    return await context.present(orbit.binding, async (view) => {
      await orbit.ready();
      let sequence = 0n;
      const options = () => ({
        afterSequence: sequence,
        afterOutputs: [orbit.binding.output],
      });
      async function frame() {
        const f = await host.presentation.frame(view, options());
        assert.ok(f.sequence > sequence && f.drawCalls > 0);
        assert.equal(f.failedDrawCalls, 0);
        sequence = f.sequence;
        return f;
      }
      await frame();
      const first = await diagnostics.statistics();
      const steps = Math.max(360, 360 * Math.ceil(config.frames / 360));
      async function capture(label?: string) {
        const cap = await host.presentation.capture(view, options());
        assert.equal(cap.failedDrawCalls, 0);
        sequence = cap.sequence;
        if (label) await writeFile(path(label + ".png"), encodePng(image(cap)));
        return cap.pixels;
      }
      // Only writes and frame fences in the timed windows. Sample one completed
      // draw per authored pose. The uncapped Host can draw more between poses.
      async function lap(name: "camera" | "normal" | "wide") {
        const broad = name === "wide";
        if (broad) await orbit.bounds(true);
        for (let i = 12; i >= 0; i--) {
          await orbit.move(
            (-i * 360) / steps,
            name === "camera" ? undefined : -i,
          );
          await frame();
        }
        const before = await diagnostics.statistics();
        const poses = [];
        const start = performance.now();
        for (let i = 1; i <= steps; i++) {
          const degrees = (i * 360) / steps;
          const begin = performance.now();
          await orbit.move(degrees, name === "camera" ? undefined : i);
          const commit = performance.now();
          const f = await frame();
          const time = performance.now();
          poses.push({
            degrees,
            ms: time - begin,
            commitMs: commit - begin,
            sequence: f.sequence,
            draws: f.drawCalls,
            triangles: f.triangles,
          });
        }
        const elapsedMs = performance.now() - start;
        const after = await diagnostics.statistics();
        if (broad) await orbit.bounds(false);
        const timing = {
          frames: steps,
          elapsedMs,
          framesPerSecond: (steps * 1000) / elapsedMs,
          meanFrameMs: elapsedMs / steps,
        };
        const summary = {
          timing,
          poseMs: distribution(poses.map((p) => p.ms)),
          commitMs: distribution(poses.map((p) => p.commitMs)),
          draws: distribution(poses.map((p) => p.draws)),
          triangles: distribution(poses.map((p) => p.triangles)),
          uploadedBytes:
            after.frame.totalUploadedBytes - before.frame.totalUploadedBytes,
          guiAllocations:
            after.gui.totalGuiAllocations - before.gui.totalGuiAllocations,
          guiRebuilds: after.gui.totalGuiRebuilds - before.gui.totalGuiRebuilds,
        };
        await save(name, { summary, poses, before, after });
        return summary;
      }
      const camera = await lap("camera");
      const [a, b] =
        config.repeat % 2
          ? [await lap("wide"), await lap("normal")]
          : [await lap("normal"), await lap("wide")];
      const [normal, wide] = config.repeat % 2 ? [b, a] : [a, b];
      async function verifyReadings(tick: number) {
        const fields = await Promise.all(
          orbit.stations.map(({ client, p }) =>
            inspectReadings(client, p, tick),
          ),
        );
        assert.equal(fields.flat().length, 382);
      }
      await verifyReadings(steps);
      const errors: string[] = [];
      const samples: InputSample[] = [];
      const picks: string[] = [];
      const ink: Record<string, number> = {};
      const observations: {
        degrees: number;
        draws: number;
        triangles: number;
        outsideView: string[];
        culled: string[];
      }[] = [];
      const pairs = [];
      const record = process.env.IPP_GUI_ORBIT_RECORD === "1";
      const input = await context.openNativeInput(view);
      let paced;
      let segments;
      let tick = steps + 1;
      try {
        const scripts = await Promise.all(
          orbit.stations.map((station) =>
            targets(station, orbit.controlHeight),
          ),
        );
        await save("targets", scripts);
        for (let i = 0; i <= steps; i++) {
          const degrees = (360 * i) / steps;
          await orbit.move(degrees, tick++);
          const f = await frame();
          const stats = await diagnostics.statistics();
          const records = new Map(
            stats.surfaces.surfaceCaches.map((s) => [s.entity, s.mode]),
          );
          assert.ok(
            panels.every((p) => records.has(orbit.ids[p.index]!)),
            "Missing per-panel Surface observations",
          );
          const outsideView = panels
            .filter((p) => outside(p, degrees))
            .map((p) => p.name);
          const culled = panels
            .filter((p) => records.get(orbit.ids[p.index]!) === "culled")
            .map((p) => p.name);
          observations.push({
            degrees,
            draws: f.drawCalls,
            triangles: f.triangles,
            outsideView,
            culled,
          });
          const station =
            orbit.stations[Math.floor(degrees / spacing) % panels.length]!;
          const { p } = station;
          if (record || degrees % 15 === 0) {
            const pixels = await capture("pose-" + String(i).padStart(4, "0"));
            if (degrees % spacing === 0 && i !== steps) {
              Object.assign(ink, checkBodies(p, pixels));
              const hit = await orbit.pick(view, 0.5, 0.5);
              assert.ok(
                hit.ok && hit.hit?.entity === orbit.ids[p.index],
                p.name + " center pick",
              );
            }
            if (degrees % spacing === spacing / 2) {
              const hit = await orbit.pick(view, 0.5, 0.5);
              assert.ok(
                hit.ok && hit.hit?.entity === orbit.lights[p.index],
                p.name + " beacon pick",
              );
              const pixel = new Uint8Array(
                pixels,
                4 * ((screen.height / 2) * screen.width + screen.width / 2),
                4,
              );
              assert.ok(
                Math.max(pixel[0]!, pixel[1]!) > 130,
                p.name + " missing beacon",
              );
              const point = [0.5, 0.5] as const;
              const down = await input.send({
                kind: "pointerDown",
                point,
                pointer: 2n,
              });
              assert.equal(down.applied, 0, p.name + " GUI behind beacon");
              await input.send({ kind: "pointerUp", point, pointer: 2n });
            }
            if (degrees % 15 === 0) {
              await orbit.bounds(true);
              const wideFrame = await frame();
              const broad = await diagnostics.statistics();
              const reference = await capture();
              const diff = compareImages(
                { ...screen, pixels },
                { ...screen, pixels: reference },
              );
              pairs.push({
                degrees,
                ...diff,
                draws: f.drawCalls,
                wideDraws: wideFrame.drawCalls,
                wideCulled: broad.surfaces.surfaceCaches.filter(
                  (s) => s.mode === "culled",
                ).length,
              });
              if (diff.changedFraction > 0.001) {
                await writeFile(
                  path("wide-" + i + ".png"),
                  encodePng({ ...screen, pixels: new Uint8Array(reference) }),
                );
                errors.push(
                  "Frame diverged with conservative bounds at " + degrees,
                );
              }
              await orbit.bounds(false);
              await frame();
            }
          }
          if (!Number.isInteger(degrees) || i === steps) continue;
          const ts = scripts[p.index]!;
          const t = ts[degrees - p.degrees];
          if (!t) continue;
          const [x, y] = project(p, degrees, t.x + t.w / 2, t.y + t.h / 2);
          const hit = await orbit.pick(view, x, y);
          try {
            assert.ok(
              hit.ok && hit.hit?.entity === orbit.ids[p.index],
              t.cell + " geometry miss",
            );
            picks.push(t.cell);
            // Normally move during each gesture. For deterministic comparisons
            // hold just this pose, so routing cannot race the next camera write.
            let angle = degrees;
            await exercise(
              station,
              t,
              degrees,
              input,
              async (action) => {
                if (!fixedGestures) angle += 360 / steps / 32;
                assert.ok(
                  angle < degrees + 360 / steps,
                  "Gesture exceeded pose interval",
                );
                const start = performance.now();
                const [{ reply, ackMs }] = await Promise.all([
                  action().then((reply) => ({
                    reply,
                    ackMs: performance.now() - start,
                  })),
                  orbit.move(angle, tick++),
                ]);
                const next = await host.presentation.frame(view, {
                  ...options(),
                  afterOutputs: [
                    orbit.binding.output,
                    canvasOutput(station.world.reference),
                  ],
                });
                sequence = next.sequence;
                assert.equal(next.failedDrawCalls, 0);
                return {
                  reply,
                  ackMs,
                  frameMs: performance.now() - start,
                  nextAngle: angle,
                };
              },
              samples,
              async (label) => {
                await capture(label + "-open");
              },
            );
          } catch (error) {
            errors.push(t.cell + ": " + String(error));
            await input.send({ kind: "blur" });
          }
          if (t === ts.at(-1)) {
            await input.send({ kind: "blur" });
            await save("input", { ink, picks, samples, errors });
          }
        }
        if (laps) {
          const result = await pacedOrbit(orbit, steps, laps, input, frame);
          paced = result.summary;
          await save("paced", result);
          await verifyReadings(paced.count);
        }
        if (trace && profiler) {
          await input.send({ kind: "blur" });
          await orbit.move(0, 0);
          await frame();
          segments = await traceOrbit(
            orbit,
            steps,
            input,
            frame,
            profiler,
            config.backend === "gles",
            path,
          );
          await verifyReadings(steps);
        }
      } finally {
        await input.close();
      }
      const coverage = panels.map((p) => ({
        name: p.name,
        offscreen: observations.filter((o) => o.outsideView.includes(p.name))
          .length,
        culled: observations.filter((o) => o.culled.includes(p.name)).length,
        falseCulls: observations.filter(
          (o) => o.culled.includes(p.name) && !o.outsideView.includes(p.name),
        ).length,
        reveals: observations.filter(
          (o, i) =>
            i > 0 &&
            observations[i - 1]!.culled.includes(p.name) &&
            !o.culled.includes(p.name),
        ).length,
      }));
      await save("visibility", { observations, coverage, pairs });
      await save("input", { ink, picks, samples, errors });
      assert.deepEqual(errors, []);
      assert.equal(picks.length, new Set(picks).size);
      assert.ok(
        coverage.every((p) => p.reveals === 2 && !p.falseCulls),
        "Incorrect surface culling",
      );
      assert.ok(
        pairs.every((p) => p.wideCulled === 0),
        "Control bounds rejected a panel",
      );
      assert.ok(
        normal.uploadedBytes > 0 && normal.guiRebuilds > 0,
        "Expected upload and GUI work for a changing orbit",
      );
      assert.ok(first.guiLayout?.complete, "Missing Host layout observations");
      const report = {
        updates,
        fixedGestures,
        paced,
        segments,
        camera,
        normal,
        wide,
        coverage,
        specimens: Object.keys(ink).length,
        picks: picks.length,
        beaconPicks: orbit.lights.length,
        panelPicks: panels.length,
        telemetryFields: panels.reduce(
          (total, p) => total + 1 + Math.max(0, p.rows - 1) * 5,
          0,
        ),
        ackMs: distribution(samples.map((s) => s.ackMs)),
        nextFrameMs: distribution(samples.map((s) => s.frameMs)),
        maxChangedPixels: Math.max(...pairs.map((p) => p.changedPixels)),
      };
      await save("summary", report);
      return {
        device: first.device,
        run: {
          name: "world-orbit",
          theme,
          projection: "flat",
          timing: normal.timing,
          orbit: report,
          raw: key + "-summary.json",
          capture: key + "-pose-0000.png",
        },
      };
    });
  } finally {
    await orbit.close();
  }
}
