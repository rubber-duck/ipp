import type { WebGlCommands } from "./webgl-types.js";
import type { WebGlPrograms } from "./webgl-programs.js";

/** Analytic path texture and instance stream storage, submission and release. */
export function createWebGlPaths(
  gl: WebGL2RenderingContext,
  device: WebGlCommands,
  shaders: WebGlPrograms,
  surface: {
    beginSurfaceBlend(): void;
    activeSurfaceViewport(): [number, number];
    releaseBandTexture(): void;
  },
) {
  const {
    id,
    buffer,
    floats,
    check,
    checkDraw,
    status,
    useProgram,
    bindVertexArray,
  } = device;
  const {
    programs,
    parameterLocation,
    programInt,
    programFloat,
    programVec4,
    programVec4At,
    programMatrixAt,
  } = shaders;
  const { beginSurfaceBlend, activeSurfaceViewport, releaseBandTexture } =
    surface;
  const surfacePaths = new Map<
    number,
    {
      texture: WebGLTexture;
      bandTexture: WebGLTexture;
      vao: WebGLVertexArrayObject;
      /** Curve texels, including contour terminators. */
      count: number;
      width: number;
      height: number;
      curveBits: number;
      bandBits: number;
      bandHeight: number;
      /** Power of two converting fixed-point curve texels to path units. */
      scale: number;
      bandCount: number;
      bandWidth: number;
    }
  >();
  /** Retained analytic instance streams, each with its own instanced vertex array. */
  const surfaceInstanceStreams = new Map<
    number,
    { vao: WebGLVertexArrayObject; vbo: WebGLBuffer; count: number }
  >();
  /** Bind a path's curve texture to unit 0 and its band texture to unit 1. */
  function bindPathTextures(path: {
    texture: WebGLTexture;
    bandTexture: WebGLTexture;
  }): void {
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, path.texture);
    gl.activeTexture(gl.TEXTURE1);
    gl.bindTexture(gl.TEXTURE_2D, path.bandTexture);
  }

  /** Header texels per packed path: an offset and count for 16 + 16 bands. */
  const SURFACE_BAND_HEADER_TEXELS = 64;

  /**
   * Width and rows for `count` packed path texels within the texture size
   * limit, balancing rows so padding stays below one texel per row.
   */
  const surfaceTexelLayout = (
    count: number,
  ): { width: number; rows: number } | undefined => {
    if (count === 0) return undefined;
    const rows = Math.ceil(count / device.maxTextureSize);
    if (rows > device.maxTextureSize) return undefined;
    return { width: Math.ceil(count / rows), rows };
  };

  /**
   * Allocate the bound texture and copy `values` into it in row order, leaving
   * the unused end of the last row undefined, without a padded staging copy.
   */
  const uploadSurfaceTexels = (
    layout: { width: number; rows: number },
    lanes: number,
    internalFormat: number,
    format: number,
    type: number,
    values: Int16Array | Int32Array | Uint16Array | Uint32Array,
    allocate = true,
  ): void => {
    const { width, rows } = layout;
    const count = values.length / lanes;
    const fullRows = Math.floor(count / width);
    const remainder = count - fullRows * width;
    if (allocate) {
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
      gl.texImage2D(
        gl.TEXTURE_2D,
        0,
        internalFormat,
        width,
        rows,
        0,
        format,
        type,
        null,
      );
    }
    if (fullRows > 0)
      gl.texSubImage2D(
        gl.TEXTURE_2D,
        0,
        0,
        0,
        width,
        fullRows,
        format,
        type,
        values.subarray(0, fullRows * width * lanes),
      );
    if (remainder > 0)
      gl.texSubImage2D(
        gl.TEXTURE_2D,
        0,
        0,
        fullRows,
        remainder,
        1,
        format,
        type,
        values.subarray(fullRows * width * lanes),
      );
  };

  /**
   * View a packed analytic instance stream of `count` sixteen-float instances after
   * validating each descriptor against the path's curve and band ranges.
   */
  const surfaceInstanceValues = (
    pathHandle: number,
    instancePointer: number,
    count: number,
  ): Float32Array<ArrayBuffer> => {
    const path = surfacePaths.get(pathHandle >>> 0);
    count >>>= 0;
    if (!path) throw new Error("Stale surface path handle");
    if (count === 0) throw new Error("Empty surface instance stream");
    const values = floats(instancePointer >>> 0, count * 16);
    for (let index = 0; index < count; index += 1) {
      const base = index * 16;
      const curveStart = values[base + 12]!;
      const curveCount = values[base + 13]!;
      const bandOffset = values[base + 14]!;
      if (
        curveCount <= 0 ||
        curveStart + curveCount > path.count ||
        bandOffset < 0 ||
        bandOffset + SURFACE_BAND_HEADER_TEXELS > path.bandCount
      )
        throw new Error("Invalid surface instance range");
    }
    return values;
  };

  const imports = {
    surface_path_texture_limit(): number {
      return device.disposed || gl.isContextLost() ? 0 : device.maxTextureSize;
    },

    create_surface_path(
      curvePointer: number,
      count: number,
      curveBits: number,
      scale: number,
      bandPointer: number,
      bandCount: number,
      bandBits: number,
      reuseHandle: number,
    ): number {
      return status(() => {
        count >>>= 0;
        bandCount >>>= 0;
        curvePointer >>>= 0;
        bandPointer >>>= 0;
        const previous = reuseHandle
          ? surfacePaths.get(reuseHandle >>> 0)
          : undefined;
        if (reuseHandle && !previous)
          throw new Error("Stale derived path handle");
        const keepCurves =
          previous &&
          previous.curveBits === curveBits &&
          count <= previous.width * previous.height;
        const keepBands =
          previous &&
          previous.bandBits === bandBits &&
          bandCount <= previous.bandWidth * previous.bandHeight;
        const reserve = (value: number) =>
          surfaceTexelLayout(
            previous
              ? Math.min(
                  2 ** Math.ceil(Math.log2(value)),
                  device.maxTextureSize ** 2,
                )
              : value,
          );
        const curveLayout = keepCurves
          ? { width: previous.width, rows: previous.height }
          : reserve(count);
        const bandLayout = keepBands
          ? { width: previous.bandWidth, rows: previous.bandHeight }
          : reserve(bandCount);
        if (
          !curveLayout ||
          !bandLayout ||
          count > curveLayout.width * curveLayout.rows ||
          bandCount > bandLayout.width * bandLayout.rows ||
          !(scale > 0)
        )
          throw new Error("Surface path exceeds device limits");
        // Fixed-point curve texels hold four signed lanes; see assets/paths.rs.
        const curves =
          curveBits === 16
            ? new Int16Array(
                buffer(curvePointer, count * 8, 2),
                curvePointer,
                count * 4,
              )
            : new Int32Array(
                buffer(curvePointer, count * 16, 4),
                curvePointer,
                count * 4,
              );
        const bands =
          bandBits === 16
            ? new Uint16Array(
                buffer(bandPointer, bandCount * 2, 2),
                bandPointer,
                bandCount,
              )
            : new Uint32Array(
                buffer(bandPointer, bandCount * 4, 4),
                bandPointer,
                bandCount,
              );
        const texture = previous?.texture ?? gl.createTexture();
        const bandTexture = previous?.bandTexture ?? gl.createTexture();
        const vao = previous?.vao ?? gl.createVertexArray();
        if (!texture || !bandTexture || !vao) {
          if (texture) gl.deleteTexture(texture);
          if (bandTexture) gl.deleteTexture(bandTexture);
          if (vao) gl.deleteVertexArray(vao);
          throw new Error("Surface path allocation failed");
        }
        let retained = false;
        try {
          gl.bindBuffer(gl.PIXEL_UNPACK_BUFFER, null);
          gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
          gl.activeTexture(gl.TEXTURE0);
          gl.bindTexture(gl.TEXTURE_2D, texture);
          uploadSurfaceTexels(
            curveLayout,
            4,
            curveBits === 16 ? gl.RGBA16I : gl.RGBA32I,
            gl.RGBA_INTEGER,
            curveBits === 16 ? gl.SHORT : gl.INT,
            curves,
            !keepCurves,
          );
          gl.bindTexture(gl.TEXTURE_2D, bandTexture);
          uploadSurfaceTexels(
            bandLayout,
            1,
            bandBits === 16 ? gl.R16UI : gl.R32UI,
            gl.RED_INTEGER,
            bandBits === 16 ? gl.UNSIGNED_SHORT : gl.UNSIGNED_INT,
            bands,
            !keepBands,
          );
          gl.bindTexture(gl.TEXTURE_2D, null);
          check();
          const handle = reuseHandle || id();
          surfacePaths.set(handle, {
            texture,
            bandTexture,
            vao,
            count,
            width: curveLayout.width,
            height: curveLayout.rows,
            curveBits,
            bandBits,
            bandHeight: bandLayout.rows,
            scale,
            bandCount,
            bandWidth: bandLayout.width,
          });
          retained = true;
          return handle;
        } finally {
          if (!retained && !previous) {
            gl.deleteTexture(texture);
            gl.deleteTexture(bandTexture);
            gl.deleteVertexArray(vao);
          }
        }
      });
    },
    draw_surface_path(
      programHandle: number,
      pathHandle: number,
      boundsPointer: number,
      curveStart: number,
      curveCount: number,
      bandOffset: number,
      mvpPointer: number,
      placementPointer: number,
      clipPointer: number,
      colorPointer: number,
      fillRule: number,
    ): number {
      return status(() => {
        const program = programs.get(programHandle >>> 0);
        const path = surfacePaths.get(pathHandle >>> 0);
        if (!program || !path)
          throw new Error("Stale surface program or path handle");
        curveStart >>>= 0;
        curveCount >>>= 0;
        bandOffset >>>= 0;
        if (curveCount === 0 || curveStart + curveCount > path.count)
          throw new Error("Invalid surface curve range");
        if (bandOffset + SURFACE_BAND_HEADER_TEXELS > path.bandCount)
          throw new Error("Invalid surface band range");
        beginSurfaceBlend();
        useProgram(program.object);
        const uniform = (name: string) => parameterLocation(program, name);
        programMatrixAt(program, program.mvp, mvpPointer >>> 0);
        programVec4At(program, uniform("u_bounds"), boundsPointer >>> 0);
        programVec4At(program, uniform("u_placement"), placementPointer >>> 0);
        programVec4At(program, uniform("u_clip"), clipPointer >>> 0);
        programVec4At(program, uniform("u_color"), colorPointer >>> 0);
        programInt(program, uniform("u_curves"), 0);
        programFloat(program, uniform("u_curve_scale"), path.scale);
        programInt(program, uniform("u_curve_start"), curveStart);
        programInt(program, uniform("u_curve_width"), path.width);
        programInt(program, uniform("u_fill_rule"), fillRule >>> 0);
        programInt(program, uniform("u_bands"), 1);
        programInt(program, uniform("u_band_offset"), bandOffset);
        programInt(program, uniform("u_band_width"), path.bandWidth);
        const [viewportWidth, viewportHeight] = activeSurfaceViewport();
        programVec4(
          program,
          uniform("u_viewport"),
          viewportWidth,
          viewportHeight,
          0,
          0,
        );
        bindPathTextures(path);
        bindVertexArray(path.vao);
        gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
        releaseBandTexture();
        checkDraw();
        return 1;
      });
    },
    delete_surface_path(handle: number): void {
      const path = surfacePaths.get(handle >>> 0);
      surfacePaths.delete(handle >>> 0);
      if (path && !device.disposed && !gl.isContextLost()) {
        gl.deleteTexture(path.texture);
        gl.deleteTexture(path.bandTexture);
        gl.deleteVertexArray(path.vao);
      }
    },
    create_surface_instances(
      pathHandle: number,
      instancePointer: number,
      count: number,
    ): number {
      return status(() => {
        const values = surfaceInstanceValues(
          pathHandle,
          instancePointer,
          count,
        );
        const vao = gl.createVertexArray();
        const vbo = gl.createBuffer();
        if (!vao || !vbo) {
          if (vao) gl.deleteVertexArray(vao);
          if (vbo) gl.deleteBuffer(vbo);
          throw new Error("Surface instance allocation failed");
        }
        bindVertexArray(vao);
        gl.bindBuffer(gl.ARRAY_BUFFER, vbo);
        gl.bufferData(gl.ARRAY_BUFFER, values, gl.STATIC_DRAW);
        for (let slot = 0; slot < 4; slot += 1) {
          gl.enableVertexAttribArray(slot);
          gl.vertexAttribPointer(slot, 4, gl.FLOAT, false, 64, slot * 16);
          gl.vertexAttribDivisor(slot, 1);
        }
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
        surfaceInstanceStreams.set(handle, {
          vao,
          vbo,
          count: count >>> 0,
        });
        return handle;
      });
    },
    update_surface_instances(
      streamHandle: number,
      pathHandle: number,
      instancePointer: number,
      count: number,
    ): number {
      return status(() => {
        const stream = surfaceInstanceStreams.get(streamHandle >>> 0);
        if (!stream) throw new Error("Stale surface instance handle");
        const values = surfaceInstanceValues(
          pathHandle,
          instancePointer,
          count,
        );
        // Replace the complete store; queued draws keep the previous one.
        gl.bindBuffer(gl.ARRAY_BUFFER, stream.vbo);
        gl.bufferData(gl.ARRAY_BUFFER, values, gl.STATIC_DRAW);
        gl.bindBuffer(gl.ARRAY_BUFFER, null);
        // Outside exhaustive mode the device checks this frame's end instead.
        checkDraw();
        stream.count = count >>> 0;
        return 1;
      });
    },
    delete_surface_instances(streamHandle: number): void {
      const stream = surfaceInstanceStreams.get(streamHandle >>> 0);
      surfaceInstanceStreams.delete(streamHandle >>> 0);
      if (stream && !device.disposed && !gl.isContextLost()) {
        gl.deleteVertexArray(stream.vao);
        gl.deleteBuffer(stream.vbo);
      }
    },
    draw_surface_instances(
      programHandle: number,
      pathHandle: number,
      streamHandle: number,
      mvpPointer: number,
      clipPointer: number,
      fillRule: number,
    ): number {
      return status(() => {
        const program = programs.get(programHandle >>> 0);
        const path = surfacePaths.get(pathHandle >>> 0);
        const stream = surfaceInstanceStreams.get(streamHandle >>> 0);
        if (!program || !path || !stream)
          throw new Error("Stale surface instance handle");
        if (stream.count === 0) return 1;
        beginSurfaceBlend();
        useProgram(program.object);
        const uniform = (name: string) => parameterLocation(program, name);
        programMatrixAt(program, program.mvp, mvpPointer >>> 0);
        programVec4At(program, uniform("u_clip"), clipPointer >>> 0);
        programInt(program, uniform("u_curves"), 0);
        programFloat(program, uniform("u_curve_scale"), path.scale);
        programInt(program, uniform("u_curve_width"), path.width);
        programInt(program, uniform("u_bands"), 1);
        programInt(program, uniform("u_band_width"), path.bandWidth);
        programInt(program, uniform("u_fill_rule"), fillRule >>> 0);
        const [viewportWidth, viewportHeight] = activeSurfaceViewport();
        programVec4(
          program,
          uniform("u_viewport"),
          viewportWidth,
          viewportHeight,
          0,
          0,
        );
        bindVertexArray(stream.vao);
        bindPathTextures(path);
        gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, stream.count);
        releaseBandTexture();
        checkDraw();
        return 1;
      });
    },
  };
  return {
    imports,
    reset(lost: boolean) {
      if (!lost) {
        for (const path of surfacePaths.values()) {
          gl.deleteTexture(path.texture);
          gl.deleteTexture(path.bandTexture);
          gl.deleteVertexArray(path.vao);
        }
        for (const stream of surfaceInstanceStreams.values()) {
          gl.deleteVertexArray(stream.vao);
          gl.deleteBuffer(stream.vbo);
        }
      }
      surfacePaths.clear();
      surfaceInstanceStreams.clear();
    },
  };
}
