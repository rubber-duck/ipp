import type { WebGlCommands } from "./webgl-types.js";

/**
 * Vertex attribute locations used by the widest built-in layout: instanced
 * particles beside the position, normal, texture, weight, pose and skin streams.
 */
export const REQUIRED_VERTEX_ATTRIBUTES = 14;

export type WebGlRenderProgram = {
  object: WebGLProgram;
  mvp: WebGLUniformLocation | null;
  parameters: number;
  /** Whether the parameter block is bound to uniform buffer binding zero. */
  parametersBound: boolean;
  parameterLocations: Map<string, WebGLUniformLocation | null>;
  /** Per-draw uniform values last uploaded to this program, by location. */
  values: Map<WebGLUniformLocation, number | Float32Array>;
  material: WebGLUniformLocation | null;
  lighting?: Record<string, WebGLUniformLocation | null>;
  texture?: WebGLUniformLocation | null;
  joints?: WebGLUniformLocation | null;
  poseWeight?: WebGLUniformLocation | null;
};

export type WebGlPrograms = ReturnType<typeof createWebGlPrograms>;

/** Program bindings, uniforms and custom material parameter storage. */
export function createWebGlPrograms(
  gl: WebGL2RenderingContext,
  device: WebGlCommands,
  textures: ReadonlyMap<number, WebGLTexture>,
  offscreenTarget: () => boolean,
) {
  const {
    id,
    status,
    check,
    checkDraw,
    buffer,
    wholeFloats,
    useProgram,
    invalidateSubmission,
  } = device;
  const programs = new Map<number, WebGlRenderProgram>();
  let maxParameterBytes = gl.getParameter(gl.MAX_UNIFORM_BLOCK_SIZE) as number;
  let maxParameterTextures = Math.min(
    gl.getParameter(gl.MAX_VERTEX_TEXTURE_IMAGE_UNITS) as number,
    gl.getParameter(gl.MAX_TEXTURE_IMAGE_UNITS) as number,
  );
  let ippSampler: WebGLSampler | null | undefined;

  /** The shared IPP sampler (linear, clamp-to-edge) for portable programs. */
  function portableSampler(): WebGLSampler {
    if (!ippSampler) {
      ippSampler = gl.createSampler();
      if (!ippSampler) throw new Error("IPP sampler allocation failed");
      gl.samplerParameteri(ippSampler, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
      gl.samplerParameteri(ippSampler, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
      gl.samplerParameteri(ippSampler, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      gl.samplerParameteri(ippSampler, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    }
    return ippSampler;
  }

  const decoder = new TextDecoder("utf-8", { fatal: true });
  let wordMemory: Uint32Array<ArrayBuffer> | undefined;
  let parameterCapacity = 0;
  let parameterBuffer: WebGLBuffer | null = null;
  /** Whether `parameterBuffer` is bound to uniform buffer binding zero. */
  let parameterBufferBound = false;
  function parameterLocation(program: WebGlRenderProgram, name: string) {
    if (!program.parameterLocations.has(name))
      program.parameterLocations.set(
        name,
        gl.getUniformLocation(program.object, name),
      );
    return program.parameterLocations.get(name)!;
  }

  /*
   * Uniform values belong to their program and persist across draws, frames
   * and targets. Only this bridge sets them and programs are never relinked,
   * so these helpers skip values the current program already holds. Values
   * compare with Object.is, so a signed zero still uploads.
   */
  function programInt(
    program: WebGlRenderProgram,
    location: WebGLUniformLocation | null | undefined,
    value: number,
  ): void {
    if (!location || Object.is(program.values.get(location), value)) return;
    program.values.set(location, value);
    gl.uniform1i(location, value);
  }

  function programFloat(
    program: WebGlRenderProgram,
    location: WebGLUniformLocation | null | undefined,
    value: number,
  ): void {
    if (!location || Object.is(program.values.get(location), value)) return;
    program.values.set(location, value);
    gl.uniform1f(location, value);
  }

  /** Record `count` floats for `location`; true when they must be uploaded. */
  function changedFloats(
    program: WebGlRenderProgram,
    location: WebGLUniformLocation,
    values: ArrayLike<number>,
    offset: number,
    count: number,
  ): boolean {
    let known = program.values.get(location);
    if (!(known instanceof Float32Array) || known.length !== count) {
      known = new Float32Array(count);
      program.values.set(location, known);
      for (let index = 0; index < count; index++)
        known[index] = values[offset + index]!;
      return true;
    }
    let changed = false;
    for (let index = 0; index < count; index++) {
      const value = values[offset + index]!;
      if (!Object.is(known[index], value)) {
        known[index] = value;
        changed = true;
      }
    }
    return changed;
  }

  function programVec4(
    program: WebGlRenderProgram,
    location: WebGLUniformLocation | null | undefined,
    x: number,
    y: number,
    z: number,
    w: number,
  ): void {
    if (!location || !changedFloats(program, location, [x, y, z, w], 0, 4))
      return;
    gl.uniform4f(location, x, y, z, w);
  }

  /** Set a vec4 uniform from WASM memory if it changed. */
  function programVec4At(
    program: WebGlRenderProgram,
    location: WebGLUniformLocation | null | undefined,
    pointer: number,
  ): void {
    if (!location) return;
    const memory = wholeFloats(pointer, 4);
    if (changedFloats(program, location, memory, pointer / 4, 4))
      gl.uniform4fv(location, memory, pointer / 4, 4);
  }

  /** Set a mat4 uniform from WASM memory if it changed. */
  function programMatrixAt(
    program: WebGlRenderProgram,
    location: WebGLUniformLocation | null | undefined,
    pointer: number,
  ): void {
    if (!location) return;
    const memory = wholeFloats(pointer, 16);
    if (changedFloats(program, location, memory, pointer / 4, 16))
      gl.uniformMatrix4fv(location, false, memory, pointer / 4, 16);
  }

  let shaderProgramsCreated = 0;
  let shaderProgramAttempts = 0;
  function wholeWords(
    pointer: number,
    count: number,
  ): Uint32Array<ArrayBuffer> {
    const current = buffer(pointer, count * 4, 4);
    if (wordMemory?.buffer !== current) wordMemory = new Uint32Array(current);
    return wordMemory;
  }

  function matrixUniform(
    location: WebGLUniformLocation | null,
    pointer: number,
    count: number,
  ): void {
    gl.uniformMatrix4fv(
      location,
      false,
      wholeFloats(pointer, count),
      pointer / 4,
      count,
    );
  }

  function vector3Uniform(
    location: WebGLUniformLocation | null,
    pointer: number,
    count: number,
  ): void {
    gl.uniform3fv(location, wholeFloats(pointer, count), pointer / 4, count);
  }

  function vector4Uniform(
    location: WebGLUniformLocation | null,
    pointer: number,
    count: number,
  ): void {
    gl.uniform4fv(location, wholeFloats(pointer, count), pointer / 4, count);
  }

  function source(pointer: number, length: number): string {
    return decoder.decode(
      new Uint8Array(buffer(pointer, length), pointer, length),
    );
  }

  function compile(kind: number, text: string): WebGLShader {
    const shader = gl.createShader(kind);
    if (!shader) throw new Error("WebGL shader allocation failed");
    gl.shaderSource(shader, text);
    gl.compileShader(shader);
    if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
      const message =
        gl.getShaderInfoLog(shader) || "WebGL shader compilation failed";
      gl.deleteShader(shader);
      throw new Error(message);
    }
    return shader;
  }

  function prepareParameterStorage(
    program: WebGlRenderProgram,
    count: number,
    textureCount: number,
  ): void {
    if (
      count * 4 > maxParameterBytes ||
      textureCount + 2 > maxParameterTextures
    )
      throw new Error("Custom material exceeds parameter limits");
    if (
      count === 0 ||
      program.parameters === gl.INVALID_INDEX ||
      (parameterBuffer && count * 4 <= parameterCapacity)
    )
      return;
    parameterBuffer ??= gl.createBuffer();
    if (!parameterBuffer) throw new Error("Parameter buffer allocation failed");
    const capacity = Math.max(count * 4, parameterCapacity * 2, 256);
    gl.bindBuffer(gl.UNIFORM_BUFFER, parameterBuffer);
    gl.bufferData(gl.UNIFORM_BUFFER, capacity, gl.STREAM_DRAW);
    check();
    parameterCapacity = capacity;
  }

  const imports = {
    prepare_custom_parameters(
      handle: number,
      count: number,
      textureCount: number,
    ): number {
      return status(() => {
        const program = programs.get(handle >>> 0);
        if (!program) throw new Error("Unknown custom program");
        prepareParameterStorage(program, count >>> 0, textureCount >>> 0);
        checkDraw();
        return 1;
      });
    },
    set_custom_parameters(
      handle: number,
      pointer: number,
      count: number,
      textureCount: number,
      alphaMode: number,
      alphaCutoff: number,
    ): number {
      return status(() => {
        const program = programs.get(handle >>> 0);
        if (!program) throw new Error("Unknown custom program");
        prepareParameterStorage(program, count >>> 0, textureCount >>> 0);
        useProgram(program.object);
        if (count > 0 && program.parameters !== gl.INVALID_INDEX) {
          gl.bindBuffer(gl.UNIFORM_BUFFER, parameterBuffer);
          gl.bufferSubData(
            gl.UNIFORM_BUFFER,
            0,
            wholeWords(pointer >>> 0, count),
            (pointer >>> 0) / 4,
            count,
          );
          if (!parameterBufferBound) {
            gl.bindBufferBase(gl.UNIFORM_BUFFER, 0, parameterBuffer);
            parameterBufferBound = true;
          }
          if (!program.parametersBound) {
            gl.uniformBlockBinding(program.object, program.parameters, 0);
            program.parametersBound = true;
          }
        }
        programInt(
          program,
          parameterLocation(program, "u_alpha_mode"),
          alphaMode,
        );
        programFloat(
          program,
          parameterLocation(program, "u_alpha_cutoff"),
          alphaCutoff,
        );
        checkDraw();
        return 1;
      });
    },
    bind_custom_texture(
      handle: number,
      index: number,
      pointer: number,
      length: number,
      texture: number,
      portableSampling: number,
    ): number {
      return status(() => {
        const program = programs.get(handle >>> 0),
          object = textures.get(texture >>> 0);
        if (!program || !object) throw new Error("Custom texture unavailable");
        const unit = index + 2;
        useProgram(program.object);
        gl.activeTexture(gl.TEXTURE0 + unit);
        gl.bindSampler(unit, portableSampling ? portableSampler() : null);
        gl.bindTexture(gl.TEXTURE_2D, object);
        programInt(
          program,
          parameterLocation(
            program,
            `p_${source(pointer >>> 0, length >>> 0)}`,
          ),
          unit,
        );
        checkDraw();
        return 1;
      });
    },
    set_mesh_opacity(programId: number, opacity: number): number {
      return status(() => {
        const program = programs.get(programId >>> 0);
        if (!program) throw new Error("WebGL program handle is stale");
        useProgram(program.object);
        programFloat(
          program,
          parameterLocation(program, "u_transparency"),
          1 - opacity,
        );
        checkDraw();
        return 1;
      });
    },
    create_program(
      vptr: number,
      vlen: number,
      fptr: number,
      flen: number,
    ): number {
      return status(() => {
        // Depth bits describe the bound framebuffer. Surface cache targets and
        // glyph atlas pages have no depth, and programs may be created lazily
        // while one is bound during a repaint.
        const offscreen = offscreenTarget();
        if (
          (!offscreen && gl.getParameter(gl.DEPTH_BITS) < 16) ||
          gl.getParameter(gl.MAX_VERTEX_ATTRIBS) < REQUIRED_VERTEX_ATTRIBUTES
        ) {
          throw new Error(
            "Restored WebGL depth/attribute baseline unavailable",
          );
        }
        shaderProgramAttempts++;
        let vertex: WebGLShader | undefined;
        let fragment: WebGLShader | undefined;
        let object: WebGLProgram | null = null;
        try {
          vertex = compile(gl.VERTEX_SHADER, source(vptr >>> 0, vlen >>> 0));
          fragment = compile(
            gl.FRAGMENT_SHADER,
            source(fptr >>> 0, flen >>> 0),
          );
          object = gl.createProgram();
          if (!object) throw new Error("WebGL program allocation failed");
          gl.attachShader(object, vertex);
          gl.attachShader(object, fragment);
          gl.linkProgram(object);
          if (!gl.getProgramParameter(object, gl.LINK_STATUS)) {
            throw new Error(
              gl.getProgramInfoLog(object) || "WebGL program link failed",
            );
          }
          const mvp = gl.getUniformLocation(object, "u_mvp");
          const material = gl.getUniformLocation(object, "u_material");
          check();
          const handle = id();
          programs.set(handle, {
            object,
            parameters: gl.getUniformBlockIndex(object, "IppParameters"),
            parametersBound: false,
            parameterLocations: new Map(),
            values: new Map(),
            mvp,
            material,
            lighting: Object.fromEntries(
              [
                "u_model",
                "u_normal",
                "u_camera",
                "u_ambient",
                "u_surface",
                "u_lights[0]",
                "u_light_count",
                "u_shadow_map",
                "u_shadow_matrix",
                "u_shadow_settings",
              ].map((name) => [name, gl.getUniformLocation(object!, name)]),
            ),
            poseWeight: gl.getUniformLocation(object, "u_pose_weight"),
            joints: gl.getUniformLocation(object, "u_joints[0]"),
            texture: gl.getUniformLocation(object, "u_texture"),
          });
          shaderProgramsCreated++;
          object = null;
          return handle;
        } finally {
          if (vertex) gl.deleteShader(vertex);
          if (fragment) gl.deleteShader(fragment);
          if (object) gl.deleteProgram(object);
        }
      });
    },
    delete_program(handle: number): void {
      invalidateSubmission();
      const program = programs.get(handle >>> 0);
      programs.delete(handle >>> 0);
      if (program && !device.disposed && !gl.isContextLost())
        gl.deleteProgram(program.object);
    },
  };
  return {
    imports,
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
    compile,
    source,
    statistics() {
      return {
        shaderProgramsCreated,
        shaderProgramAttempts,
        shaderProgramsLive: programs.size,
      };
    },
    restore() {
      maxParameterBytes = gl.getParameter(gl.MAX_UNIFORM_BLOCK_SIZE) as number;
      maxParameterTextures = Math.min(
        gl.getParameter(gl.MAX_VERTEX_TEXTURE_IMAGE_UNITS) as number,
        gl.getParameter(gl.MAX_TEXTURE_IMAGE_UNITS) as number,
      );
    },
    reset(lost: boolean) {
      if (!lost) {
        gl.deleteBuffer(parameterBuffer);
        if (ippSampler) gl.deleteSampler(ippSampler);
        for (const program of programs.values())
          gl.deleteProgram(program.object);
      }
      ippSampler = undefined;
      parameterBuffer = null;
      parameterBufferBound = false;
      parameterCapacity = 0;
      wordMemory = undefined;
      programs.clear();
    },
  };
}
