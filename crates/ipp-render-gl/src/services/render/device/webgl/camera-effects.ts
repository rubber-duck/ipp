import * as shader from "./camera-shaders.js";

type Target = {
  framebuffer: WebGLFramebuffer | null;
  readFramebuffer: WebGLFramebuffer | null;
  viewport: readonly number[];
  depthMask: boolean;
};

type Pass = {
  program: WebGLProgram;
  location(name: string): WebGLUniformLocation | null;
};

/** Scratch space for a single camera submission. Nested cameras finish before
 * their consumers. No handles or history are keyed by mutable World state. */
export function createCameraEffects(
  gl: WebGL2RenderingContext,
  state: {
    target(): Target;
    bind(draw: WebGLFramebuffer | null, read: WebGLFramebuffer | null): void;
    viewport(value: readonly number[]): void;
    depth(value: boolean): void;
    compile(kind: number, text: string): WebGLShader;
    invalidate(): void;
    check(): void;
  },
) {
  const programs = new Map<string, Pass>();
  const textures: WebGLTexture[] = [];
  const frames: WebGLFramebuffer[] = [];
  const buffers: WebGLRenderbuffer[] = [];
  let samples: number | undefined;
  const clip = new Float32Array(16);
  const inverse = new Float32Array(16);
  let targets: ReturnType<typeof allocate> | undefined;
  let previous: Target | undefined;
  let vao: WebGLVertexArrayObject | null = null;
  let hdr: boolean | undefined;
  let bloom = 0,
    reflections = 0;
  let mirror = false;

  function pass(body: string) {
    const cached = programs.get(body);
    if (cached) return cached;
    const program = gl.createProgram();
    if (!program) throw Error("Camera program allocation failed");
    let vs: WebGLShader | undefined, fs: WebGLShader | undefined;
    try {
      vs = state.compile(gl.VERTEX_SHADER, shader.triangle);
      fs = state.compile(gl.FRAGMENT_SHADER, body);
      gl.attachShader(program, vs);
      gl.attachShader(program, fs);
      gl.linkProgram(program);
      if (!gl.getProgramParameter(program, gl.LINK_STATUS))
        throw Error(gl.getProgramInfoLog(program) || "Camera pass link failed");
      const locations = new Map<string, WebGLUniformLocation | null>();
      const entry = {
        program,
        location(name: string) {
          if (!locations.has(name))
            locations.set(name, gl.getUniformLocation(program, name));
          return locations.get(name)!;
        },
      };
      programs.set(body, entry);
      return entry;
    } catch (error) {
      gl.deleteProgram(program);
      throw error;
    } finally {
      if (vs) gl.deleteShader(vs);
      if (fs) gl.deleteShader(fs);
    }
  }

  function release(lost: boolean) {
    if (!lost) {
      for (const frame of frames) gl.deleteFramebuffer(frame);
      for (const texture of textures) gl.deleteTexture(texture);
      for (const buffer of buffers) gl.deleteRenderbuffer(buffer);
    }
    frames.length = textures.length = buffers.length = 0;
    targets = undefined;
  }

  // Everything is resolved once, after all geometry. Only a mirror image needs
  // the depth of the opaque draws before that.
  function multisample(width: number, height: number, format: number) {
    // Limit the extra 4x color + depth storage to 192 MiB at RGBA16F.
    if (width * height > (reflections ? 4096 * 2160 : 4096 * 1024)) return;
    if (samples === undefined) {
      const counts = (type: number): Int32Array =>
        gl.getInternalformatParameter(gl.RENDERBUFFER, type, gl.SAMPLES);
      const color = counts(format);
      const depth = counts(gl.DEPTH_COMPONENT24);
      samples = [4, 2].find((n) => color.includes(n) && depth.includes(n)) ?? 0;
    }
    if (!samples) return;
    const frame = gl.createFramebuffer();
    if (!frame) throw Error("Camera framebuffer allocation failed");
    frames.push(frame);
    state.bind(frame, frame);
    try {
      for (const [attachment, type] of [
        [gl.COLOR_ATTACHMENT0, format],
        ...(reflections ? ([[gl.COLOR_ATTACHMENT1, gl.RGBA8]] as const) : []),
        [gl.DEPTH_ATTACHMENT, gl.DEPTH_COMPONENT24],
      ] as const) {
        const buffer = gl.createRenderbuffer();
        if (!buffer) throw Error("Camera renderbuffer allocation failed");
        buffers.push(buffer);
        gl.bindRenderbuffer(gl.RENDERBUFFER, buffer);
        gl.renderbufferStorageMultisample(
          gl.RENDERBUFFER,
          samples,
          type,
          width,
          height,
        );
        gl.framebufferRenderbuffer(
          gl.FRAMEBUFFER,
          attachment,
          gl.RENDERBUFFER,
          buffer,
        );
      }
      if (reflections)
        gl.drawBuffers([gl.COLOR_ATTACHMENT0, gl.COLOR_ATTACHMENT1]);
    } finally {
      gl.bindRenderbuffer(gl.RENDERBUFFER, null);
    }
    if (gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE) {
      // Some implementations support the formats separately but not together.
      release(false);
      samples = 0;
      return;
    }
    return {
      framebuffer: frame,
      readFramebuffer: frame,
      viewport: [0, 0, width, height],
      depthMask: true,
    };
  }

  function allocate(width: number, height: number) {
    const format = hdr ? gl.RGBA16F : gl.SRGB8_ALPHA8;
    function texture(
      w: number,
      h: number,
      type: number = format,
      linear = true,
      levels = 1,
    ) {
      const t = gl.createTexture();
      if (!t) throw Error("Camera texture allocation failed");
      textures.push(t);
      gl.bindTexture(gl.TEXTURE_2D, t);
      gl.texStorage2D(gl.TEXTURE_2D, levels, type, w, h);
      for (const param of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER])
        gl.texParameteri(
          gl.TEXTURE_2D,
          param,
          !linear
            ? gl.NEAREST
            : levels > 1 && param === gl.TEXTURE_MIN_FILTER
              ? gl.LINEAR_MIPMAP_LINEAR
              : gl.LINEAR,
        );
      for (const param of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T])
        gl.texParameteri(gl.TEXTURE_2D, param, gl.CLAMP_TO_EDGE);
      return t;
    }

    function target(
      scale: number,
      depth?: WebGLTexture,
      receiver?: WebGLTexture,
      shared?: WebGLTexture,
    ) {
      const w = Math.ceil(width / scale),
        h = Math.ceil(height / scale);
      const color = shared ?? texture(w, h);
      const frame = gl.createFramebuffer();
      if (!frame) throw Error("Camera framebuffer allocation failed");
      frames.push(frame);
      state.bind(frame, frame);
      gl.framebufferTexture2D(
        gl.FRAMEBUFFER,
        gl.COLOR_ATTACHMENT0,
        gl.TEXTURE_2D,
        color,
        0,
      );
      if (depth)
        gl.framebufferTexture2D(
          gl.FRAMEBUFFER,
          gl.DEPTH_ATTACHMENT,
          gl.TEXTURE_2D,
          depth,
          0,
        );
      if (receiver) {
        gl.framebufferTexture2D(
          gl.FRAMEBUFFER,
          gl.COLOR_ATTACHMENT1,
          gl.TEXTURE_2D,
          receiver,
          0,
        );
        gl.drawBuffers([gl.COLOR_ATTACHMENT0, gl.COLOR_ATTACHMENT1]);
      }
      if (gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE)
        throw Error("Camera framebuffer incomplete");
      return {
        color,
        framebuffer: frame,
        readFramebuffer: frame,
        viewport: [0, 0, w, h],
        depthMask: !!depth,
      };
    }

    const multisampled = multisample(width, height, format);
    const depth =
      multisampled && !reflections
        ? undefined
        : texture(width, height, gl.DEPTH_COMPONENT24, false);
    const receiver = reflections
      ? texture(width, height, gl.RGBA8, false)
      : undefined;
    // Rough reflections read the scene in the mip that is as wide as they are.
    const scene = target(
      1,
      depth,
      receiver,
      reflections ? texture(width, height, format, true, 8) : undefined,
    );
    const reflected = receiver ? target(1) : undefined;
    const reflection =
      receiver && reflected && depth
        ? {
            depth,
            receiver,
            reflected,
            planar: target(2),
            traced: target(2),
          }
        : undefined;
    const glow =
      bloom && !reflections
        ? { near: target(2), temp: target(2), far: target(8), wide: target(8) }
        : undefined;
    // From half of the picture down to a few pixels, each size twice.
    const sizes = Math.max(3, Math.min(8, Math.floor(Math.log2(height)) - 3));
    const halos =
      bloom && reflections
        ? Array.from({ length: sizes }, (_, i) => ({
            own: target(2 ** (i + 1)),
            all: target(2 ** (i + 1)),
          }))
        : undefined;
    gl.bindTexture(gl.TEXTURE_2D, null);
    state.check();
    return { width, height, multisampled, scene, reflection, glow, halos };
  }

  function bind(target: Target) {
    state.bind(target.framebuffer, target.readFramebuffer);
    state.viewport(target.viewport);
    state.depth(target.depthMask);
  }

  function geometry(target: Target) {
    bind(target);
    state.invalidate();
    gl.enable(gl.DEPTH_TEST);
    gl.enable(gl.CULL_FACE);
    gl.disable(gl.BLEND);
    gl.disable(gl.SCISSOR_TEST);
    gl.frontFace(gl.CCW);
    gl.depthFunc(gl.LESS);
  }

  function screen(
    body: string,
    dest: Target,
    inputs: Record<string, WebGLTexture>,
  ) {
    const program = pass(body);
    bind(dest);
    gl.disable(gl.BLEND);
    gl.disable(gl.DEPTH_TEST);
    gl.disable(gl.CULL_FACE);
    gl.disable(gl.SCISSOR_TEST);
    state.depth(false);
    gl.useProgram(program.program);
    gl.bindVertexArray(vao);
    let unit = 0;
    for (const name in inputs) {
      gl.activeTexture(gl.TEXTURE0 + unit);
      gl.bindSampler(unit, null);
      gl.bindTexture(gl.TEXTURE_2D, inputs[name]!);
      gl.uniform1i(program.location(name), unit++);
    }
    return program.location;
  }

  function draw() {
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }

  function unbind() {
    for (let i = 3; i >= 0; i--) {
      gl.activeTexture(gl.TEXTURE0 + i);
      gl.bindTexture(gl.TEXTURE_2D, null);
    }
    gl.bindVertexArray(null);
    gl.useProgram(null);
    state.invalidate();
  }

  function begin(
    strength: number,
    gain: number,
    projection: Float32Array,
    inv: Float32Array,
    clear: Float32Array,
  ) {
    if (previous) throw Error("Overlapping camera effects");
    const saved = state.target();
    const width = saved.viewport[2]!,
      height = saved.viewport[3]!;
    if (width * height > 4096 * 2160) return 2;
    hdr ??= !!gl.getExtension("EXT_color_buffer_float");
    bloom = strength;
    reflections = gain;
    clip.set(projection);
    inverse.set(inv);
    try {
      vao ??= gl.createVertexArray();
      if (!vao) throw Error("Camera vertex array allocation failed");
      if (
        !targets ||
        targets.width !== width ||
        targets.height !== height ||
        !!(targets.glow ?? targets.halos) !== !!bloom ||
        !!targets.reflection !== !!reflections
      ) {
        release(false);
        gl.activeTexture(gl.TEXTURE0);
        targets = allocate(width, height);
      }
      geometry(targets.multisampled ?? targets.scene);
      if (reflections)
        gl.drawBuffers([gl.COLOR_ATTACHMENT0, gl.COLOR_ATTACHMENT1]);
      gl.clearBufferfv(gl.COLOR, 0, clear);
      if (reflections) gl.clearBufferfv(gl.COLOR, 1, [0, 0, 0, 0]);
      gl.clear(gl.DEPTH_BUFFER_BIT);
      previous = saved;
      return 1;
    } catch (error) {
      geometry(saved);
      release(false);
      throw error;
    }
  }

  /** Copies what the multisampled target holds to the textures of the scene. */
  function settle(mask: number, attachment: number = gl.COLOR_ATTACHMENT0) {
    const { width: w, height: h, multisampled, scene } = targets!;
    if (!multisampled) return;
    state.bind(scene.framebuffer, multisampled.framebuffer);
    gl.disable(gl.SCISSOR_TEST);
    const second = attachment !== gl.COLOR_ATTACHMENT0;
    if (mask === gl.COLOR_BUFFER_BIT && second) {
      gl.readBuffer(attachment);
      gl.drawBuffers([gl.NONE, attachment]);
    } else if (reflections) gl.drawBuffers([gl.COLOR_ATTACHMENT0, gl.NONE]);
    gl.blitFramebuffer(0, 0, w, h, 0, 0, w, h, mask, gl.NEAREST);
    if (second) gl.readBuffer(gl.COLOR_ATTACHMENT0);
  }

  function beginMirror() {
    const t = targets!;
    settle(gl.DEPTH_BUFFER_BIT);
    bind(t.reflection!.planar);
    gl.disable(gl.DEPTH_TEST);
    gl.frontFace(gl.CW);
    gl.clearBufferfv(gl.COLOR, 0, [0, 0, 0, 0]);
    mirror = true;
  }

  function resolve() {
    mirror = false;
    // Blended draws go over the same target. They receive no reflections.
    const t = targets!;
    geometry(t.multisampled ?? t.scene);
    gl.drawBuffers([gl.COLOR_ATTACHMENT0, gl.NONE]);
    // From here on the alpha of the picture counts how much of a receiver the
    // blended draws cover, because a mirror image lies behind them.
    gl.colorMask(false, false, false, true);
    gl.clearBufferfv(gl.COLOR, 0, [0, 0, 0, 0]);
    gl.colorMask(true, true, true, true);
  }

  /** What the receivers of the whole picture reflect, on top of it. */
  function reflect() {
    const t = targets!,
      r = t.reflection!;
    settle(gl.COLOR_BUFFER_BIT, gl.COLOR_ATTACHMENT1);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, t.scene.color);
    gl.generateMipmap(gl.TEXTURE_2D);
    const trace = screen(shader.reflections, r.traced, {
      source: t.scene.color,
      depthMap: r.depth,
      receiver: r.receiver,
    });
    gl.uniformMatrix4fv(trace("clip"), false, clip);
    gl.uniformMatrix4fv(trace("inverseClip"), false, inverse);
    draw();
    const combine = screen(shader.combine, r.reflected, {
      source: t.scene.color,
      receiver: r.receiver,
      planar: r.planar.color,
      traced: r.traced.color,
    });
    gl.uniform1f(combine("gain"), reflections);
    draw();
    return r.reflected.color;
  }

  function end(present: boolean) {
    const dest = previous!,
      t = targets!;
    try {
      if (!present) return;
      settle(gl.COLOR_BUFFER_BIT);
      const source = t.reflection ? reflect() : t.scene.color;
      const halos = t.halos;
      if (halos) {
        screen(shader.highlight, halos[0]!.own, { source });
        draw();
        for (let i = 1; i < halos.length; i++) {
          screen(shader.shrink, halos[i]!.own, {
            source: halos[i - 1]!.own.color,
          });
          draw();
        }
        for (let i = halos.length - 2; i >= 0; i--) {
          const wider = halos[i + 1]!;
          const share = screen(shader.spread, halos[i]!.all, {
            source: halos[i]!.own.color,
            wider: (i === halos.length - 2 ? wider.own : wider.all).color,
          });
          gl.uniform1f(share("share"), 1.22);
          draw();
        }
      }
      const glow = t.glow;
      if (glow) {
        screen(shader.highlight, glow.near, { source });
        draw();
        const blur = (from: WebGLTexture, to: Target, x: number, y: number) => {
          const loc = screen(shader.blur, to, { source: from });
          gl.uniform2f(loc("axis"), x, y);
          draw();
        };
        blur(glow.near.color, glow.temp, 1, 0);
        blur(glow.temp.color, glow.near, 0, 1);
        blur(glow.near.color, glow.wide, 4, 0);
        blur(glow.wide.color, glow.far, 0, 1);
      }
      const finish = screen(shader.finish, dest, {
        source,
        nearGlow: halos?.[0]!.all.color ?? glow?.near.color ?? source,
        farGlow: glow?.far.color ?? source,
      });
      gl.uniform1f(finish("bloom"), halos ? bloom / halos.length : bloom);
      gl.uniform1f(finish("neon"), halos ? 1 : 0);
      draw();
    } finally {
      previous = undefined;
      mirror = false;
      unbind();
      geometry(dest);
    }
  }

  return {
    begin,
    beginMirror,
    resolve,
    end,
    /** The gains of bloom and reflections while a camera with them is drawn. */
    get gains(): readonly [number, number] {
      return previous ? [bloom, reflections] : [0, 0];
    },
    get hdr() {
      return !!previous && hdr === true;
    },
    get mirrorDepth() {
      return mirror ? targets!.reflection!.depth : null;
    },
    plane(
      inverseLocation: WebGLUniformLocation | null,
      plane: WebGLUniformLocation | null,
      y: number,
    ) {
      const size = targets!.reflection!.planar.viewport;
      gl.uniformMatrix4fv(inverseLocation, false, inverse);
      gl.uniform3f(plane, 1 / size[2]!, 1 / size[3]!, y);
    },
    reset(lost: boolean) {
      release(lost);
      if (!lost) {
        gl.deleteVertexArray(vao);
        for (const { program } of programs.values()) gl.deleteProgram(program);
      }
      programs.clear();
      vao = null;
      previous = undefined;
      mirror = false;
      hdr = undefined;
      samples = undefined;
    },
  };
}
