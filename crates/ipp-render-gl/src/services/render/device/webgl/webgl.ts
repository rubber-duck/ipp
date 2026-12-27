import { createCameraEffects } from "./camera-effects.js";
import {
  createWebGlWebImages,
  type WebGlElementImage,
} from "./webgl-web-images.js";
import { createWebGlCompletionFences } from "./webgl-completion-fences.js";
import { createWebGlTextureReadback } from "./webgl-texture-readback.js";
import { createWebGlCallCounts } from "./webgl-call-counts.js";
import { createWebGlGpuQueries } from "./webgl-gpu-queries.js";
import type { WebGlCommands } from "./webgl-types.js";
import { createWebGlTextures } from "./webgl-textures.js";
import { createWebGlMeshes } from "./webgl-meshes.js";
import { createWebGlPaths } from "./webgl-paths.js";
import {
  createWebGlPrograms,
  REQUIRED_VERTEX_ATTRIBUTES,
  type WebGlRenderProgram,
} from "./webgl-programs.js";
import {
  createWebGlFramebuffers,
  type WebGlTarget,
} from "./webgl-framebuffers.js";

declare const IPP_INSTRUMENTATION: boolean;

/** Host bindings for the Rust GL device. No scene data or draw preparation lives here. */
export interface WebGlHostExports {
  imports: WebAssembly.Imports[string];
  setMemory(memory: WebAssembly.Memory): void;
  /** Takes ownership, including when staging fails. Host capacity is reserved first. */
  stageWebImage(image: ImageBitmap): number;
  stageHtmlImage(image: WebGlElementImage): number;
  /** Releases an unconsumed staging name; stale names are inert. */
  releaseWebImage(id: number): void;
  resize(width: number, height: number): void;
  /**
   * Completed drawing buffer RGBA bytes in top-left row order. The drawing
   * buffer is not preserved after presentation, so call this in the same task
   * as the frame's `end_frame`, before the browser composites the canvas.
   */
  capture(): Uint8Array<ArrayBuffer>;
  isContextLost(): boolean;
  dispose(): void;
  loseContext(): void;
  restoreContext(): void;
  info(): Record<string, unknown>;
}

/** Retained GUI record storage laid out by a Rust-owned attribute table. */
type WebGlRetainedBatch = {
  vao: WebGLVertexArrayObject;
  vbo: WebGLBuffer;
  stride: number;
  bytes: number;
  /** Location, components and byte offset of each per-instance attribute. */
  attributes: readonly (readonly [number, number, number])[];
  /** First record the attribute pointers address; draws from another repoint them. */
  based: number;
};

/** Supply imports as `ipp_gl`; set memory after instantiate, before Rust attach. */
export function createWebGlDevice(canvas: OffscreenCanvas): WebGlHostExports {
  const context = canvas.getContext("webgl2", {
    alpha: false,
    antialias: false,
    depth: true,
    stencil: false,
    premultipliedAlpha: false,
    // Capture reads back in the rendering task, so compositing may swap buffers
    // instead of copying the frame.
    preserveDrawingBuffer: false,
  });
  if (!context) throw new Error("WebGL 2 is unavailable");
  const glCalls = IPP_INSTRUMENTATION
    ? createWebGlCallCounts(context)
    : undefined;
  const gl = glCalls?.gl ?? context;
  const gpuQueries = IPP_INSTRUMENTATION
    ? createWebGlGpuQueries(gl, glCalls)
    : undefined;
  function initializeAttributeDefaults(): void {
    // Generic values are context state, retained across VAO switches and draws.
    // This device owns the context and never assigns other constants to these
    // slots. Reapply them only when a restored context resets its state.
    gl.vertexAttrib3f(1, 1, 1, 1);
    gl.vertexAttrib3f(2, 0, 0, 0);
    gl.vertexAttrib3f(3, 1, 0, 0);
    gl.vertexAttrib3f(4, 0, 0, 0);
  }

  initializeAttributeDefaults();
  // The Rust shader emits sRGB-encoded values for this drawing buffer.
  gl.drawingBufferColorSpace = "srgb";
  // Capabilities belong to a context generation. Query them before any owned
  // framebuffer is bound, and again after restoration, never during statistics.
  function deviceCapabilities() {
    const debug = gl.getExtension("WEBGL_debug_renderer_info");
    return {
      version: gl.getParameter(gl.VERSION),
      shadingLanguage: gl.getParameter(gl.SHADING_LANGUAGE_VERSION),
      vendor: gl.getParameter(gl.VENDOR),
      renderer: gl.getParameter(gl.RENDERER),
      unmaskedRenderer: debug
        ? gl.getParameter(debug.UNMASKED_RENDERER_WEBGL)
        : null,
      unmaskedVendor: debug
        ? gl.getParameter(debug.UNMASKED_VENDOR_WEBGL)
        : null,
      maxVertexAttributes: gl.getParameter(gl.MAX_VERTEX_ATTRIBS),
      depthBits: gl.getParameter(gl.DEPTH_BITS),
      contextAttributes: gl.getContextAttributes(),
    };
  }

  let capabilities = deviceCapabilities();
  let maxViewport = gl.getParameter(gl.MAX_VIEWPORT_DIMS) as Int32Array;
  if (
    gl.isContextLost() ||
    !capabilities.contextAttributes?.depth ||
    capabilities.depthBits < 16 ||
    capabilities.maxVertexAttributes < REQUIRED_VERTEX_ATTRIBUTES ||
    maxViewport[0]! <= 0 ||
    maxViewport[1]! <= 0
  ) {
    throw new Error("WebGL 2 depth/attribute/viewport baseline unavailable");
  }

  let maxTextureSize = gl.getParameter(gl.MAX_TEXTURE_SIZE) as number;
  if (!(maxTextureSize > 0)) {
    throw new Error("WebGL texture size baseline unavailable");
  }

  let maxRenderbufferSize = gl.getParameter(gl.MAX_RENDERBUFFER_SIZE) as number;
  if (!(maxRenderbufferSize > 0)) {
    throw new Error("WebGL renderbuffer size baseline unavailable");
  }

  let surfaceDoubleSided: boolean | undefined;
  let boundProgram: WebGLProgram | null | undefined;
  let boundVertexArray: WebGLVertexArrayObject | null | undefined;
  let blendMode: number | undefined;
  function invalidateSubmission(): void {
    surfaceDoubleSided = undefined;
    boundProgram = undefined;
    boundVertexArray = undefined;
    blendMode = undefined;
    framebuffers.invalidateShadow();
  }

  let surfaceMultiDraw = gl.getExtension("WEBGL_multi_draw");
  let surfaceDrawCounts = new Int32Array(0);
  let surfaceDrawOffsets = new Int32Array(0);
  let canvasClipEpoch = 0;
  let canvasClipCount = 0;
  const canvasPlanes = new Float32Array(16 * 4);
  const clipUniforms = new WeakMap<
    WebGLProgram,
    { location: WebGLUniformLocation | null; epoch: number }
  >();
  let surfaceOwner = 0;
  let surfaceCutout = 0;
  const ownerUniforms = new WeakMap<
    WebGLProgram,
    { location: WebGLUniformLocation | null; value: number }
  >();

  function useProgram(program: WebGLProgram | null): void {
    if (boundProgram !== program) {
      gl.useProgram(program);
      boundProgram = program;
    }
    if (program) {
      if (canvasClipEpoch) {
        let clip = clipUniforms.get(program);
        if (!clip) {
          clip = {
            location: gl.getUniformLocation(program, "u_canvas_planes[0]"),
            epoch: 0,
          };
          clipUniforms.set(program, clip);
        }
        if (clip.epoch !== canvasClipEpoch) {
          clip.epoch = canvasClipEpoch;
          if (clip.location)
            gl.uniform4fv(
              clip.location,
              canvasPlanes,
              0,
              Math.min(16, canvasClipCount + 1) * 4,
            );
        }
      }
      let owner = ownerUniforms.get(program);
      if (!owner) {
        owner = {
          location: gl.getUniformLocation(program, "u_surface_owner"),
          value: -1,
        };
        ownerUniforms.set(program, owner);
      }
      if (owner.value !== surfaceOwner) {
        gl.uniform1f(owner.location, surfaceOwner);
        owner.value = surfaceOwner;
      }
    }
  }

  function bindVertexArray(vao: WebGLVertexArrayObject | null): void {
    if (boundVertexArray !== vao) {
      gl.bindVertexArray(vao);
      boundVertexArray = vao;
    }
  }

  let lossExtension = gl.getExtension("WEBGL_lose_context");
  let surfaceQuadVao: WebGLVertexArrayObject | null = null;
  const guiBatches = new Map<number, WebGlRetainedBatch>();
  const glyphAtlasPages = new Map<
    number,
    {
      texture: number;
      framebuffer: WebGLFramebuffer;
      width: number;
      height: number;
    }
  >();
  /** The bound atlas page and the target saved by the first begin. */
  let glyphAtlasTarget:
    | { width: number; height: number; saved: WebGlTarget }
    | undefined;
  /** Whole-Surface cache images keyed by never-reused `id()` handles. */
  const surfaceCacheTargets = new Map<
    number,
    {
      texture: WebGLTexture;
      ownership?: WebGLTexture;
      framebuffer: WebGLFramebuffer;
      depth?: WebGLRenderbuffer;
      width: number;
      height: number;
      activeWidth: number;
      activeHeight: number;
    }
  >();
  function surfaceOwnership(
    target: NonNullable<ReturnType<typeof surfaceCacheTargets.get>>,
    enabled: boolean,
  ): void {
    if (enabled === Boolean(target.ownership)) return;
    const previous = currentTarget();
    bindFramebuffers(target.framebuffer, target.framebuffer);
    try {
      if (enabled) {
        const ownership = gl.createTexture();
        if (!ownership) throw new Error("Surface ownership allocation failed");
        target.ownership = ownership;
        gl.activeTexture(gl.TEXTURE0);
        gl.bindTexture(gl.TEXTURE_2D, ownership);
        gl.texImage2D(
          gl.TEXTURE_2D,
          0,
          gl.RGBA8,
          target.width,
          target.height,
          0,
          gl.RGBA,
          gl.UNSIGNED_BYTE,
          null,
        );
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
        gl.bindTexture(gl.TEXTURE_2D, null);
      }
      gl.framebufferTexture2D(
        gl.FRAMEBUFFER,
        gl.COLOR_ATTACHMENT1,
        gl.TEXTURE_2D,
        enabled ? target.ownership! : null,
        0,
      );
      gl.drawBuffers(
        enabled
          ? [gl.COLOR_ATTACHMENT0, gl.COLOR_ATTACHMENT1]
          : [gl.COLOR_ATTACHMENT0],
      );
      if (!enabled) {
        gl.deleteTexture(target.ownership!);
        delete target.ownership;
      }
      if (gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE)
        throw new Error("Surface ownership framebuffer incomplete");
      check();
    } finally {
      bindFramebuffers(previous.framebuffer, previous.readFramebuffer);
    }
  }

  function bindSurfaceCutout(
    program: WebGlRenderProgram,
    target: NonNullable<ReturnType<typeof surfaceCacheTargets.get>>,
  ): void {
    programFloat(
      program,
      parameterLocation(program, "u_cutout_owner"),
      target.ownership ? surfaceCutout : 0,
    );
    programInt(program, parameterLocation(program, "u_surface_ownership"), 2);
    gl.activeTexture(gl.TEXTURE2);
    gl.bindSampler(2, null);
    gl.bindTexture(gl.TEXTURE_2D, target.ownership ?? target.texture);
    gl.activeTexture(gl.TEXTURE0);
  }

  /** The bound cache target and the host state saved when it was bound. */
  let surfaceCacheTarget:
    | {
        handle: number;
        width: number;
        height: number;
        saved: WebGlTarget;
        damage?: number[];
      }
    | undefined;

  function restoreSurfaceScissor(): void {
    const rect = surfaceCacheTarget?.damage;
    if (rect) {
      gl.enable(gl.SCISSOR_TEST);
      gl.scissor(rect[0]!, rect[1]!, rect[2]!, rect[3]!);
    } else gl.disable(gl.SCISSOR_TEST);
  }

  /** Rebind the host state saved when the cache target was bound, if any. */
  function restoreSurfaceCacheTarget(): void {
    const saved = surfaceCacheTarget;
    if (!saved) return;
    surfaceCacheTarget = undefined;
    restoreSurfaceScissor();
    bindFramebuffers(saved.saved.framebuffer, saved.saved.readFramebuffer);
    setViewport(saved.saved.viewport);
    setDepthMask(saved.saved.depthMask);
    // Repaint draws changed blending and depth writes behind the submission
    // cache; the next draw reapplies its state.
    blendMode = undefined;
  }

  /** Unbind unit 1 after a path draw, which also holds the shadow map. */
  function releaseBandTexture(): void {
    gl.bindTexture(gl.TEXTURE_2D, null);
    gl.activeTexture(gl.TEXTURE0);
    framebuffers.invalidateShadow();
  }

  function beginSurfaceBlend() {
    if (blendMode !== 2) {
      gl.enable(gl.BLEND);
      gl.blendEquation(gl.FUNC_ADD);
      gl.blendFuncSeparate(
        gl.SRC_ALPHA,
        gl.ONE_MINUS_SRC_ALPHA,
        gl.ONE,
        gl.ONE_MINUS_SRC_ALPHA,
      );
      setDepthMask(false);
      blendMode = 2;
    }
  }

  /** Antialiasing viewport of Surface draws: atlas page, then cache target, then drawing buffer. */
  function activeSurfaceViewport(): [number, number] {
    if (glyphAtlasTarget)
      return [glyphAtlasTarget.width, glyphAtlasTarget.height];
    if (surfaceCacheTarget)
      return [surfaceCacheTarget.width, surfaceCacheTarget.height];
    return [gl.drawingBufferWidth, gl.drawingBufferHeight];
  }
  const encoder = new TextEncoder();
  let memory: WebAssembly.Memory | undefined;
  let floatMemory: Float32Array<ArrayBuffer> | undefined;
  let nextId = 1;
  let disposed = false;
  let lastError = "WebGL operation failed";

  function live(): void {
    if (disposed) throw new Error("WebGL device disposed");
    if (gl.isContextLost()) throw new Error("WebGL context lost");
  }

  /**
   * Draws, uniforms, streams, retained-batch replacement and the frame start
   * poll `getError`, a synchronous round trip, only in exhaustive mode. The
   * Rust device decides which frame ends poll; every import checks loss.
   */
  let exhaustiveDrawChecks = false;
  // Kept Surface/Camera passes share one check at the owning frame's end.
  // A failed frame invalidates its derived images before they can be reused.
  let surfacePassPending = false;
  let surfacePassError: Error | undefined;
  function checkDraw(): void {
    if (exhaustiveDrawChecks) check();
  }

  function check(): void {
    live();
    const error = gl.getError();
    if (error !== gl.NO_ERROR) {
      const failure = new Error(`WebGL error 0x${error.toString(16)}`);
      // An intervening resource check may consume an earlier pass's error.
      // The frame must still reject all images whose validity is uncertain.
      if (surfacePassPending) surfacePassError ??= failure;
      throw failure;
    }
  }

  function id(): number {
    if (nextId > 0xffff_ffff)
      throw new Error("WebGL handle capacity exhausted");
    return nextId++;
  }

  function buffer(pointer: number, bytes: number, alignment = 1): ArrayBuffer {
    if (!memory) throw new Error("WebGL WASM memory has not been attached");
    const current = memory.buffer;
    if (
      !Number.isSafeInteger(pointer) ||
      !Number.isSafeInteger(bytes) ||
      pointer < 0 ||
      bytes < 0 ||
      pointer % alignment !== 0 ||
      pointer + bytes > current.byteLength
    ) {
      throw new Error("WebGL import memory range is invalid");
    }
    // Every import checks the current single-owner memory and its own live range.
    // Whole-memory views are refreshed after growth; no component range is cached.
    // GL copies synchronously and the bridge cannot reenter Rust.
    if (!(current instanceof ArrayBuffer)) {
      throw new Error("WebGL device requires unshared WASM memory");
    }
    return current;
  }

  function floats(pointer: number, count: number): Float32Array<ArrayBuffer> {
    return new Float32Array(buffer(pointer, count * 4, 4), pointer, count);
  }

  function words(pointer: number, count: number): Uint32Array<ArrayBuffer> {
    return new Uint32Array(buffer(pointer, count * 4, 4), pointer, count);
  }

  /** Point every attribute of `batch` at record `first`, advancing per instance. */
  const pointRetainedBatch = (batch: WebGlRetainedBatch, first: number) => {
    const base = first * batch.stride;
    for (const [location, components, offset] of batch.attributes) {
      gl.enableVertexAttribArray(location);
      gl.vertexAttribPointer(
        location,
        components,
        gl.FLOAT,
        false,
        batch.stride,
        base + offset,
      );
      gl.vertexAttribDivisor(location, 1);
    }
    batch.based = first;
  };

  /**
   * Allocate zeroed retained record storage described by a Rust-owned `#[repr(C)]`
   * layout table: stride, attribute count, then location, components and offset per
   * attribute. Every attribute advances once per instance: a record is one quad.
   */
  const createRetainedBatch = (
    byteLength: number,
    layoutPointer: number,
  ): number => {
    const header = words(layoutPointer, 2);
    const stride = header[0]!;
    const attributeCount = header[1]!;
    const table = words(layoutPointer + 8, attributeCount * 3);
    const attributes = Array.from(
      { length: attributeCount },
      (_, index) =>
        [
          table[index * 3]!,
          table[index * 3 + 1]!,
          table[index * 3 + 2]!,
        ] as const,
    );
    if (stride === 0 || stride % 4 !== 0 || byteLength % stride !== 0)
      throw new Error("GUI batch length does not match its layout");
    const vao = gl.createVertexArray();
    const vbo = gl.createBuffer();
    if (!vao || !vbo) {
      if (vao) gl.deleteVertexArray(vao);
      if (vbo) gl.deleteBuffer(vbo);
      throw new Error("GUI batch allocation failed");
    }
    const batch: WebGlRetainedBatch = {
      vao,
      vbo,
      stride,
      bytes: byteLength,
      attributes,
      based: 0,
    };
    bindVertexArray(vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, vbo);
    // WebGL initializes new buffer storage to zero: empty records.
    gl.bufferData(gl.ARRAY_BUFFER, byteLength, gl.DYNAMIC_DRAW);
    pointRetainedBatch(batch, 0);
    bindVertexArray(null);
    gl.bindBuffer(gl.ARRAY_BUFFER, null);

    try {
      check();
    } catch (error) {
      gl.deleteVertexArray(vao);
      gl.deleteBuffer(vbo);
      throw error;
    }
    const handle = id();
    guiBatches.set(handle, batch);
    return handle;
  };

  /** Write whole records into retained storage at a record-aligned byte offset. */
  const writeRetainedBatch = (
    batch: WebGlRetainedBatch | undefined,
    byteOffset: number,
    recordPointer: number,
    byteLength: number,
  ): void => {
    if (!batch) throw new Error("Stale GUI batch handle");
    if (
      byteOffset % batch.stride !== 0 ||
      byteLength % batch.stride !== 0 ||
      byteOffset + byteLength > batch.bytes
    )
      throw new Error("GUI batch write does not match its storage");
    const recordData = floats(recordPointer, byteLength / 4);
    // GL keeps the previous contents for queued draws that read them.
    gl.bindBuffer(gl.ARRAY_BUFFER, batch.vbo);
    gl.bufferSubData(gl.ARRAY_BUFFER, byteOffset, recordData);
    gl.bindBuffer(gl.ARRAY_BUFFER, null);
    // Outside exhaustive mode the device checks this frame's end instead.
    checkDraw();
  };

  function wholeFloats(
    pointer: number,
    count: number,
  ): Float32Array<ArrayBuffer> {
    const current = buffer(pointer, count * 4, 4);
    if (floatMemory?.buffer !== current)
      floatMemory = new Float32Array(current);
    return floatMemory;
  }

  function status(operation: () => number): number {
    try {
      live();
      return operation();
    } catch (error) {
      lastError = error instanceof Error ? error.message : String(error);
      return 0;
    }
  }

  function resize(width: number, height: number): void {
    live();
    if (
      !Number.isInteger(width) ||
      !Number.isInteger(height) ||
      width <= 0 ||
      height <= 0 ||
      width > maxViewport[0]! ||
      height > maxViewport[1]!
    ) {
      throw new Error("Invalid WebGL viewport dimensions");
    }
    if (canvas.width !== width) canvas.width = width;
    if (canvas.height !== height) canvas.height = height;
    if (gl.drawingBufferWidth !== width || gl.drawingBufferHeight !== height) {
      throw new Error("WebGL drawing buffer allocation did not match viewport");
    }
    checkDraw();
  }

  const commands: WebGlCommands = {
    get disposed() {
      return disposed;
    },
    get maxTextureSize() {
      return maxTextureSize;
    },
    id,
    status,
    check,
    checkDraw,
    buffer,
    floats,
    wholeFloats,
    useProgram,
    bindVertexArray,
    invalidateSubmission,
  };
  const textureStorage = createWebGlTextures(gl, commands);
  const { textures, textureExtents } = textureStorage;
  const shaderPrograms = createWebGlPrograms(
    gl,
    commands,
    textures,
    () => surfaceCacheTarget !== undefined || glyphAtlasTarget !== undefined,
  );
  const {
    programs,
    parameterLocation,
    programInt,
    programFloat,
    programVec4,
    programVec4At,
    programMatrixAt,
    matrixUniform,
    vector3Uniform,
    vector4Uniform,
    source,
  } = shaderPrograms;
  const pathStorage = createWebGlPaths(gl, commands, shaderPrograms, {
    beginSurfaceBlend,
    activeSurfaceViewport,
    releaseBandTexture,
  });

  const framebuffers = createWebGlFramebuffers(gl, commands, shaderPrograms, {
    get maxViewport() {
      return maxViewport;
    },
    invalidateBlend() {
      blendMode = undefined;
    },
    disableCulling() {
      gl.disable(gl.CULL_FACE);
      surfaceDoubleSided = true;
    },
  });
  const {
    bindFramebuffers,
    setViewport,
    setDepthMask,
    currentTarget,
    forgetFramebuffer,
    beginLinearTarget,
    presentLinearTarget,
  } = framebuffers;
  const cameraEffects = createCameraEffects(gl, {
    target: currentTarget,
    bind: bindFramebuffers,
    viewport: setViewport,
    depth: setDepthMask,
    invalidate: invalidateSubmission,
    compile: shaderPrograms.compile,
    check,
  });

  const meshStorage = createWebGlMeshes(
    gl,
    commands,
    shaderPrograms,
    textures,
    cameraEffects,
  );
  const { meshes } = meshStorage;
  const textureReadback = createWebGlTextureReadback(gl, {
    texture: (id) => textures.get(id),
    id,
    live,
    check,
    memory: buffer,
    target: framebuffers.readbackTarget,
    bind: bindFramebuffers,
  });

  const webImages = createWebGlWebImages(gl, {
    id,
    live,
    check,
    texture: (id) => {
      const object = textures.get(id);
      const size = textureExtents.get(id);
      return object && size
        ? { object, width: size[0], height: size[1] }
        : undefined;
    },
  });
  const completionFences = createWebGlCompletionFences(gl, { id, live, check });

  function resetResources(lost: boolean): void {
    textureReadback.reset(lost);
    webImages.reset();
    completionFences.reset(lost);
    cameraEffects.reset(lost);
    framebuffers.reset(lost);
    pathStorage.reset(lost);
    shaderPrograms.reset(lost);
    meshStorage.reset(lost);
    textureStorage.reset(lost);
    if (!lost) {
      for (const batch of guiBatches.values()) {
        gl.deleteVertexArray(batch.vao);
        gl.deleteBuffer(batch.vbo);
      }
      for (const page of glyphAtlasPages.values())
        gl.deleteFramebuffer(page.framebuffer);
      for (const target of surfaceCacheTargets.values()) {
        gl.deleteFramebuffer(target.framebuffer);
        gl.deleteTexture(target.texture);
        if (target.ownership) gl.deleteTexture(target.ownership);
        if (target.depth) gl.deleteRenderbuffer(target.depth);
      }
      gl.deleteVertexArray(surfaceQuadVao);
    }
    surfaceQuadVao = null;
    surfaceCacheTargets.clear();
    surfaceCacheTarget = undefined;
    guiBatches.clear();
    glyphAtlasPages.clear();
    glyphAtlasTarget = undefined;
    invalidateSubmission();
  }

  function lost(event: Event): void {
    event.preventDefault();
    if (IPP_INSTRUMENTATION) {
      gpuQueries!.reset();
      glCalls!.contextLost();
    }
    resetResources(true);
  }

  function restored(): void {
    initializeAttributeDefaults();
    capabilities = deviceCapabilities();
    resetResources(true);
    framebuffers.restore();
    gl.drawingBufferColorSpace = "srgb";
    if (IPP_INSTRUMENTATION) gpuQueries!.restore();
    maxViewport = gl.getParameter(gl.MAX_VIEWPORT_DIMS) as Int32Array;
    maxTextureSize = gl.getParameter(gl.MAX_TEXTURE_SIZE) as number;
    maxRenderbufferSize = gl.getParameter(gl.MAX_RENDERBUFFER_SIZE) as number;
    shaderPrograms.restore();
    lossExtension = gl.getExtension("WEBGL_lose_context");
    surfaceMultiDraw = gl.getExtension("WEBGL_multi_draw");
  }

  canvas.addEventListener("webglcontextlost", lost);
  canvas.addEventListener("webglcontextrestored", restored);

  const imports: WebAssembly.Imports[string] = {
    ...framebuffers.imports,
    ...meshStorage.imports,
    ...textureStorage.imports,
    ...shaderPrograms.imports,
    ...pathStorage.imports,
    set_draw_checks(enabled: number): void {
      exhaustiveDrawChecks = enabled !== 0;
    },
    viewport_limit(axis: number): number {
      if (disposed || gl.isContextLost()) return 0;
      return Math.min(
        maxViewport[axis === 0 ? 0 : 1]!,
        maxRenderbufferSize,
        maxTextureSize,
      );
    },
    set_alpha_blend(enabled: number): number {
      return status(() => {
        const mode = enabled ? 2 : 1;
        if (blendMode === mode) {
          checkDraw();
          return 1;
        }
        blendMode = mode;
        if (enabled) {
          gl.enable(gl.BLEND);
          gl.blendEquation(gl.FUNC_ADD);
          gl.blendFuncSeparate(
            gl.SRC_ALPHA,
            gl.ONE_MINUS_SRC_ALPHA,
            gl.ONE,
            gl.ONE_MINUS_SRC_ALPHA,
          );
        } else gl.disable(gl.BLEND);
        setDepthMask(!enabled);
        checkDraw();
        return 1;
      });
    },
    ...{
      set_surface_double_sided(enabled: number): number {
        return status(() => {
          if (surfaceDoubleSided === Boolean(enabled)) return 1;
          surfaceDoubleSided = Boolean(enabled);
          if (enabled !== 0) gl.disable(gl.CULL_FACE);
          else {
            gl.cullFace(gl.BACK);
            gl.enable(gl.CULL_FACE);
          }
          checkDraw();
          return 1;
        });
      },
    },
    ...{
      draw_surface_bitmap(
        programHandle: number,
        textureHandle: number,
        mvpPointer: number,
        placementPointer: number,
        clipPointer: number,
        colorPointer: number,
      ): number {
        return status(() => {
          const program = programs.get(programHandle >>> 0);
          const texture = textures.get(textureHandle >>> 0);
          if (!program || !texture)
            throw new Error("Stale surface bitmap handle");
          beginSurfaceBlend();
          if (!surfaceQuadVao) surfaceQuadVao = gl.createVertexArray();
          if (!surfaceQuadVao)
            throw new Error("Surface quad allocation failed");
          useProgram(program.object);
          const uniform = (name: string) => parameterLocation(program, name);
          programMatrixAt(program, program.mvp, mvpPointer >>> 0);
          programVec4At(
            program,
            uniform("u_placement"),
            placementPointer >>> 0,
          );
          programVec4At(program, uniform("u_clip"), clipPointer >>> 0);
          programVec4At(program, uniform("u_color"), colorPointer >>> 0);
          programInt(program, uniform("u_texture"), 0);
          // Unit 0 keeps the texture until the next draw that samples it.
          gl.activeTexture(gl.TEXTURE0);
          gl.bindTexture(gl.TEXTURE_2D, texture);
          bindVertexArray(surfaceQuadVao);
          gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
          checkDraw();
          return 1;
        });
      },
      set_canvas_clip(pointer: number, count: number): void {
        if (!count && !canvasClipCount) return;
        const planes = floats(pointer, count * 4);
        if (
          count === canvasClipCount &&
          planes.every((v, i) => v === canvasPlanes[i])
        )
          return;
        canvasPlanes.set(planes);
        if (count < 16) canvasPlanes[count * 4 + 3] = 0;
        canvasClipCount = count;
        canvasClipEpoch++;
      },
      set_surface_owner(owner: number): void {
        surfaceOwner = owner >>> 0;
      },
      set_surface_cutout(owner: number): void {
        surfaceCutout = owner >>> 0;
      },
      set_surface_cache_ownership(handle: number, enabled: number): number {
        return status(() => {
          const target = surfaceCacheTargets.get(handle >>> 0);
          if (!target || surfaceCacheTarget)
            throw new Error("Unavailable Surface ownership target");
          surfaceOwnership(target, Boolean(enabled));
          return 1;
        });
      },
      surface_cache_limit(): number {
        if (disposed || gl.isContextLost()) return 0;
        return Math.min(maxTextureSize, maxViewport[0]!, maxViewport[1]!);
      },
      create_surface_cache_target(width: number, height: number): number {
        return status(() => {
          width >>>= 0;
          height >>>= 0;
          const limit = Math.min(
            maxTextureSize,
            maxViewport[0]!,
            maxViewport[1]!,
          );
          if (width === 0 || height === 0 || width > limit || height > limit)
            throw new Error("Invalid Surface cache target dimensions");
          const texture = gl.createTexture();
          const framebuffer = gl.createFramebuffer();
          if (!texture || !framebuffer) {
            if (texture) gl.deleteTexture(texture);
            if (framebuffer) gl.deleteFramebuffer(framebuffer);
            throw new Error("Surface cache target allocation failed");
          }
          gl.activeTexture(gl.TEXTURE0);
          gl.bindTexture(gl.TEXTURE_2D, texture);
          // Linear sRGB storage matches the main target: blending runs in
          // linear space and sampling decodes before filtering.
          gl.texImage2D(
            gl.TEXTURE_2D,
            0,
            gl.SRGB8_ALPHA8,
            width,
            height,
            0,
            gl.RGBA,
            gl.UNSIGNED_BYTE,
            null,
          );
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
          gl.bindTexture(gl.TEXTURE_2D, null);
          const previous = currentTarget();
          bindFramebuffers(framebuffer, framebuffer);
          gl.framebufferTexture2D(
            gl.FRAMEBUFFER,
            gl.COLOR_ATTACHMENT0,
            gl.TEXTURE_2D,
            texture,
            0,
          );
          const complete =
            gl.checkFramebufferStatus(gl.FRAMEBUFFER) ===
            gl.FRAMEBUFFER_COMPLETE;
          if (complete) {
            setViewport([0, 0, width, height]);
            gl.clearColor(0, 0, 0, 0);
            gl.clear(gl.COLOR_BUFFER_BIT);
          }
          bindFramebuffers(previous.framebuffer, previous.readFramebuffer);
          setViewport(previous.viewport);
          try {
            if (!complete)
              throw new Error("Surface cache framebuffer incomplete");
            check();
          } catch (error) {
            gl.deleteTexture(texture);
            gl.deleteFramebuffer(framebuffer);
            throw error;
          }
          const handle = id();
          surfaceCacheTargets.set(handle, {
            texture,
            framebuffer,
            width,
            height,
            activeWidth: width,
            activeHeight: height,
          });
          return handle;
        });
      },
      resize_surface_cache_target(
        handle: number,
        width: number,
        height: number,
      ): number {
        return status(() => {
          const target = surfaceCacheTargets.get(handle >>> 0);
          if (!target) throw new Error("Stale Surface cache target handle");
          if (surfaceCacheTarget?.handle === handle >>> 0)
            throw new Error("Cannot resize the bound Surface cache target");
          width >>>= 0;
          height >>>= 0;
          const limit = Math.min(
            maxTextureSize,
            maxViewport[0]!,
            maxViewport[1]!,
          );
          if (width === 0 || height === 0 || width > limit || height > limit)
            throw new Error("Invalid Surface cache target dimensions");
          // Respecifying the attached level keeps the attachment; contents
          // are undefined until the next repaint clears them.
          gl.activeTexture(gl.TEXTURE0);
          gl.bindTexture(gl.TEXTURE_2D, target.texture);
          gl.texImage2D(
            gl.TEXTURE_2D,
            0,
            gl.SRGB8_ALPHA8,
            width,
            height,
            0,
            gl.RGBA,
            gl.UNSIGNED_BYTE,
            null,
          );
          if (target.ownership) {
            gl.bindTexture(gl.TEXTURE_2D, target.ownership);
            gl.texImage2D(
              gl.TEXTURE_2D,
              0,
              gl.RGBA8,
              width,
              height,
              0,
              gl.RGBA,
              gl.UNSIGNED_BYTE,
              null,
            );
          }
          gl.bindTexture(gl.TEXTURE_2D, null);
          if (target.depth) {
            gl.bindRenderbuffer(gl.RENDERBUFFER, target.depth);
            gl.renderbufferStorage(
              gl.RENDERBUFFER,
              gl.DEPTH_COMPONENT24,
              width,
              height,
            );
            gl.bindRenderbuffer(gl.RENDERBUFFER, null);
          }
          const previous = currentTarget();
          bindFramebuffers(target.framebuffer, target.framebuffer);
          const complete =
            gl.checkFramebufferStatus(gl.FRAMEBUFFER) ===
            gl.FRAMEBUFFER_COMPLETE;
          bindFramebuffers(previous.framebuffer, previous.readFramebuffer);
          if (!complete) throw new Error("Resized Surface target incomplete");
          target.width = width;
          target.height = height;
          target.activeWidth = width;
          target.activeHeight = height;
          check();
          return 1;
        });
      },
      set_surface_cache_target_active_size(
        handle: number,
        width: number,
        height: number,
      ): number {
        return status(() => {
          const target = surfaceCacheTargets.get(handle >>> 0);
          width >>>= 0;
          height >>>= 0;
          if (
            !target ||
            width === 0 ||
            height === 0 ||
            width > target.width ||
            height > target.height
          )
            throw new Error("Active Surface image exceeds capacity");
          target.activeWidth = width;
          target.activeHeight = height;
          return 1;
        });
      },
      begin_surface_cache_target(
        handle: number,
        damagePointer: number,
      ): number {
        return status(() => {
          const target = surfaceCacheTargets.get(handle >>> 0);
          if (!target) throw new Error("Stale Surface cache target handle");
          if (surfaceCacheTarget)
            throw new Error("Surface cache targets cannot nest");
          if (glyphAtlasTarget)
            throw new Error("Surface cache target inside atlas population");
          surfacePassPending = true;
          surfaceCacheTarget = {
            handle: handle >>> 0,
            width: target.activeWidth,
            height: target.activeHeight,
            saved: currentTarget(),
            ...(damagePointer
              ? { damage: Array.from(words(damagePointer >>> 0, 4)) }
              : {}),
          };
          bindFramebuffers(target.framebuffer, target.framebuffer);
          setViewport([0, 0, target.activeWidth, target.activeHeight]);
          restoreSurfaceScissor();
          gl.disable(gl.STENCIL_TEST);
          gl.disable(gl.DITHER); // Ownership IDs must remain exact.
          setDepthMask(false);
          // Repaints run outside begin_frame: every draw reapplies its blending.
          blendMode = undefined;
          gl.clearColor(0, 0, 0, 0);
          gl.clear(gl.COLOR_BUFFER_BIT);
          // The owning frame checks all repaints together.
          try {
            checkDraw();
          } catch (error) {
            restoreSurfaceCacheTarget();
            throw error;
          }
          return 1;
        });
      },
      begin_camera_target(handle: number, clearPointer: number): number {
        return status(() => {
          const target = surfaceCacheTargets.get(handle >>> 0);
          if (!target || surfaceCacheTarget || glyphAtlasTarget)
            throw new Error("Unavailable Camera target");
          surfacePassPending = true;
          surfaceCacheTarget = {
            handle: handle >>> 0,
            width: target.activeWidth,
            height: target.activeHeight,
            saved: currentTarget(),
          };
          try {
            invalidateSubmission();
            bindFramebuffers(target.framebuffer, target.framebuffer);
            setViewport([0, 0, target.activeWidth, target.activeHeight]);
            if (!target.depth) {
              const depth = gl.createRenderbuffer();
              if (!depth) throw new Error("Camera depth allocation failed");
              try {
                gl.bindRenderbuffer(gl.RENDERBUFFER, depth);
                gl.renderbufferStorage(
                  gl.RENDERBUFFER,
                  gl.DEPTH_COMPONENT24,
                  target.width,
                  target.height,
                );
                gl.framebufferRenderbuffer(
                  gl.FRAMEBUFFER,
                  gl.DEPTH_ATTACHMENT,
                  gl.RENDERBUFFER,
                  depth,
                );
                if (
                  gl.checkFramebufferStatus(gl.FRAMEBUFFER) !==
                  gl.FRAMEBUFFER_COMPLETE
                )
                  throw new Error("Camera target incomplete");
                check();
                target.depth = depth;
              } catch (error) {
                gl.deleteRenderbuffer(depth);
                throw error;
              }
            }
            const clear = floats(clearPointer >>> 0, 4);
            gl.enable(gl.DEPTH_TEST);
            gl.enable(gl.CULL_FACE);
            gl.disable(gl.BLEND);
            gl.disable(gl.SCISSOR_TEST);
            gl.disable(gl.DITHER);
            gl.disable(gl.POLYGON_OFFSET_FILL);
            gl.disable(gl.SAMPLE_ALPHA_TO_COVERAGE);
            gl.disable(gl.SAMPLE_COVERAGE);
            gl.disable(gl.RASTERIZER_DISCARD);
            gl.disable(gl.STENCIL_TEST);
            gl.depthFunc(gl.LESS);
            setDepthMask(true);
            gl.colorMask(true, true, true, true);
            gl.frontFace(gl.CCW);
            gl.cullFace(gl.BACK);
            gl.clearColor(clear[0]!, clear[1]!, clear[2]!, clear[3]!);
            gl.clearDepth(1);
            gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
            checkDraw();
            return 1;
          } catch (error) {
            restoreSurfaceCacheTarget();
            throw error;
          }
        });
      },
      end_surface_cache_target(): number {
        return status(() => {
          restoreSurfaceCacheTarget();
          surfacePassPending = true;
          checkDraw();
          return 1;
        });
      },
      draw_surface_cache(
        programHandle: number,
        handle: number,
        mvpPointer: number,
        sizePointer: number,
        clipPointer: number,
        opacity: number,
      ): number {
        return status(() => {
          const program = programs.get(programHandle >>> 0);
          const target = surfaceCacheTargets.get(handle >>> 0);
          if (!program || !target)
            throw new Error("Stale Surface cache handle");
          if (surfaceCacheTarget?.handle === handle >>> 0)
            throw new Error("Cannot sample the bound Surface cache target");
          const size = floats(sizePointer >>> 0, 2);
          const width = size[0]!;
          const height = size[1]!;
          if (!(width > 0 && height > 0))
            throw new Error("Invalid Surface cache composite size");
          if (blendMode !== 4) {
            // Premultiplied colour: opacity was applied once when painting.
            gl.enable(gl.BLEND);
            gl.blendEquation(gl.FUNC_ADD);
            gl.blendFuncSeparate(
              gl.ONE,
              gl.ONE_MINUS_SRC_ALPHA,
              gl.ONE,
              gl.ONE_MINUS_SRC_ALPHA,
            );
            setDepthMask(false);
            blendMode = 4;
          }
          if (!surfaceQuadVao) surfaceQuadVao = gl.createVertexArray();
          if (!surfaceQuadVao)
            throw new Error("Surface quad allocation failed");
          useProgram(program.object);
          const uniform = (name: string) => parameterLocation(program, name);
          programMatrixAt(program, program.mvp, mvpPointer >>> 0);
          programVec4(program, uniform("u_placement"), 0, 0, width, height);
          const clip = floats(clipPointer >>> 0, 4);
          programVec4(
            program,
            uniform("u_clip"),
            clip[0]!,
            clip[1]!,
            clip[2]!,
            clip[3]!,
          );
          programFloat(program, uniform("u_opacity"), opacity);
          programVec4(
            program,
            uniform("u_image_area"),
            target.activeWidth,
            target.activeHeight,
            target.width,
            target.height,
          );
          programInt(program, uniform("u_surface_cache"), 0);
          bindSurfaceCutout(program, target);
          gl.activeTexture(gl.TEXTURE0);
          gl.bindTexture(gl.TEXTURE_2D, target.texture);
          bindVertexArray(surfaceQuadVao);
          gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
          // A later repaint of this image never samples its own target.
          gl.bindTexture(gl.TEXTURE_2D, null);
          // Composites are routine draws; the frame end reports their errors.
          checkDraw();
          return 1;
        });
      },
      draw_surface_image_mesh(
        programHandle: number,
        handle: number,
        meshHandle: number,
        mvpPointer: number,
        sizePointer: number,
        clipPointer: number,
        opacity: number,
        flipImage: number,
        rangesPointer: number,
        rangeCount: number,
      ): number {
        return status(() => {
          const program = programs.get(programHandle >>> 0);
          const target = surfaceCacheTargets.get(handle >>> 0);
          const mesh = meshes.get(meshHandle >>> 0);
          rangeCount >>>= 0;
          if (!program || !target || !mesh || !mesh.uv)
            throw new Error("Stale Surface image mesh handle");
          if (surfaceCacheTarget?.handle === handle >>> 0)
            throw new Error("Surface image feedback loop");
          const ranges = words(rangesPointer >>> 0, rangeCount * 2);
          if (surfaceDrawCounts.length < rangeCount) {
            surfaceDrawCounts = new Int32Array(rangeCount);
            surfaceDrawOffsets = new Int32Array(rangeCount);
          }
          for (let i = 0; i < rangeCount; i++) {
            const first = ranges[i * 2]!,
              count = ranges[i * 2 + 1]!;
            if (first + count > mesh.count || first % 3 || count % 3)
              throw new Error("Invalid Surface image mesh draw");
            surfaceDrawCounts[i] = count;
            surfaceDrawOffsets[i] = first * 2;
          }
          if (blendMode !== 4) {
            gl.enable(gl.BLEND);
            gl.blendEquation(gl.FUNC_ADD);
            gl.blendFuncSeparate(
              gl.ONE,
              gl.ONE_MINUS_SRC_ALPHA,
              gl.ONE,
              gl.ONE_MINUS_SRC_ALPHA,
            );
            blendMode = 4;
          }
          setDepthMask(false);
          useProgram(program.object);
          const uniform = (name: string) => parameterLocation(program, name);
          programMatrixAt(program, program.mvp, mvpPointer >>> 0);
          const size = floats(sizePointer >>> 0, 2);
          programVec4(
            program,
            uniform("u_placement"),
            0,
            0,
            size[0]!,
            size[1]!,
          );
          const clip = floats(clipPointer >>> 0, 4);
          programVec4(
            program,
            uniform("u_clip"),
            clip[0]!,
            clip[1]!,
            clip[2]!,
            clip[3]!,
          );
          programFloat(program, uniform("u_opacity"), opacity);
          programInt(program, uniform("u_image_flip"), flipImage ? 1 : 0);
          programVec4(
            program,
            uniform("u_image_area"),
            target.activeWidth,
            target.activeHeight,
            target.width,
            target.height,
          );
          programInt(program, uniform("u_surface_cache"), 0);
          bindSurfaceCutout(program, target);
          gl.activeTexture(gl.TEXTURE0);
          gl.bindSampler(0, null);
          gl.bindTexture(gl.TEXTURE_2D, target.texture);
          bindVertexArray(mesh.vao);
          if (surfaceMultiDraw && rangeCount > 1) {
            surfaceMultiDraw.multiDrawElementsWEBGL(
              gl.TRIANGLES,
              surfaceDrawCounts,
              0,
              gl.UNSIGNED_SHORT,
              surfaceDrawOffsets,
              0,
              rangeCount,
            );
          } else {
            for (let i = 0; i < rangeCount; i++)
              gl.drawElements(
                gl.TRIANGLES,
                surfaceDrawCounts[i]!,
                gl.UNSIGNED_SHORT,
                surfaceDrawOffsets[i]!,
              );
          }
          gl.bindTexture(gl.TEXTURE_2D, null);
          checkDraw();
          return 1 + (surfaceMultiDraw && rangeCount > 1 ? 1 : rangeCount);
        });
      },
      delete_surface_cache_target(handle: number): void {
        const target = surfaceCacheTargets.get(handle >>> 0);
        if (!target) return;
        surfaceCacheTargets.delete(handle >>> 0);
        forgetFramebuffer(target.framebuffer);
        if (!disposed && !gl.isContextLost()) {
          gl.deleteFramebuffer(target.framebuffer);
          gl.deleteTexture(target.texture);
          if (target.ownership) gl.deleteTexture(target.ownership);
          if (target.depth) gl.deleteRenderbuffer(target.depth);
        }
      },
    },
    // GUI boxes, retained batches and glyph atlases; omitted from non-GUI bridges.
    ...{
      create_gui_batch(byteLength: number, layoutPointer: number): number {
        return status(() =>
          createRetainedBatch(byteLength >>> 0, layoutPointer >>> 0),
        );
      },
      write_gui_batch(
        batchHandle: number,
        byteOffset: number,
        vertexPointer: number,
        byteLength: number,
      ): number {
        return status(() => {
          writeRetainedBatch(
            guiBatches.get(batchHandle >>> 0),
            byteOffset >>> 0,
            vertexPointer >>> 0,
            byteLength >>> 0,
          );
          return 1;
        });
      },
      delete_gui_batch(batchHandle: number): void {
        const batch = guiBatches.get(batchHandle >>> 0);
        if (batch) {
          guiBatches.delete(batchHandle >>> 0);
          gl.deleteVertexArray(batch.vao);
          gl.deleteBuffer(batch.vbo);
        }
      },
      set_surface_paint(programHandle: number, pointer: number): number {
        return status(() => {
          const program = programs.get(programHandle >>> 0);
          if (!program) throw new Error("Stale analytic paint program handle");
          useProgram(program.object);
          const location = parameterLocation(program, "u_path_paint");
          if (location) gl.uniform4fv(location, floats(pointer, 4));
          checkDraw();
          return 1;
        });
      },
      set_gui_paint_blocks(
        programHandle: number,
        pointer: number,
        count: number,
      ): number {
        return status(() => {
          const program = programs.get(programHandle >>> 0);
          if (!program) throw new Error("Stale canvas program handle");
          pointer >>>= 0;
          count >>>= 0;
          if (count === 0) return 1;
          const location = parameterLocation(program, "u_paint_blocks");
          if (location) {
            useProgram(program.object);
            gl.uniform4fv(
              location,
              wholeFloats(pointer, count * 4),
              pointer / 4,
              count * 4,
            );
          }
          checkDraw();
          return 1;
        });
      },
      draw_gui_batch(
        programHandle: number,
        batchHandle: number,
        atlasHandle: number,
        mvpPointer: number,
        first: number,
        count: number,
      ): number {
        return status(() => {
          const program = programs.get(programHandle >>> 0);
          if (!program) throw new Error("Stale GUI batch program handle");
          const batch = guiBatches.get(batchHandle >>> 0);
          if (!batch) throw new Error("Stale GUI batch handle");
          first >>>= 0;
          count >>>= 0;
          if ((first + count) * batch.stride > batch.bytes)
            throw new Error("GUI batch draw exceeds its storage");
          let atlas: WebGLTexture | undefined;
          if (atlasHandle >>> 0 !== 0) {
            atlas = textures.get(atlasHandle >>> 0);
            if (!atlas) throw new Error("Stale glyph atlas texture handle");
          }
          beginSurfaceBlend();
          useProgram(program.object);
          programMatrixAt(program, program.mvp, mvpPointer >>> 0);
          const [viewportWidth, viewportHeight] = activeSurfaceViewport();
          programVec4(
            program,
            parameterLocation(program, "u_viewport"),
            viewportWidth,
            viewportHeight,
            0,
            0,
          );
          programInt(program, parameterLocation(program, "u_atlas"), 0);
          // A glyph range binds its atlas. Shape ranges never sample unit 0 but
          // still clear it, so no leftover integer curve texture stays bound there.
          gl.activeTexture(gl.TEXTURE0);
          gl.bindTexture(gl.TEXTURE_2D, atlas ?? null);
          bindVertexArray(batch.vao);
          // Instanced draws have no base instance: a draw from another first
          // record repoints the attributes at it.
          if (batch.based !== first) {
            gl.bindBuffer(gl.ARRAY_BUFFER, batch.vbo);
            pointRetainedBatch(batch, first);
            gl.bindBuffer(gl.ARRAY_BUFFER, null);
          }
          gl.drawArraysInstanced(gl.TRIANGLES, 0, 6, count);
          checkDraw();
          return 1;
        });
      },
      create_glyph_atlas_page(width: number, height: number): number {
        return status(() => {
          width >>>= 0;
          height >>>= 0;
          const texture = gl.createTexture();
          const framebuffer = gl.createFramebuffer();
          if (!texture || !framebuffer) {
            if (texture) gl.deleteTexture(texture);
            if (framebuffer) gl.deleteFramebuffer(framebuffer);
            throw new Error("Glyph atlas allocation failed");
          }
          gl.activeTexture(gl.TEXTURE0);
          gl.bindTexture(gl.TEXTURE_2D, texture);
          // Single-channel coverage; the text shader samples red.
          gl.texImage2D(
            gl.TEXTURE_2D,
            0,
            gl.R8,
            width,
            height,
            0,
            gl.RED,
            gl.UNSIGNED_BYTE,
            null,
          );
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
          const previous = currentTarget();
          bindFramebuffers(framebuffer, framebuffer);
          gl.framebufferTexture2D(
            gl.FRAMEBUFFER,
            gl.COLOR_ATTACHMENT0,
            gl.TEXTURE_2D,
            texture,
            0,
          );
          const complete =
            gl.checkFramebufferStatus(gl.FRAMEBUFFER) ===
            gl.FRAMEBUFFER_COMPLETE;
          setViewport([0, 0, width, height]);
          gl.clearColor(0, 0, 0, 0);
          gl.clear(gl.COLOR_BUFFER_BIT);
          bindFramebuffers(previous.framebuffer, previous.readFramebuffer);
          setViewport(previous.viewport);
          try {
            if (!complete)
              throw new Error("Glyph atlas framebuffer incomplete");
            check();
          } catch (error) {
            gl.deleteTexture(texture);
            gl.deleteFramebuffer(framebuffer);
            throw error;
          }
          const textureHandle = id();
          textures.set(textureHandle, texture);
          const pageHandle = id();
          glyphAtlasPages.set(pageHandle, {
            texture: textureHandle,
            framebuffer,
            width,
            height,
          });
          return pageHandle;
        });
      },
      delete_glyph_atlas_page(pageHandle: number): void {
        const page = glyphAtlasPages.get(pageHandle >>> 0);
        if (page) {
          glyphAtlasPages.delete(pageHandle >>> 0);
          forgetFramebuffer(page.framebuffer);
          gl.deleteFramebuffer(page.framebuffer);
          const tex = textures.get(page.texture);
          if (tex) {
            textures.delete(page.texture);
            gl.deleteTexture(tex);
          }
        }
      },
      begin_glyph_atlas_page(pageHandle: number): number {
        return status(() => {
          const page = glyphAtlasPages.get(pageHandle >>> 0);
          if (!page) throw new Error("Stale glyph atlas page handle");
          // Switching between pages keeps the target saved by the first
          // begin: the host target, since population runs before any cache
          // repaint and never inside one.
          glyphAtlasTarget = {
            width: page.width,
            height: page.height,
            saved: glyphAtlasTarget?.saved ?? currentTarget(),
          };
          gl.disable(gl.SCISSOR_TEST);
          bindFramebuffers(page.framebuffer, page.framebuffer);
          setViewport([0, 0, page.width, page.height]);
          return 1;
        });
      },
      end_glyph_atlas_page(): number {
        return status(() => {
          if (glyphAtlasTarget) {
            const { saved } = glyphAtlasTarget;
            bindFramebuffers(saved.framebuffer, saved.readFramebuffer);
            setViewport(saved.viewport);
            glyphAtlasTarget = undefined;
          }
          // Atlas draws skip per-draw checks; a failed population must not be
          // kept as populated coverage.
          restoreSurfaceScissor();
          check();
          return 1;
        });
      },
      glyph_atlas_texture(pageHandle: number): number {
        const page = glyphAtlasPages.get(pageHandle >>> 0);
        return page ? page.texture : 0;
      },
    },
    clear_depth(): number {
      return status(() => {
        const previous = framebuffers.depthWrite;
        setDepthMask(true);
        gl.disable(gl.SCISSOR_TEST);
        gl.clearDepth(1);
        gl.clear(gl.DEPTH_BUFFER_BIT);
        setDepthMask(previous);
        checkDraw();
        return 1;
      });
    },
    begin_camera_effects(
      bloom: number,
      reflections: number,
      projection: number,
      inverse: number,
      clear: number,
    ) {
      return status(() =>
        cameraEffects.begin(
          bloom,
          reflections,
          floats(projection >>> 0, 16),
          floats(inverse >>> 0, 16),
          floats(clear >>> 0, 4),
        ),
      );
    },
    begin_planar_reflections() {
      return status(() => {
        cameraEffects.beginMirror();
        return 1;
      });
    },
    set_reflection_plane(handle: number, height: number) {
      return status(() => {
        const program = programs.get(handle >>> 0);
        if (!program) throw Error("Unknown planar material");
        useProgram(program.object);
        cameraEffects.plane(
          parameterLocation(program, "u_ipp_inverse"),
          parameterLocation(program, "u_ipp_plane"),
          height,
        );
        return 1;
      });
    },
    resolve_reflections() {
      return status(() => {
        cameraEffects.resolve();
        return 1;
      });
    },
    end_camera_effects(present: number) {
      return status(() => {
        cameraEffects.end(!!present);
        checkDraw();
        return 1;
      });
    },
    begin_frame(
      width: number,
      height: number,
      clearPointer: number,
      vptr: number,
      vlen: number,
      fptr: number,
      flen: number,
    ): number {
      return status(() => {
        resize(width >>> 0, height >>> 0);
        invalidateSubmission();
        const clear = floats(clearPointer >>> 0, 4);
        beginLinearTarget(
          width,
          height,
          source(vptr >>> 0, vlen >>> 0),
          source(fptr >>> 0, flen >>> 0),
        );
        setViewport([0, 0, width, height]);
        gl.enable(gl.DEPTH_TEST);
        gl.enable(gl.CULL_FACE);
        gl.disable(gl.BLEND);
        gl.disable(gl.SCISSOR_TEST);
        gl.disable(gl.DITHER);
        gl.disable(gl.POLYGON_OFFSET_FILL);
        gl.disable(gl.SAMPLE_ALPHA_TO_COVERAGE);
        gl.disable(gl.SAMPLE_COVERAGE);
        gl.disable(gl.RASTERIZER_DISCARD);
        gl.disable(gl.STENCIL_TEST);
        gl.depthFunc(gl.LESS);
        setDepthMask(true);
        gl.colorMask(true, true, true, true);
        gl.frontFace(gl.CCW);
        gl.cullFace(gl.BACK);
        gl.clearColor(clear[0]!, clear[1]!, clear[2]!, clear[3]!);
        gl.clearDepth(1);
        gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
        checkDraw();
        return 1;
      });
    },
    ...{
      set_additive: (enabled: number) =>
        status(() => {
          if (enabled && blendMode !== 3) {
            gl.blendFuncSeparate(gl.SRC_ALPHA, gl.ONE, gl.ONE, gl.ONE);
            blendMode = 3;
          }
          checkDraw();
          return 1;
        }),
    },
    /**
     * Present, then check requested frames and frames containing kept passes.
     * Coalescing pass checks avoids a GPU round trip after every pane. Loss during
     * the frame always fails, so recovery never waits for a sampled check.
     */
    end_frame(poll: number): number {
      return status(() => {
        presentLinearTarget();
        bindVertexArray(null);
        useProgram(null);
        framebuffers.invalidateShadow();
        gl.activeTexture(gl.TEXTURE1);
        gl.bindTexture(gl.TEXTURE_2D, null);
        gl.bindSampler(1, null);
        {
          gl.activeTexture(gl.TEXTURE0);
          gl.bindTexture(gl.TEXTURE_2D, null);
          gl.bindSampler(0, null);
        }
        const checkSurfacePasses = surfacePassPending;
        const passError = surfacePassError;
        surfacePassPending = false;
        surfacePassError = undefined;
        if (poll || checkSurfacePasses) check();
        else live();
        if (passError) throw passError;
        return 1;
      });
    },
    is_context_lost(): number {
      return disposed || gl.isContextLost() ? 1 : 0;
    },
    error_message(pointer: number, capacity: number): number {
      const bytes = encoder.encode(lastError);
      const length = Math.min(bytes.length, capacity >>> 0);
      new Uint8Array(buffer(pointer >>> 0, length), pointer >>> 0, length).set(
        bytes.subarray(0, length),
      );
      return length;
    },
  };

  if (IPP_INSTRUMENTATION) Object.assign(imports, gpuQueries!.imports);
  if (IPP_INSTRUMENTATION) Object.assign(imports, glCalls!.imports);

  {
    imports.set_lighting = (
      handle: number,
      model: number,
      normal: number,
      surface: number,
      camera: number,
      ambient: number,
      lights: number,
      count: number,
      changed: number,
    ): number =>
      status(() => {
        const program = programs.get(handle >>> 0);
        if (!program?.lighting) throw new Error("Stale lighting program");
        const u = program.lighting;
        useProgram(program.object);
        matrixUniform(u.u_model!, model >>> 0, 16);
        matrixUniform(u.u_normal!, normal >>> 0, 16);
        if (changed & 4) vector3Uniform(u.u_surface!, surface >>> 0, 3);
        if (changed & 1) vector4Uniform(u.u_camera!, camera >>> 0, 4);
        if (changed & 2) vector3Uniform(u.u_ambient!, ambient >>> 0, 3);
        if (changed & 8 && count > 0)
          vector4Uniform(u["u_lights[0]"]!, lights >>> 0, count * 16);
        if (changed & 16) gl.uniform1i(u.u_light_count!, count);
        checkDraw();
        return 1;
      });
  }

  imports.set_surface_intersection = (
    handle: number,
    projection: number,
    inverse: number,
    parameters: number,
  ): number =>
    status(() => {
      const program = programs.get(handle >>> 0);
      if (!program) throw new Error("Stale Surface intersection program");
      useProgram(program.object);
      programVec4At(
        program,
        parameterLocation(program, "u_intersection"),
        parameters >>> 0,
      );
      const [width, height] = activeSurfaceViewport();
      programVec4(
        program,
        parameterLocation(program, "u_viewport"),
        width,
        height,
        0,
        0,
      );
      programMatrixAt(
        program,
        parameterLocation(program, "u_intersection_projection"),
        projection >>> 0,
      );
      programMatrixAt(
        program,
        parameterLocation(program, "u_intersection_inverse"),
        inverse >>> 0,
      );
      checkDraw();
      return 1;
    });

  {
    imports.texture_readback_begin = (
      texture: number,
      width: number,
      height: number,
    ): number => status(() => textureReadback.begin(texture, width, height));
    imports.texture_readback_poll = (id: number): number =>
      status(() => textureReadback.poll(id));
    imports.texture_readback_copy = (
      id: number,
      offset: number,
      pointer: number,
      length: number,
    ): number =>
      status(() => textureReadback.copy(id, offset, pointer, length));
    imports.texture_readback_delete = (id: number): void =>
      textureReadback.remove(id >>> 0, disposed || gl.isContextLost());
    imports.completion_fence_create = (): number =>
      status(() => completionFences.create());
    imports.completion_fence_poll = (id: number): number =>
      status(() => completionFences.poll(id >>> 0));
    imports.completion_fence_delete = (id: number): void =>
      completionFences.remove(id >>> 0, disposed || gl.isContextLost());
    imports.finish_submitted_work = (): number =>
      status(() => {
        live();
        gl.finish();
        check();
        return 1;
      });
    imports.web_image_copy = (
      image: number,
      destination: number,
      width: number,
      height: number,
    ): number => {
      image >>>= 0;
      destination >>>= 0;
      width >>>= 0;
      height >>>= 0;
      try {
        return status(() => webImages.copy(image, destination, width, height));
      } finally {
        // status() may reject loss/disposal before entering the copy operation.
        webImages.release(image);
      }
    };
  }

  check();
  return {
    imports,
    stageWebImage: (image) => webImages.stage(image),
    stageHtmlImage: (image) => webImages.stage(image, true),
    releaseWebImage: (id) => webImages.release(id),
    setMemory(value) {
      if (disposed) throw new Error("WebGL device disposed");
      memory = value;
    },
    resize,
    capture() {
      live();
      const width = gl.drawingBufferWidth;
      const height = gl.drawingBufferHeight;
      const pixels = new Uint8Array(width * height * 4);
      bindFramebuffers(null, null);
      gl.bindBuffer(gl.PIXEL_PACK_BUFFER, null);
      gl.pixelStorei(gl.PACK_ALIGNMENT, 1);
      gl.pixelStorei(gl.PACK_ROW_LENGTH, 0);
      gl.pixelStorei(gl.PACK_SKIP_PIXELS, 0);
      gl.pixelStorei(gl.PACK_SKIP_ROWS, 0);
      gl.finish();
      gl.readPixels(0, 0, width, height, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
      check();
      const stride = width * 4;
      const row = new Uint8Array(stride);
      for (let y = 0; y < Math.floor(height / 2); y++) {
        const top = y * stride;
        const bottom = (height - y - 1) * stride;
        row.set(pixels.subarray(top, top + stride));
        pixels.copyWithin(top, bottom, bottom + stride);
        pixels.set(row, bottom);
      }
      return pixels;
    },
    isContextLost: () => disposed || gl.isContextLost(),
    dispose() {
      if (IPP_INSTRUMENTATION) gpuQueries!.reset();
      if (disposed) return;
      canvas.removeEventListener("webglcontextlost", lost);
      canvas.removeEventListener("webglcontextrestored", restored);
      resetResources(gl.isContextLost());
      floatMemory = undefined;
      memory = undefined;
      disposed = true;
    },
    loseContext() {
      live();
      const extension = gl.getExtension("WEBGL_lose_context");
      if (!extension) throw new Error("WEBGL_lose_context unavailable");
      extension.loseContext();
    },
    restoreContext() {
      if (disposed) throw new Error("WebGL device disposed");
      // Extension objects remain usable during loss; getExtension may not.
      if (!lossExtension) throw new Error("WEBGL_lose_context unavailable");
      lossExtension.restoreContext();
    },
    info() {
      live();
      return {
        api: "WebGL 2",
        ...capabilities,
        contextAttributes: capabilities.contextAttributes
          ? { ...capabilities.contextAttributes }
          : null,
        ...shaderPrograms.statistics(),
        maxViewport: Array.from(maxViewport),
        maxTextureSize,
        surfaceCacheTargetsLive: surfaceCacheTargets.size,
        colorSpace: gl.drawingBufferColorSpace,
      };
    },
  };
}
