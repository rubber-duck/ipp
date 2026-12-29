import type { RenderStatisticsSnapshot } from "@ipp/client/diagnostics";
import assert from "node:assert/strict";
import {
  compareFrames,
  count,
  intersectionOverUnion,
  mask,
  maskBounds,
  pixelDifference,
  type RgbaFrame,
} from "../../../harness/images.js";

export interface WorkloadFrame {
  width: number;
  height: number;
  devicePixelRatio: number;
  textPixels: number;
  triangles: number;
  drawCalls: number;
  failedDrawCalls: number;
  invalidCamera: boolean;
  /** Null in builds without diagnostics statistics. */
  statistics: RenderStatisticsSnapshot | null;
  /** Timings taken inside the page; see {@link TIMING_DEFINITIONS}. */
  inPage?: {
    updateToReadbackMs: number | null;
    updateMs: number | null;
    captureMs: number;
    readbackMs: number | null;
  };
}

/** GUI and Surface counters of a frame by name; absent groups contribute none. */
export function counters(frame: {
  readonly statistics: RenderStatisticsSnapshot | null;
}): Readonly<Record<string, unknown>> {
  return { ...frame.statistics?.gui, ...frame.statistics?.surfaces };
}

/** What each reported timing measures. */
export const TIMING_DEFINITIONS = {
  elapsedMs:
    "Node-side wall time from requesting a React workload update to having the next completed frame: includes the harness round trips to the page, base64 pixel transfer and writing the PNG artifact.",
  updateToReadbackMs:
    "In-page time from starting the React workload update to the next completed frame's pixels arriving in the page: React commit and acknowledgement, the frame that presents the update, GPU finish and readback, and the worker-to-page transfer.",
  updateMs:
    "In-page time from starting the React workload update until the runtime acknowledged it.",
  captureMs:
    "In-page time from requesting the next completed frame until its pixels arrived in the page.",
  readbackMs:
    "Worker time inside the capture to finish pending GPU work and read the pixels back (readPixels wait).",
} as const;

/** Batches and commands one GUI panel render committed to its Canvas World. */
interface CanvasEdits {
  requests: number;
  edits: number;
  /** Distinct entity components the commands addressed. */
  components: number;
  /** Field values written in place. */
  fields: number;
  /** Kinds of the commands that were not in-place field writes. */
  structural: string[];
}

export interface RetainedGuiDriver {
  call<T>(name: string, args?: readonly unknown[]): Promise<T>;
  /** Capture the frame after the latest acknowledged state, or with `next` the next frame. */
  capture(label: string, next?: boolean): Promise<WorkloadFrame>;
  /** Completed RGBA pixels of the latest capture with this label. */
  pixels(label: string): RgbaFrame;
}

/** GUI render counters every diagnostics render build exports; layout counters need a laid-out GUI. */
export const RETAINED_COUNTERS = [
  "guiBatches",
  "guiRebuilds",
  "guiHashes",
  "guiAllocations",
  "guiResidentBytes",
  "glyphMisses",
  "glyphPopulates",
  "glyphPopulationFailures",
  "glyphPageRetirements",
  "glyphPages",
  "glyphResidentBytes",
  "totalGuiRebuilds",
  "totalGuiHashes",
  "totalGuiAllocations",
  "totalGlyphMisses",
  "totalGlyphPopulates",
  "totalGlyphPopulationFailures",
  "totalGlyphPageRetirements",
  "guiLayoutReflows",
  "guiTextMeasurements",
  "totalGuiLayoutReflows",
  "totalGuiTextMeasurements",
] as const;

/**
 * Ordinary layout counters exist only while some World selects GUI layout (or
 * one has retired); the Host's membership evidence then carries a total.
 */
const LAYOUT_COUNTERS: ReadonlySet<string> = new Set([
  "guiLayoutReflows",
  "guiTextMeasurements",
  "totalGuiLayoutReflows",
  "totalGuiTextMeasurements",
]);

/**
 * Glyph atlas bounds for the atlas phase and the rest of the run. One unseen
 * window fits in two 512x512 pages, so three pages hold it while the sliding
 * windows exceed the budget. Idle expiry never elapses and some World always
 * demands glyphs, so every page retired after the first window is pressure
 * eviction.
 */
const ATLAS_LIMITS = { maxPages: 3, idlePageFrames: 0xffff_ffff };

/**
 * Bytes of one retained GUI shape record, one per box quad, as `GuiShapeRecord`
 * asserts beside its definition.
 */
const GUI_SHAPE_RECORD_BYTES = 192;

/** Terminal text pixels, as classified by the fixture's coverage count. */
const isText = (r: number, g: number, b: number) =>
  g > 160 && r > 120 && b > 120;

/** Scenario-owned GUI shape geometry in logical units (metres at density 1). */
const GUI_SHAPE = {
  width: 1.6,
  height: 1.2,
  borderWidth: 0.06,
  cornerRadius: 0.12,
} as const;

/** Per-frame and context-wide whole-Surface cache counters of render builds with Surfaces. */
export const SURFACE_CACHE_COUNTERS = [
  "surfaceCacheRepaints",
  "surfaceCacheReuses",
  "surfaceCacheDirect",
  "surfaceCacheFallbacks",
  "surfaceCacheAllocations",
  "surfaceCacheEntries",
  "surfaceCacheResidentBytes",
] as const;

/**
 * `--surface-cache` benchmark policy for the terminal panels: cached at every
 * distance, at the 160 px/m density of the 640 x 480 terminal view, and with the
 * highest refresh cap so every streamed update presents at its next frame.
 * Unchanged frames reuse the image; refresh-cap behaviour is asserted by the
 * surface-cache suite.
 */
export const BENCHMARK_SURFACE_CACHE_POLICY = {
  direct_distance: 0,
  resolution_scale: 1,
  max_refresh_hz: 240,
} as const;

export interface RetainedGuiOptions {
  /** Opt the terminal workload panels into whole-Surface caching. */
  surfaceCache?: typeof BENCHMARK_SURFACE_CACHE_POLICY;
}

/** Observable assertions are independent of the worker/process arrangement. */
export async function exerciseRetainedGui(
  driver: RetainedGuiDriver,
  retained: boolean,
  iterations: number,
  options: RetainedGuiOptions = {},
) {
  const { call } = driver;
  const cache = options.surfaceCache ? { cache: options.surfaceCache } : {};
  const terminal = {
    rows: 12,
    columns: 36,
    sequence: 0,
    mode: "idle",
    cursor: true,
    width: 640,
    height: 480,
    ...cache,
  };
  // Atlas pressure needs the largest glyph band, which serves text of 24 to 32
  // pixels; larger text draws its curves. These steps present directly, since a
  // cached image rasterizes at its policy density.
  const atlas = {
    rows: 9,
    columns: 21,
    mode: "unseen",
    cursor: true,
    width: 640,
    height: 480,
  };
  const samples: {
    label: string;
    config: Record<string, unknown>;
    elapsedMs: number;
    inPage: WorkloadFrame["inPage"] | null;
    frame: WorkloadFrame;
  }[] = [];
  const number = (
    frame: WorkloadFrame,
    key: (typeof RETAINED_COUNTERS)[number],
  ) => counters(frame)[key] as number;
  const checkFrame = (label: string, frame: WorkloadFrame) => {
    assert.equal(frame.failedDrawCalls, 0, label);
    // Missing statistics are unavailable, never a report of zero work.
    const layout = frame.statistics?.guiLayout;
    if (retained) assert.ok(layout, `${label}: GUI layout membership`);
    const laidOut = layout?.total != null;
    for (const key of RETAINED_COUNTERS)
      assert.equal(
        typeof counters(frame)[key],
        laidOut || !LAYOUT_COUNTERS.has(key) ? "number" : "undefined",
        `${label}: ${key}`,
      );
  };
  const capture = async (label: string, next = false) => {
    const frame = await driver.capture(label, next);
    checkFrame(label, frame);
    return frame;
  };
  /**
   * Submit a workload and capture the next completed frame, so cold atlas
   * work is observed before later frames finish populating it.
   */
  const measure = async (
    label: string,
    operation: string,
    config: Record<string, unknown>,
  ) => {
    const started = performance.now();
    const result = await call<Record<string, unknown> | undefined>(operation, [
      config,
    ]);
    const frame = await capture(label, true);
    samples.push({
      label,
      config,
      elapsedMs: performance.now() - started,
      inPage: frame.inPage ?? null,
      frame,
    });
    // Only the atlas phase may exceed the page budget and back off populations.
    if (retained && !label.startsWith("atlas"))
      assert.equal(number(frame, "glyphPopulationFailures"), 0, label);
    return { frame, result };
  };
  /**
   * Capture until the atlas has populated every demanded glyph and no batch
   * changes; analytic builds have no such state and settle after one frame.
   */
  const settle = async (label: string) => {
    for (let attempt = 1; attempt <= 120; attempt++) {
      const frame = await capture(label);
      if (
        !retained ||
        (number(frame, "glyphMisses") === 0 &&
          number(frame, "glyphPopulates") === 0 &&
          number(frame, "glyphPopulationFailures") === 0 &&
          number(frame, "guiRebuilds") === 0 &&
          frame.statistics!.frame.uploadedBytes === 0)
      )
        return { frame, attempts: attempt };
    }
    throw new Error(`${label}: retained presentation did not settle`);
  };
  const upload = (after: WorkloadFrame, before: WorkloadFrame) =>
    Number(after.statistics!.frame.totalUploadedBytes) -
    Number(before.statistics!.frame.totalUploadedBytes);
  /** Work accumulated by every rendered tick between two captures. */
  const since = (
    after: WorkloadFrame,
    before: WorkloadFrame,
    key: (typeof RETAINED_COUNTERS)[number],
  ) => number(after, key) - number(before, key);
  const glyphSets = await call<{ printable: number; unseen: number }>(
    "glyphSets",
  );

  // Each printable glyph misses on first use and populates once on reuse. The
  // initial terminal scene is withdrawn at its own viewport first: resizing
  // the presented view completes before the workload replaces the content, so
  // frames in between would otherwise redraw its text at the cold viewport's
  // glyph band.
  await call("clearWorkload");
  const { frame: initial } = await settle("initial");
  const cold = (await measure("cold", "workload", terminal)).frame;
  assert.ok(cold.textPixels > 100, "cold: visible glyph coverage");
  const { frame: warm, attempts: warmup } = await settle("warm");
  assert.ok(warm.textPixels > 100, "warm: visible glyph coverage");
  const coldWork = retained
    ? {
        misses: since(warm, initial, "totalGlyphMisses"),
        populates: since(warm, initial, "totalGlyphPopulates"),
        failures: since(warm, initial, "totalGlyphPopulationFailures"),
      }
    : null;
  if (retained) {
    assert.equal(
      coldWork!.populates,
      glyphSets.printable,
      "cold: each printable glyph populates once",
    );
    assert.ok(coldWork!.misses >= coldWork!.populates, "cold: atlas misses");
    assert.equal(coldWork!.failures, 0);
    assert.ok(number(warm, "glyphPages") > 0);
    assert.ok(number(warm, "guiResidentBytes") > 0);
  }

  const rotated = (
    await measure("oblique", "workload", { ...terminal, angle: 0.4 })
  ).frame;
  if (retained)
    assert.equal(
      upload(rotated, warm),
      0,
      "placement-only change reuses local geometry",
    );
  const front = (await measure("front", "workload", terminal)).frame;
  assert.equal(await call("equal", ["warm", "front"]), true);

  // WebGL presents the rear of the same retained content mirrored, as through glass.
  const rear = (
    await measure("rear", "workload", { ...terminal, angle: Math.PI })
  ).frame;
  const terminalMirror = await call<{
    contentPixels: number;
    mismatchedPixels: number;
    meanError: number;
  }>("mirrorComparison", ["front", "rear"]);
  assert.ok(
    terminalMirror.contentPixels > 10_000 &&
      terminalMirror.mismatchedPixels < terminalMirror.contentPixels * 0.01 &&
      terminalMirror.meanError < 1,
    `rear terminal must mirror the front: ${JSON.stringify(terminalMirror)}`,
  );
  if (retained)
    assert.equal(upload(rear, front), 0, "rear view reuses local geometry");

  // Cursor blink and typing uploads.
  const beforeBlink = (await measure("before-blink", "workload", terminal))
    .frame;
  assert.equal(await call("equal", ["warm", "before-blink"]), true);
  const blink = (
    await measure("blink", "workload", { ...terminal, cursor: false })
  ).frame;
  assert.equal(await call("equal", ["warm", "blink"]), false);
  const blinkUpload = upload(blink, beforeBlink);
  const beforeTyping = await capture("before-typing");
  const typed = (
    await measure("typing", "workload", {
      ...terminal,
      mode: "typing",
      sequence: 1,
    })
  ).frame;
  assert.equal(await call("equal", ["warm", "typing"]), false);
  const typingUpload = upload(typed, beforeTyping);
  if (retained) {
    assert.equal(
      number(blink, "guiResidentBytes"),
      number(warm, "guiResidentBytes"),
    );
  }

  const streaming: number[] = [];
  let previous = typed;
  for (let sequence = 1; sequence <= iterations; sequence++) {
    const frame = (
      await measure(`stream-${sequence}`, "workload", {
        ...terminal,
        mode: sequence % 2 ? "scroll" : "full",
        sequence,
      })
    ).frame;
    streaming.push(upload(frame, previous));
    previous = frame;
    if (retained) {
      assert.equal(
        number(frame, "guiResidentBytes"),
        number(warm, "guiResidentBytes"),
      );
      assert.equal(
        number(frame, "glyphResidentBytes"),
        number(warm, "glyphResidentBytes"),
      );
    }
  }
  // Every row changes when the screen scrolls or is replaced: one full upload
  // derives the glyph record size and the per-row bound from this run.
  const fullUpload = streaming[streaming.length - 1]!;
  const glyphQuads = terminal.rows * terminal.columns;
  const glyphRecordBytes = retained ? fullUpload / glyphQuads : null;
  if (retained) {
    assert.ok(
      streaming.every((bytes) => bytes === fullUpload),
      `each full replacement uploads the same geometry: ${streaming}`,
    );
    assert.ok(
      Number.isInteger(glyphRecordBytes) && glyphRecordBytes! > 0,
      `full replacement uploads whole glyph quads: ${fullUpload}`,
    );
    const rowBytes = fullUpload / terminal.rows;
    assert.ok(
      typingUpload > 0 && typingUpload <= rowBytes,
      `typing replaces at most one row: ${typingUpload} of ${rowBytes}`,
    );
    assert.ok(
      blinkUpload <= GUI_SHAPE_RECORD_BYTES,
      `cursor blink uploads at most one shape quad: ${blinkUpload}`,
    );
  }

  const panels = (
    await measure("three-panels", "workload", { ...terminal, panels: 3 })
  ).frame;
  if (retained) {
    assert.equal(
      number(panels, "glyphResidentBytes"),
      number(warm, "glyphResidentBytes"),
      "panels share font coverage",
    );
    assert.equal(
      number(panels, "guiResidentBytes"),
      3 * number(warm, "guiResidentBytes"),
    );
  }
  await measure("before-recovery", "workload", terminal);
  await call("recover");
  await settle("recovered");
  // Repopulated atlas slots may round coverage by one level at glyph edges.
  const recovered = compareFrames(
    driver.pixels("before-recovery"),
    driver.pixels("recovered"),
    2,
  );
  assert.equal(
    recovered.changedPixels,
    0,
    `recovery must restore the presented text: ${JSON.stringify(recovered)}`,
  );
  // Geometry-count churn must retire removed runs and atlas pages.
  const smaller = (
    await measure("smaller", "workload", { ...terminal, rows: 3, columns: 8 })
  ).frame;
  if (retained)
    assert.ok(
      number(smaller, "guiResidentBytes") < number(warm, "guiResidentBytes"),
    );

  // Unseen glyphs at a larger band grow the atlas past one page; sliding the
  // window through more glyphs than the page budget holds forces eviction.
  const window = atlas.rows * atlas.columns;
  const slide = Math.floor(window / 2);
  assert.ok(glyphSets.unseen >= 7 * slide + window, "unseen glyph set size");
  const atlasSteps: {
    label: string;
    populates: number | null;
    misses: number | null;
    failures: number | null;
    retirements: number | null;
    pages: number | null;
    attempts: number;
  }[] = [];
  let maximumPages = 0;
  let before = smaller;
  // Only GUI render builds own a glyph atlas; the budget applies at the next publication.
  if (retained) await call("glyphAtlasLimits", [ATLAS_LIMITS]);
  const atlasStep = async (label: string, sequence: number) => {
    await measure(label, "workload", { ...atlas, sequence });
    const { frame, attempts } = await settle(label);
    assert.ok(frame.textPixels > 100, `${label}: visible glyph coverage`);
    const step = {
      label,
      populates: retained ? since(frame, before, "totalGlyphPopulates") : null,
      misses: retained ? since(frame, before, "totalGlyphMisses") : null,
      failures: retained
        ? since(frame, before, "totalGlyphPopulationFailures")
        : null,
      retirements: retained
        ? since(frame, before, "totalGlyphPageRetirements")
        : null,
      pages: retained ? number(frame, "glyphPages") : null,
      attempts,
    };
    atlasSteps.push(step);
    before = frame;
    if (retained) {
      maximumPages = Math.max(maximumPages, step.pages!);
      assert.ok(
        step.pages! <= ATLAS_LIMITS.maxPages,
        `${label}: ${step.pages} pages exceed the configured budget`,
      );
    }
    return step;
  };
  const first = await atlasStep("atlas-0", 0);
  if (retained) {
    assert.ok(
      first.populates! >= window,
      "atlas-0: every unseen glyph populates",
    );
    assert.ok(
      first.pages! > 1,
      "an unseen glyph window grows the atlas past one page",
    );
  }
  for (let sequence = 1; sequence < 8; sequence++) {
    const step = await atlasStep(`atlas-${sequence}`, sequence);
    if (retained)
      assert.ok(
        step.populates! >= slide,
        `atlas-${sequence}: new glyphs populate`,
      );
  }
  // Eight windows demand more glyphs than the page budget retains. Each glyph
  // populates once while resident, so repopulating the first window proves its
  // entries were evicted during the run.
  const evicted = await atlasStep("atlas-return", 0);
  if (retained) {
    assert.ok(evicted.populates! > 0, "the first unseen window was evicted");
    const pressure = atlasSteps
      .slice(1)
      .reduce((total, step) => total + step.retirements!, 0);
    assert.ok(
      pressure > 0,
      `atlas pressure must retire pages within the budget: ${JSON.stringify(atlasSteps)}`,
    );
  }
  const repopulated = compareFrames(
    driver.pixels("atlas-0"),
    driver.pixels("atlas-return"),
    8,
  );
  assert.ok(
    repopulated.changedFraction < 0.001,
    `repopulated glyphs must present the same text: ${JSON.stringify(repopulated)}`,
  );

  const gui = retained ? await exerciseRetainedControls(driver, settle) : null;
  const worldSwitch = retained
    ? await exercisePresentedWorldSwitch(driver, settle)
    : null;

  await call("clearWorkload", [
    { width: terminal.width, height: terminal.height },
  ]);
  const empty = await capture("empty");
  assert.equal(empty.textPixels, 0);
  if (retained) {
    assert.equal(number(empty, "guiResidentBytes"), 0);
    assert.equal(number(empty, "glyphResidentBytes"), 0);
  }
  const surfaceCache = options.surfaceCache
    ? {
        policy: options.surfaceCache,
        warm: Object.fromEntries(
          SURFACE_CACHE_COUNTERS.map((key) => [
            key,
            counters(warm)[key] ?? null,
          ]),
        ),
        totals: Object.fromEntries(
          [
            "totalSurfaceCacheRepaints",
            "totalSurfaceCacheReuses",
            "totalSurfaceCacheDirect",
            "totalSurfaceCacheFallbacks",
            "totalSurfaceCacheAllocations",
          ].map((key) => [
            key,
            (samples.at(-1) ? counters(samples.at(-1)!.frame)[key] : null) ??
              null,
          ]),
        ),
        records: warm.statistics!.surfaces!.surfaceCaches ?? null,
      }
    : null;
  return {
    retained,
    surfaceCache,
    counters: retained ? "reported" : "unavailable",
    viewports: [
      ...new Set(samples.map(({ frame }) => `${frame.width}x${frame.height}`)),
    ],
    devicePixelRatio: warm.devicePixelRatio,
    terminal: { rows: terminal.rows, columns: terminal.columns },
    atlas: {
      rows: atlas.rows,
      columns: atlas.columns,
      pageBudget: ATLAS_LIMITS.maxPages,
      maximumPages: retained ? maximumPages : null,
      steps: atlasSteps,
    },
    cold: coldWork,
    uploads: {
      glyphRecordBytes,
      fullReplacement: retained ? fullUpload : null,
      typing: retained ? typingUpload : null,
      cursorBlink: retained ? blinkUpload : null,
    },
    warmupCaptures: warmup,
    mirror: { terminal: terminalMirror, gui: gui?.mirror ?? null },
    gui,
    worldSwitch,
    warm,
    samples,
    timings: streamingTimings(
      samples.filter(({ label }) => label.startsWith("stream-")),
    ),
    timing:
      "Update-to-readback latency of streamed workload updates, not frame rate or isolated GPU time; see timingDefinitions.",
    timingDefinitions: TIMING_DEFINITIONS,
  };
}

/** Median and 90th percentile of each timing over the streamed updates. */
function streamingTimings(
  samples: readonly {
    elapsedMs: number;
    inPage: WorkloadFrame["inPage"] | null;
  }[],
) {
  const summary = (values: readonly (number | null | undefined)[]) => {
    const sorted = values
      .filter((value): value is number => typeof value === "number")
      .sort((a, b) => a - b);
    if (sorted.length === 0) return null;
    const at = (fraction: number) =>
      Number(sorted[Math.round((sorted.length - 1) * fraction)]!.toFixed(2));
    return { median: at(0.5), p90: at(0.9), samples: sorted.length };
  };
  return {
    updates: samples.length,
    elapsedMs: summary(samples.map(({ elapsedMs }) => elapsedMs)),
    updateToReadbackMs: summary(
      samples.map(({ inPage }) => inPage?.updateToReadbackMs),
    ),
    updateMs: summary(samples.map(({ inPage }) => inPage?.updateMs)),
    captureMs: summary(samples.map(({ inPage }) => inPage?.captureMs)),
    readbackMs: summary(samples.map(({ inPage }) => inPage?.readbackMs)),
  };
}

/** GUI shapes, gradients, glow, glyphs and curves exist only in GUI builds. */
async function exerciseRetainedControls(
  driver: RetainedGuiDriver,
  settle: (
    label: string,
  ) => Promise<{ frame: WorkloadFrame; attempts: number }>,
) {
  const { call } = driver;
  const panel = async (
    variant: string,
    label: string,
    angle = 0,
    text?: { text?: string; color?: readonly number[] },
  ) => {
    const { pixelsPerMetre, canvasEdits } = await call<{
      pixelsPerMetre: number;
      canvasEdits: CanvasEdits;
    }>("guiPanel", [
      { variant, shape: GUI_SHAPE, angle, ...(text ? { label: text } : {}) },
    ]);
    const { frame } = await settle(label);
    assert.ok(
      Number(frame.statistics!.gui!.guiBatches) > 0,
      `${label}: retained GUI batches`,
    );
    return {
      frame,
      pixelsPerMetre,
      canvasEdits,
      pixels: driver.pixels(label),
    };
  };

  // Mixed content: gradient shape with glow, atlas glyphs and a curve drawing.
  const mixed = await panel("mixed", "gui-mixed");
  const classes = {
    gradient: (r: number, _g: number, b: number) => r > 200 && b < 90,
    glyphs: (r: number, g: number, b: number) =>
      g > 200 && g - r > 60 && g - b > 40,
    // The icon's #2468a0 evenodd frame.
    curve: (r: number, g: number, b: number) =>
      b > 120 && b - r > 80 && g < 140,
  };
  const content: Record<string, number> = {};
  for (const [name, select] of Object.entries(classes)) {
    const pixels = count(mask(mixed.pixels, select));
    content[name] = pixels;
    assert.ok(
      pixels > 200,
      `mixed GUI content lacks ${name}: ${pixels} pixels`,
    );
  }
  // Canvas density maps logical units to Surface metres: authored lengths
  // stay logical, so a Canvas state density update keeps the stored logical
  // extent and paints the whole panel (shape, border, radii, glow, glyphs and
  // curve) at half size about the Surface's top-left corner.
  type DensityState = { unitsPerMetre: number; extent: number[] };
  const dense = await call<DensityState>("guiPanelDensity", [2]);
  assert.deepEqual(
    dense,
    { unitsPerMetre: 2, extent: [3.8, 2.4].map(Math.fround) },
    `density 2 Canvas state: ${JSON.stringify(dense)}`,
  );
  const { frame: denseFrame } = await settle("gui-mixed-density");
  assert.ok(
    Number(denseFrame.statistics!.gui!.guiBatches) > 0,
    "gui-mixed-density: retained GUI batches",
  );
  // The evaluated CanvasBounds stay logical: the shape control keeps
  // its padded slot at density 2.
  const denseBounds = await call<number[] | null>("guiShapeBounds", []);
  assert.deepEqual(
    denseBounds?.map((value) => Math.round(value * 1000) / 1000),
    [0.3, 0.6, GUI_SHAPE.width, GUI_SHAPE.height],
    `density 2 shape bounds: ${JSON.stringify(denseBounds)}`,
  );
  const densePixels = driver.pixels("gui-mixed-density");
  // The 3.8 x 2.4 m Surface is centred in the orthographic view.
  const origin = [
    mixed.frame.width / 2 - 1.9 * mixed.pixelsPerMetre,
    mixed.frame.height / 2 - 1.2 * mixed.pixelsPerMetre,
  ] as const;
  const density: Record<string, unknown> = {};
  for (const [name, select] of Object.entries(classes)) {
    const full = mask(mixed.pixels, select);
    const half = mask(densePixels, select);
    const ratio = count(half) / count(full);
    assert.ok(
      ratio > 0.15 && ratio < 0.35,
      `density 2 must quarter the ${name} area: ${count(half)} of ${count(full)} pixels`,
    );
    const before = maskBounds(full, mixed.frame.width)!;
    const after = maskBounds(half, densePixels.width);
    assert.ok(after, `density 2 lost the ${name} content`);
    density[name] = { ratio, before, after };
    after.forEach((lane, index) => {
      const expected =
        origin[index % 2]! + (before[index]! - origin[index % 2]!) / 2;
      assert.ok(
        Math.abs(lane - expected) <= 3,
        `density 2 ${name} bounds ${JSON.stringify(after)} must halve ${JSON.stringify(before)} about ${JSON.stringify(origin)}`,
      );
    });
  }
  assert.deepEqual(await call<DensityState>("guiPanelDensity", [1]), {
    unitsPerMetre: 1,
    extent: [3.8, 2.4].map(Math.fround),
  });
  const { frame: restoredFrame } = await settle("gui-mixed-density-restored");
  assert.ok(
    Number(restoredFrame.statistics!.gui!.guiBatches) > 0,
    "gui-mixed-density-restored: retained GUI batches",
  );
  const restored = compareFrames(
    mixed.pixels,
    driver.pixels("gui-mixed-density-restored"),
    12,
  );
  assert.ok(
    restored.changedPixels <= 20,
    `restoring density 1 must restore the original paint: ${JSON.stringify(restored)}`,
  );
  density.restored = restored;

  const work = await exerciseLayoutWork(driver, panel, restoredFrame, classes);
  const withoutGlow = await panel(
    "mixed-without-glow",
    "gui-mixed-without-glow",
  );
  const glow = compareFrames(withoutGlow.pixels, mixed.pixels, 12);
  assert.ok(
    glow.changedPixels > 500,
    `glow must extend paint beyond the shape: ${JSON.stringify(glow)}`,
  );
  await panel("mixed", "gui-mixed-rear", Math.PI);
  const mirror = await call<{
    contentPixels: number;
    mismatchedPixels: number;
    meanError: number;
  }>("mirrorComparison", ["gui-mixed", "gui-mixed-rear"]);
  assert.ok(
    mirror.contentPixels > 10_000 &&
      mirror.mismatchedPixels < mirror.contentPixels * 0.01 &&
      mirror.meanError < 1,
    `rear GUI panel must mirror the front: ${JSON.stringify(mirror)}`,
  );

  // Sparse and filled controls under identical camera, viewport and DPR.
  const empty = await panel("empty", "gui-empty");
  await call("guiPanel", [
    { variant: "sparse", shape: { ...GUI_SHAPE, borderWidth: 0 }, angle: 0 },
  ]);
  const { frame: clear } = await settle("gui-transparent-borderless");
  assert.equal(clear.triangles, empty.frame.triangles);
  assert.equal(clear.drawCalls, empty.frame.drawCalls);
  assert.equal(
    compareFrames(empty.pixels, driver.pixels("gui-transparent-borderless"), 0)
      .changedPixels,
    0,
    "a transparent control with a zero-width border must leave the backing visible",
  );

  const filled = await panel("filled", "gui-filled");
  const sparse = await panel("sparse", "gui-sparse");
  for (const frame of [filled.frame, sparse.frame])
    assert.deepEqual(
      [frame.width, frame.height, frame.devicePixelRatio],
      [empty.frame.width, empty.frame.height, empty.frame.devicePixelRatio],
    );
  const pixelCount = empty.frame.width * empty.frame.height;
  let footprint = 0;
  let outline = 0;
  let outlineOutside = 0;
  let outlineAgrees = 0;
  let interior = 0;
  let interiorFilled = 0;
  // Linear [0.85, 0.25, 0.08] encoded as sRGB.
  const fill = [239, 137, 79];
  for (let index = 0; index < pixelCount; index++) {
    const inFootprint =
      pixelDifference(filled.pixels, empty.pixels, index) > 24;
    const inOutline = pixelDifference(sparse.pixels, empty.pixels, index) > 24;
    footprint += Number(inFootprint);
    if (inOutline) {
      outline++;
      outlineOutside += Number(!inFootprint);
      outlineAgrees += Number(
        pixelDifference(sparse.pixels, filled.pixels, index) <= 16,
      );
    } else if (inFootprint) {
      interior++;
      const offset = index * 4;
      interiorFilled += Number(
        fill.every(
          (value, channel) =>
            Math.abs(filled.pixels.pixels[offset + channel]! - value) <= 12,
        ),
      );
    }
  }
  const ppm = filled.pixelsPerMetre;
  const innerRadius = Math.max(
    GUI_SHAPE.cornerRadius - GUI_SHAPE.borderWidth,
    0,
  );
  const expectedInterior =
    ((GUI_SHAPE.width - 2 * GUI_SHAPE.borderWidth) *
      (GUI_SHAPE.height - 2 * GUI_SHAPE.borderWidth) -
      (4 - Math.PI) * innerRadius ** 2) *
    ppm ** 2;
  const sparseFilled = {
    footprint,
    outline,
    outlineOutside,
    outlineAgreement: outline ? outlineAgrees / outline : 0,
    interior,
    expectedInterior,
    interiorFillAgreement: interior ? interiorFilled / interior : 0,
    triangles: {
      sparse: sparse.frame.triangles,
      filled: filled.frame.triangles,
    },
  };
  assert.ok(
    outline > 0 &&
      outlineOutside <= outline * 0.01 &&
      sparseFilled.outlineAgreement >= 0.85,
    `sparse outline must match the filled border: ${JSON.stringify(sparseFilled)}`,
  );
  assert.ok(
    Math.abs(interior - expectedInterior) <= expectedInterior * 0.08 &&
      sparseFilled.interiorFillAgreement >= 0.95,
    `only the filled control covers its interior: ${JSON.stringify(sparseFilled)}`,
  );
  assert.ok(
    sparse.frame.triangles > filled.frame.triangles,
    `a sparse outline draws edge strips instead of an interior quad: ${JSON.stringify(sparseFilled.triangles)}`,
  );
  return { content, glow, density, work, mirror, sparseFilled };
}

/**
 * GUI work counters over the real transport: an unchanged frame does no layout
 * work, a paint-only edit commits one component edit in one batch to the
 * panel's Canvas World and measures no text, and a local text edit commits one
 * component edit that remeasures only that leaf. Only changing its intrinsic
 * size should trigger reflow. Layout totals are whole-Host
 * ordinary-layout work, so differences between two captures measure the work
 * between them.
 */
async function exerciseLayoutWork(
  driver: RetainedGuiDriver,
  panel: (
    variant: string,
    label: string,
    angle?: number,
    text?: { text?: string; color?: readonly number[] },
  ) => Promise<{
    frame: WorkloadFrame;
    canvasEdits: CanvasEdits;
    pixels: RgbaFrame;
  }>,
  settled: WorkloadFrame,
  classes: Record<string, (r: number, g: number, b: number) => boolean>,
) {
  const value = (frame: WorkloadFrame, key: string) =>
    Number(counters(frame)[key]);
  const since = (after: WorkloadFrame, before: WorkloadFrame) => ({
    reflows:
      value(after, "totalGuiLayoutReflows") -
      value(before, "totalGuiLayoutReflows"),
    measurements:
      value(after, "totalGuiTextMeasurements") -
      value(before, "totalGuiTextMeasurements"),
  });

  const unchanged = await driver.capture("gui-work-unchanged", true);
  const idle = {
    since: since(unchanged, settled),
    latest: [
      value(unchanged, "guiLayoutReflows"),
      value(unchanged, "guiTextMeasurements"),
    ],
  };
  assert.deepEqual(
    idle,
    { since: { reflows: 0, measurements: 0 }, latest: [0, 0] },
    `an unchanged frame must do no layout work: ${JSON.stringify(idle)}`,
  );

  const painted = await panel("mixed", "gui-work-paint", 0, {
    color: [1, 0.1, 0.9, 1],
  });
  const paint = {
    edits: painted.canvasEdits,
    since: since(painted.frame, unchanged),
    greenGlyphs: count(mask(painted.pixels, classes.glyphs!)),
  };
  // The edit changes the label's red, green and blue: one batch writes those
  // three fields of that one component in place, whether as field writes or
  // as one adopting component write, and nothing structural.
  assert.ok(
    paint.edits.requests === 1 &&
      paint.edits.components === 1 &&
      paint.edits.fields === 3 &&
      paint.edits.structural.length === 0 &&
      paint.since.measurements === 0 &&
      paint.since.reflows === 0 &&
      paint.greenGlyphs === 0,
    `a paint-only edit must commit one component edit without layout or text work: ${JSON.stringify(paint)}`,
  );

  // "Gui" and "GUI" occupy the same space in the fixture font. The ink
  // must still change when the placement can be reused.
  const labelInk = (frame: RgbaFrame) =>
    count(mask(frame, (r, g, b) => r > 180 && g < 150 && b > 180));
  const edited = await panel("mixed", "gui-work-text", 0, {
    text: "GUI",
    color: [1, 0.1, 0.9, 1],
  });
  const text = {
    edits: edited.canvasEdits,
    since: since(edited.frame, painted.frame),
    ink: labelInk(edited.pixels),
    changed: compareFrames(painted.pixels, edited.pixels, 12).changedPixels,
  };
  assert.ok(
    text.edits.requests === 1 &&
      text.edits.components === 1 &&
      text.edits.fields === 1 &&
      text.edits.structural.length === 0 &&
      text.since.reflows === 0 &&
      text.since.measurements === 1 &&
      text.ink > 200 &&
      text.changed > 100,
    `an equal-size edit must repaint and remeasure one leaf without reflow: ${JSON.stringify(text)}`,
  );

  const shorter = await panel("mixed", "gui-work-shorter", 0, {
    text: "G",
    color: [1, 0.1, 0.9, 1],
  });
  const resized = {
    edits: shorter.canvasEdits,
    since: since(shorter.frame, edited.frame),
    ink: labelInk(shorter.pixels),
  };
  assert.ok(
    resized.edits.requests === 1 &&
      resized.edits.components === 1 &&
      resized.edits.fields === 1 &&
      resized.edits.structural.length === 0 &&
      resized.since.reflows >= 1 &&
      resized.since.measurements === 1 &&
      resized.ink > 0 &&
      resized.ink < text.ink,
    `a narrower label must reflow and remove the old glyphs after one measurement: ${JSON.stringify(resized)}`,
  );
  return { idle, paint, text, resized };
}

/**
 * Presenting another World on the same graphics context releases the previous
 * World's retained batches and glyph atlas demand while the next World renders.
 * Later scenario steps address the second World.
 */
async function exercisePresentedWorldSwitch(
  driver: RetainedGuiDriver,
  settle: (
    label: string,
  ) => Promise<{ frame: WorkloadFrame; attempts: number }>,
) {
  const { call } = driver;
  const stats = (frame: WorkloadFrame) => ({
    failedDrawCalls: Number(frame.failedDrawCalls),
    guiBatches: Number(frame.statistics!.gui!.guiBatches),
    guiResidentBytes: Number(frame.statistics!.gui!.guiResidentBytes),
    glyphPages: Number(frame.statistics!.gui!.glyphPages),
    glyphResidentBytes: Number(frame.statistics!.gui!.glyphResidentBytes),
  });
  const panel = { shape: GUI_SHAPE };

  // The text-free panel's own batches, measured while World A presents it.
  await call("guiPanel", [{ ...panel, variant: "empty" }]);
  const alone = stats((await settle("world-a-empty")).frame);
  // In half the size, the label is small enough for stored glyphs.
  await call("guiPanel", [
    { ...panel, variant: "mixed", width: 320, height: 240 },
  ]);
  const first = stats((await settle("world-a-mixed")).frame);
  assert.ok(
    // Text joins the panel's per-Surface storage, which may already hold room for it.
    first.guiBatches > alone.guiBatches &&
      first.guiResidentBytes >= alone.guiResidentBytes &&
      first.glyphPages > 0,
    `World A must hold shape and glyph batches: ${JSON.stringify({ alone, first })}`,
  );

  // Pages without demand now retire at the next frame; World A's text
  // keeps its pages resident while it is presented.
  await call("glyphAtlasLimits", [{ maxPages: 3, idlePageFrames: 1 }]);
  for (let frame = 0; frame < 3; frame++)
    await driver.capture("world-a-held", true);
  const held = stats(await driver.capture("world-a-held", true));
  assert.ok(
    held.glyphPages > 0,
    `demanded pages retired: ${JSON.stringify(held)}`,
  );

  await call("presentSecondWorld", [{ ...panel, variant: "empty" }]);
  let second = stats(await driver.capture("world-b-empty", true));
  let attempts = 1;
  while (
    (second.guiResidentBytes > alone.guiResidentBytes ||
      second.glyphPages !== 0 ||
      second.glyphResidentBytes !== 0) &&
    attempts < 120
  ) {
    second = stats(await driver.capture("world-b-empty", true));
    attempts++;
  }
  // Only World B's identical panel stays resident, and no World demands glyphs.
  // Storage keeps room its history needed, so World A's panel storage may exceed
  // a fresh one; retaining it beside World B's would exceed it.
  assert.ok(
    second.guiResidentBytes > 0 &&
      second.guiResidentBytes <= alone.guiResidentBytes &&
      second.glyphPages === 0 &&
      second.glyphResidentBytes === 0,
    `World A's render caches outlived its presentation: ${JSON.stringify({ alone, first, second, attempts })}`,
  );
  assert.ok(
    second.guiBatches > 0 && second.failedDrawCalls === 0,
    `World B did not render its panel: ${JSON.stringify(second)}`,
  );
  const presented = compareFrames(
    driver.pixels("world-a-empty"),
    driver.pixels("world-b-empty"),
    8,
  );
  assert.ok(
    presented.changedFraction < 0.001,
    `World B must present the same panel through the same camera: ${JSON.stringify(presented)}`,
  );
  return { alone, first, held, second, attempts, presented };
}

export type RetainedGuiReport = Awaited<ReturnType<typeof exerciseRetainedGui>>;

/**
 * Per-label tolerances between analytic and atlas text. Atlas coverage is
 * resampled from band-sized rasters, so glyph edges differ slightly; the
 * reviewed software-GL baseline differs on at most 2.7% of pixels, with text
 * masks agreeing at 0.87 or better and atlas coverage 8% heavier at band 24.
 */
export const COMPARISON_TOLERANCE = {
  channelThreshold: 64,
  maxChangedFraction: 0.035,
  minTextAgreement: 0.85,
  textCoverageRatio: [0.85, 1.15],
} as const;

export interface LabelComparison {
  readonly label: string;
  readonly width: number;
  readonly height: number;
  readonly changedPixels: number;
  readonly changedFraction: number;
  readonly meanChannelDifference: number;
  readonly maxChannelDifference: number;
  readonly analyticTextPixels: number;
  readonly retainedTextPixels: number;
  readonly textAgreement: number;
  readonly textCoverageRatio: number;
  readonly withinTolerance: boolean;
}

/** Compare every label both builds captured; analytic frames are the expectation. */
export function compareBuildFrames(
  analytic: ReadonlyMap<string, RgbaFrame>,
  retained: ReadonlyMap<string, RgbaFrame>,
): LabelComparison[] {
  const labels = [...analytic.keys()].filter((label) => retained.has(label));
  assert.ok(labels.length > 10, `builds share only ${labels.length} labels`);
  return labels.map((label) =>
    compareGlyphFrame(label, analytic.get(label)!, retained.get(label)!),
  );
}

export function compareGlyphFrame(
  label: string,
  expected: RgbaFrame,
  actual: RgbaFrame,
): LabelComparison {
  const difference = compareFrames(
    expected,
    actual,
    COMPARISON_TOLERANCE.channelThreshold,
  );
  const expectedText = mask(expected, isText);
  const actualText = mask(actual, isText);
  const textAgreement = intersectionOverUnion(expectedText, actualText);
  const analyticTextPixels = count(expectedText);
  const retainedTextPixels = count(actualText);
  const textCoverageRatio =
    analyticTextPixels === 0
      ? retainedTextPixels === 0
        ? 1
        : Infinity
      : retainedTextPixels / analyticTextPixels;
  const [low, high] = COMPARISON_TOLERANCE.textCoverageRatio;
  return {
    label,
    width: expected.width,
    height: expected.height,
    ...difference,
    analyticTextPixels,
    retainedTextPixels,
    textAgreement,
    textCoverageRatio,
    withinTolerance:
      difference.changedFraction <= COMPARISON_TOLERANCE.maxChangedFraction &&
      textAgreement >= COMPARISON_TOLERANCE.minTextAgreement &&
      textCoverageRatio >= low &&
      textCoverageRatio <= high,
  };
}

export function assertBuildComparisons(
  comparisons: readonly LabelComparison[],
) {
  const failures = comparisons.filter(
    (comparison) => !comparison.withinTolerance,
  );
  assert.deepEqual(
    failures.map(({ label }) => label),
    [],
    `retained frames differ from analytic frames beyond tolerance: ${JSON.stringify(failures)}`,
  );
}

/** Screen-space coverage should stabilize even when the Host presents between calls. */
export async function exerciseGlyphReuse(
  call: RetainedGuiDriver["call"],
  pixels: (label: string) => Promise<RgbaFrame>,
) {
  const capture = (label: string) =>
    call<WorkloadFrame>("capture", [label, { next: true }]);
  await call("clearWorkload");
  const blank = await capture("blank");
  const { printable } = await call<{ printable: number }>("glyphSets");
  const terminal = {
    rows: 12,
    columns: 36,
    width: 640,
    height: 480,
    mode: "idle",
    sequence: 0,
    cursor: true,
  };
  await call("workload", [terminal]);
  const first = await capture("first");
  const warm = await capture("warm");
  const stable = await capture("stable");
  for (const frame of [first, warm, stable]) {
    assert.equal(frame.failedDrawCalls, 0);
    assert.ok(frame.drawCalls > 0 && frame.textPixels > 100);
  }
  const start = counters(blank);
  const end = counters(stable);
  assert.equal(
    Number(end.totalGlyphPopulates) - Number(start.totalGlyphPopulates),
    printable,
  );
  assert.ok(
    Number(end.totalGlyphMisses) - Number(start.totalGlyphMisses) >=
      2 * printable,
  );
  assert.equal(
    end.totalGlyphPopulationFailures,
    start.totalGlyphPopulationFailures,
  );
  assert.equal(end.glyphPages, 1);
  assert.equal(end.glyphPopulates, 0);
  assert.equal(end.glyphMisses, 0);
  assert.equal(end.totalGlyphPopulates, counters(warm).totalGlyphPopulates);
  assert.equal(warm.textPixels, stable.textPixels);
  // Replaying the same geometry must acknowledge a new publication. After a
  // one-row edit, neither the previous text nor just the damaged row may replay.
  await call("workload", [{ ...terminal, mode: "typing", sequence: 1 }]);
  for (const label of ["edit", "edited-full", "edited-replay"]) {
    const frame = await capture(label);
    assert.equal(frame.failedDrawCalls, 0);
    assert.ok(frame.drawCalls > 0);
    assert.equal(counters(frame).totalGlyphPopulates, end.totalGlyphPopulates);
  }
  const edited = await pixels("edit");
  assert.ok(compareFrames(await pixels("stable"), edited, 0).changedPixels > 0);
  for (const label of ["edited-full", "edited-replay"]) {
    assert.equal(
      compareFrames(edited, await pixels(label), 0).changedPixels,
      0,
    );
  }

  // Add a different alphabet over several GPU passes. A pass that clears an
  // occupied page destroys the original text even though the cache reports hits.
  const extra = {
    ...terminal,
    mode: "unseen",
    rows: 9,
    columns: 21,
  };
  await call("workload", [extra]);
  let added = 0;
  let pages = 0;
  for (let attempt = 0; attempt < 20; ++attempt) {
    const frame = await capture("additional");
    assert.equal(frame.failedDrawCalls, 0);
    assert.ok(frame.textPixels > 100);
    const stats = counters(frame);
    added = Number(stats.totalGlyphPopulates) - Number(end.totalGlyphPopulates);
    pages = Number(stats.glyphPages);
    if (added >= extra.rows * extra.columns && stats.glyphMisses === 0) break;
  }
  assert.equal(added, extra.rows * extra.columns);
  assert.ok(pages > 1);
  await call("workload", [terminal]);
  const restored = await capture("restored");
  assert.equal(restored.failedDrawCalls, 0);
  assert.equal(
    Number(counters(restored).totalGlyphPopulates),
    Number(end.totalGlyphPopulates) + added,
  );
  const comparison = compareFrames(
    await pixels("stable"),
    await pixels("restored"),
    0,
  );
  assert.equal(
    comparison.changedPixels,
    0,
    "extending the atlas must preserve all existing glyph pixels",
  );
  return { printable, start, end, added, pages, comparison };
}
