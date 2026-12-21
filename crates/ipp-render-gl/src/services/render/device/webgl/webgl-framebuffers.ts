import type { WebGlCommands } from "./webgl-types.js";
import type { WebGlPrograms } from "./webgl-programs.js";

export type WebGlTarget = {
  framebuffer: WebGLFramebuffer | null;
  readFramebuffer: WebGLFramebuffer | null;
  viewport: readonly number[];
  depthMask: boolean;
};

/** The linear presentation and shadow passes share framebuffer bindings with
 * Surface caches and the glyph atlas. A nested pass restores the previous target. */
export function createWebGlFramebuffers(
  gl: WebGL2RenderingContext,
  device: WebGlCommands,
  shaders: WebGlPrograms,
  state: {
    readonly maxViewport: Int32Array;
    invalidateBlend(): void;
    disableCulling(): void;
  },
) {
  const { id, status, check, checkDraw, useProgram, bindVertexArray } = device;
  const { programs, compile, matrixUniform, vector4Uniform } = shaders;
  let boundShadowMap: number | undefined;
  /*
   * Framebuffer bindings, viewport and depth writes as this bridge last set
   * them. Passes that interrupt a target (Surface cache repaints, glyph atlas
   * population, shadow maps and the linear frame target) save and restore it
   * without synchronous getParameter queries. Only this bridge changes the
   * worker-owned context; creation and restoration read the defaults.
   */
  let drawFramebuffer: WebGLFramebuffer | null = null;
  let readFramebuffer: WebGLFramebuffer | null = null;
  let viewportState: readonly number[] = Array.from(
    gl.getParameter(gl.VIEWPORT) as Int32Array,
  );
  let depthWrite = gl.getParameter(gl.DEPTH_WRITEMASK) as boolean;

  function bindFramebuffers(
    draw: WebGLFramebuffer | null,
    read: WebGLFramebuffer | null,
  ): void {
    const drawChanged = draw !== drawFramebuffer;
    const readChanged = read !== readFramebuffer;
    if (drawChanged && readChanged && draw === read)
      gl.bindFramebuffer(gl.FRAMEBUFFER, draw);
    else {
      if (drawChanged) gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, draw);
      if (readChanged) gl.bindFramebuffer(gl.READ_FRAMEBUFFER, read);
    }
    drawFramebuffer = draw;
    readFramebuffer = read;
  }

  function setViewport(viewport: readonly number[]): void {
    const [x, y, width, height] = viewport as [number, number, number, number];
    const known = viewportState;
    if (
      known[0] === x &&
      known[1] === y &&
      known[2] === width &&
      known[3] === height
    )
      return;
    gl.viewport(x, y, width, height);
    viewportState = [x, y, width, height];
  }

  function setDepthMask(enabled: boolean): void {
    if (depthWrite === enabled) return;
    gl.depthMask(enabled);
    depthWrite = enabled;
  }

  /** The bound target; the viewport array is replaced, never mutated. */
  function currentTarget(): WebGlTarget {
    return {
      framebuffer: drawFramebuffer,
      readFramebuffer,
      viewport: viewportState,
      depthMask: depthWrite,
    };
  }

  /** Deleting a bound framebuffer binds the default framebuffer. */
  function forgetFramebuffer(framebuffer: WebGLFramebuffer): void {
    if (drawFramebuffer === framebuffer) drawFramebuffer = null;
    if (readFramebuffer === framebuffer) readFramebuffer = null;
  }

  const shadows = new Map<
    number,
    { texture: WebGLTexture; framebuffer: WebGLFramebuffer; size: number }
  >();
  let shadowTarget: WebGlTarget | undefined;
  let linearTarget:
    | {
        framebuffer: WebGLFramebuffer;
        color: WebGLTexture;
        depth: WebGLRenderbuffer;
        vao: WebGLVertexArrayObject;
        program: WebGLProgram;
        /** Whether the program's sampler selects unit 0; set on first use. */
        samplerSet: boolean;
        width: number;
        height: number;
      }
    | undefined;
  let presentationTarget: WebGlTarget | undefined;

  function releaseLinearTarget() {
    if (!linearTarget) return;
    forgetFramebuffer(linearTarget.framebuffer);
    gl.deleteFramebuffer(linearTarget.framebuffer);
    gl.deleteTexture(linearTarget.color);
    gl.deleteRenderbuffer(linearTarget.depth);
    gl.deleteVertexArray(linearTarget.vao);
    gl.deleteProgram(linearTarget.program);
    linearTarget = undefined;
  }

  function beginLinearTarget(
    width: number,
    height: number,
    vertex: string,
    fragment: string,
  ) {
    if (width > device.maxTextureSize || height > device.maxTextureSize)
      throw new Error("Linear target exceeds texture limits");
    const previous = currentTarget();
    if (
      linearTarget &&
      (linearTarget.width !== width || linearTarget.height !== height)
    )
      releaseLinearTarget();
    if (!linearTarget) {
      const framebuffer = gl.createFramebuffer(),
        color = gl.createTexture(),
        depth = gl.createRenderbuffer(),
        vao = gl.createVertexArray(),
        program = gl.createProgram();
      let vs: WebGLShader | undefined, fs: WebGLShader | undefined;
      try {
        if (!framebuffer || !color || !depth || !vao || !program)
          throw new Error("Linear target allocation failed");
        vs = compile(gl.VERTEX_SHADER, vertex);
        fs = compile(gl.FRAGMENT_SHADER, fragment);
        gl.attachShader(program, vs);
        gl.attachShader(program, fs);
        gl.linkProgram(program);
        if (!gl.getProgramParameter(program, gl.LINK_STATUS))
          throw new Error(
            gl.getProgramInfoLog(program) || "Presentation shader link failed",
          );
        gl.bindTexture(gl.TEXTURE_2D, color);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
        gl.texImage2D(
          gl.TEXTURE_2D,
          0,
          // sRGB storage preserves dark gradients at 8 bits. The framebuffer
          // blends in linear space, and sampling decodes before presentation.
          gl.SRGB8_ALPHA8,
          width,
          height,
          0,
          gl.RGBA,
          gl.UNSIGNED_BYTE,
          null,
        );
        gl.bindRenderbuffer(gl.RENDERBUFFER, depth);
        gl.renderbufferStorage(
          gl.RENDERBUFFER,
          gl.DEPTH_COMPONENT24,
          width,
          height,
        );
        bindFramebuffers(framebuffer, framebuffer);
        gl.framebufferTexture2D(
          gl.FRAMEBUFFER,
          gl.COLOR_ATTACHMENT0,
          gl.TEXTURE_2D,
          color,
          0,
        );
        gl.framebufferRenderbuffer(
          gl.FRAMEBUFFER,
          gl.DEPTH_ATTACHMENT,
          gl.RENDERBUFFER,
          depth,
        );
        if (
          gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE
        )
          throw new Error("Incomplete linear target");
        check();
        linearTarget = {
          framebuffer,
          color,
          depth,
          vao,
          program,
          samplerSet: false,
          width,
          height,
        };
      } catch (error) {
        if (framebuffer) forgetFramebuffer(framebuffer);
        gl.deleteFramebuffer(framebuffer);
        gl.deleteTexture(color);
        gl.deleteRenderbuffer(depth);
        gl.deleteVertexArray(vao);
        gl.deleteProgram(program);
        bindFramebuffers(previous.framebuffer, previous.readFramebuffer);
        throw error;
      } finally {
        if (vs) gl.deleteShader(vs);
        if (fs) gl.deleteShader(fs);
      }
    }
    presentationTarget = previous;
    bindFramebuffers(linearTarget.framebuffer, linearTarget.framebuffer);
  }

  function presentLinearTarget() {
    const previous = presentationTarget,
      target = linearTarget;
    if (!previous || !target) return;
    presentationTarget = undefined;
    bindFramebuffers(previous.framebuffer, previous.readFramebuffer);
    setViewport([0, 0, target.width, target.height]);
    gl.disable(gl.DEPTH_TEST);
    state.disableCulling();
    gl.disable(gl.BLEND);
    setDepthMask(false);
    // Draws before the next begin_frame, such as Surface cache repaints,
    // must reapply their blending.
    state.invalidateBlend();
    useProgram(target.program);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindSampler(0, null);
    gl.bindTexture(gl.TEXTURE_2D, target.color);
    if (!target.samplerSet) {
      gl.uniform1i(gl.getUniformLocation(target.program, "u_texture"), 0);
      target.samplerSet = true;
    }
    bindVertexArray(target.vao);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    setViewport(previous.viewport);
    setDepthMask(true);
  }

  const imports: WebAssembly.Imports[string] = {};
  imports.shadow_map_limit = (): number =>
    Math.min(
      device.maxTextureSize,
      state.maxViewport[0]!,
      state.maxViewport[1]!,
    );
  imports.create_shadow_map = (size: number): number =>
    status(() => {
      size >>>= 0;
      if (
        !size ||
        size > gl.getParameter(gl.MAX_TEXTURE_SIZE) ||
        size > state.maxViewport[0]! ||
        size > state.maxViewport[1]!
      )
        throw new Error("Shadow map exceeds WebGL limits");
      const texture = gl.createTexture();
      const framebuffer = gl.createFramebuffer();
      const previous = currentTarget();
      let retained = false;
      try {
        if (!texture || !framebuffer)
          throw new Error("Shadow map allocation failed");
        boundShadowMap = undefined;
        gl.activeTexture(gl.TEXTURE1);
        gl.bindTexture(gl.TEXTURE_2D, texture);
        gl.bindBuffer(gl.PIXEL_UNPACK_BUFFER, null);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAX_LEVEL, 0);
        gl.texImage2D(
          gl.TEXTURE_2D,
          0,
          gl.DEPTH_COMPONENT24,
          size,
          size,
          0,
          gl.DEPTH_COMPONENT,
          gl.UNSIGNED_INT,
          null,
        );
        bindFramebuffers(framebuffer, framebuffer);
        gl.framebufferTexture2D(
          gl.FRAMEBUFFER,
          gl.DEPTH_ATTACHMENT,
          gl.TEXTURE_2D,
          texture,
          0,
        );
        gl.drawBuffers([gl.NONE]);
        gl.readBuffer(gl.NONE);
        if (
          gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE
        )
          throw new Error("WebGL depth framebuffer unavailable");
        check();
        const handle = id();
        shadows.set(handle, { texture, framebuffer, size });
        retained = true;
        return handle;
      } finally {
        bindFramebuffers(previous.framebuffer, previous.readFramebuffer);
        gl.bindTexture(gl.TEXTURE_2D, null);
        if (!retained) {
          gl.deleteTexture(texture);
          gl.deleteFramebuffer(framebuffer);
        }
      }
    });
  imports.begin_shadow = (handle: number, slot: number, grid: number): number =>
    status(() => {
      const map = shadows.get(handle >>> 0);
      if (!map) throw new Error("Stale shadow map");
      shadowTarget = currentTarget();
      boundShadowMap = undefined;
      gl.activeTexture(gl.TEXTURE1);
      gl.bindTexture(gl.TEXTURE_2D, null);
      bindFramebuffers(map.framebuffer, readFramebuffer);
      const tile = map.size / grid;
      setViewport([
        (slot % grid) * tile,
        Math.floor(slot / grid) * tile,
        tile,
        tile,
      ]);
      gl.colorMask(false, false, false, false);
      if (slot === 0) {
        state.invalidateBlend();
        setDepthMask(true);
        gl.clearDepth(1);
        gl.clear(gl.DEPTH_BUFFER_BIT);
      }
      check();
      return 1;
    });
  imports.end_shadow = (): number =>
    status(() => {
      if (shadowTarget) {
        const saved = shadowTarget;
        shadowTarget = undefined;
        bindFramebuffers(saved.framebuffer, saved.readFramebuffer);
        setViewport(saved.viewport);
        gl.colorMask(true, true, true, true);
      }
      check();
      return 1;
    });
  imports.bind_shadow = (
    handle: number,
    mapId: number,
    matrix: number,
    settings: number,
    count: number,
    changed: number,
  ): number =>
    status(() => {
      const program = programs.get(handle >>> 0);
      const map = shadows.get(mapId >>> 0);
      if (!program?.lighting || !map) throw new Error("Stale shadow binding");
      if (
        !program.lighting.u_shadow_map &&
        !program.lighting.u_shadow_matrix &&
        !program.lighting.u_shadow_settings
      ) {
        checkDraw();
        return 1;
      }
      useProgram(program.object);
      if (boundShadowMap !== mapId) {
        gl.activeTexture(gl.TEXTURE1);
        gl.bindSampler(1, null);
        gl.bindTexture(gl.TEXTURE_2D, map.texture);
        boundShadowMap = mapId;
      }
      if (changed & 128) gl.uniform1i(program.lighting.u_shadow_map!, 1);
      if (changed & 32 && count > 0)
        matrixUniform(
          program.lighting.u_shadow_matrix!,
          matrix >>> 0,
          count * 16,
        );
      if (changed & 64 && count > 0)
        vector4Uniform(
          program.lighting.u_shadow_settings!,
          settings >>> 0,
          count * 4,
        );
      checkDraw();
      return 1;
    });
  imports.delete_shadow_map = (handle: number): void => {
    boundShadowMap = undefined;
    const map = shadows.get(handle >>> 0);
    shadows.delete(handle >>> 0);
    if (map) forgetFramebuffer(map.framebuffer);
    if (map && !device.disposed && !gl.isContextLost()) {
      gl.deleteTexture(map.texture);
      gl.deleteFramebuffer(map.framebuffer);
    }
  };

  return {
    imports,
    bindFramebuffers,
    setViewport,
    setDepthMask,
    currentTarget,
    forgetFramebuffer,
    beginLinearTarget,
    presentLinearTarget,
    get depthWrite() {
      return depthWrite;
    },
    readbackTarget: () => ({ draw: drawFramebuffer, read: readFramebuffer }),
    invalidateShadow() {
      boundShadowMap = undefined;
    },
    restore() {
      // A restored context starts from default bindings and state.
      drawFramebuffer = null;
      readFramebuffer = null;
      viewportState = Array.from(gl.getParameter(gl.VIEWPORT) as Int32Array);
      depthWrite = gl.getParameter(gl.DEPTH_WRITEMASK) as boolean;
    },
    reset(lost: boolean) {
      if (!lost) {
        releaseLinearTarget();
        for (const map of shadows.values()) {
          gl.deleteTexture(map.texture);
          gl.deleteFramebuffer(map.framebuffer);
        }
      }
      linearTarget = undefined;
      presentationTarget = undefined;
      shadows.clear();
      shadowTarget = undefined;
      boundShadowMap = undefined;
    },
  };
}
