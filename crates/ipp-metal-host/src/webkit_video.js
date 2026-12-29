// WKWebView can host video outside the layer tree CARenderer composites.
// Run in a separate WKContentWorld. Leave the player, audio and input alone.
(() => {
  if (
    !navigator.gpu ||
    !globalThis.VideoFrame ||
    !HTMLVideoElement.prototype.requestVideoFrameCallback
  )
    return;

  // Share one pipeline within this document, created on first visible video.
  let renderer;
  const active = new Map();
  const encrypted = new WeakSet();

  async function createRenderer() {
    const adapter = await navigator.gpu.requestAdapter();
    if (!adapter || adapter.info?.isFallbackAdapter) return;
    const device = await adapter.requestDevice();
    device.lost.then(() => {
      renderer = undefined;
      for (const video of active.keys()) {
        visibility.unobserve(video);
        stop(video);
      }
    });
    const format = navigator.gpu.getPreferredCanvasFormat();
    const module = device.createShaderModule({
      code: `
        struct Vertex { @builtin(position) position: vec4f, @location(0) uv: vec2f }
        @vertex fn vertex(@builtin(vertex_index) n: u32) -> Vertex {
          let uv = vec2f(f32((n << 1u) & 2u), f32(n & 2u));
          return Vertex(vec4f(uv * vec2f(2, -2) + vec2f(-1, 1), 0, 1), uv);
        }
        @group(0) @binding(0) var filtering: sampler;
        @group(0) @binding(1) var picture: texture_external;
        @fragment fn fragment(v: Vertex) -> @location(0) vec4f {
          return textureSampleBaseClampToEdge(picture, filtering, v.uv);
        }
      `,
    });
    const pipeline = await device.createRenderPipelineAsync({
      layout: "auto",
      vertex: { module, entryPoint: "vertex" },
      fragment: { module, entryPoint: "fragment", targets: [{ format }] },
    });
    const layout = pipeline.getBindGroupLayout(0);
    const sampler = device.createSampler({
      minFilter: "linear",
      magFilter: "linear",
    });
    function draw(context, frame) {
      const texture = device.importExternalTexture({ source: frame });
      const group = device.createBindGroup({
        layout,
        entries: [
          { binding: 0, resource: sampler },
          { binding: 1, resource: texture },
        ],
      });
      const encoder = device.createCommandEncoder();
      const pass = encoder.beginRenderPass({
        colorAttachments: [
          {
            view: context.getCurrentTexture().createView(),
            loadOp: "clear",
            storeOp: "store",
          },
        ],
      });
      pass.setPipeline(pipeline);
      pass.setBindGroup(0, group);
      pass.draw(3);
      pass.end();
      device.queue.submit([encoder.finish()]);
    }
    return { device, format, draw };
  }

  function stop(video) {
    const state = active.get(video);
    if (!state) return;
    active.delete(video);
    if (state.callback != null) video.cancelVideoFrameCallback(state.callback);
    state.resize?.disconnect();
    state.changes?.disconnect();
    state.context?.unconfigure();
    state.canvas.remove();
  }

  function eligible(video) {
    return (
      video.isConnected &&
      video.ownerDocument === document &&
      !encrypted.has(video) &&
      !video.mediaKeys &&
      !video.webkitKeys
    );
  }

  function start(video) {
    if (active.has(video) || !eligible(video)) return;
    const canvas = document.createElement("canvas");
    canvas.setAttribute("aria-hidden", "true");
    const state = { canvas };
    active.set(video, state);
    // Source replacement or scrolling can retire this request during setup.
    (renderer ??= createRenderer())
      .then((gpu) => {
        if (active.get(video) !== state) return;
        if (!gpu || !eligible(video)) return stop(video);
        attach(video, state, gpu);
      })
      .catch(() => {
        if (active.get(video) === state) stop(video);
      });
  }

  function attach(video, state, gpu) {
    const { canvas } = state;
    const context = canvas.getContext("webgpu");
    if (!context) return stop(video);
    state.context = context;
    context.configure({ device: gpu.device, format: gpu.format });

    // Share the video's containing block and paint immediately behind it.
    // Keep the original in place for hit testing, captions and controls.
    let previous;
    function position() {
      if (active.get(video) !== state) return;
      if (!eligible(video)) return stop(video);
      const style = getComputedStyle(video);
      const css = `all:initial;pointer-events:none!important;
        position:${style.position === "fixed" ? "fixed" : "absolute"};
        left:${video.offsetLeft}px;top:${video.offsetTop}px;
        width:${video.offsetWidth}px;height:${video.offsetHeight}px;
        object-fit:${style.objectFit};object-position:${style.objectPosition};
        transform:${style.transform};transform-origin:${style.transformOrigin};
        box-sizing:border-box;padding:${style.padding};
        border:solid transparent;border-width:${style.borderWidth};
        border-radius:${style.borderRadius};z-index:${style.zIndex};
        filter:${style.filter};clip-path:${style.clipPath};
        opacity:${style.opacity};visibility:${style.visibility};`;
      if (css !== previous) {
        canvas.style.cssText = css;
        previous = css;
      }
    }

    function paint() {
      if (active.get(video) !== state) return;
      state.callback = undefined;
      if (!eligible(video)) return stop(video);
      try {
        if (video.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA) {
          // Direct HTMLVideoElement imports can also return black. VideoFrame
          // references the decoded image and enforces the browser's origin check.
          const frame = new VideoFrame(video);
          try {
            // Preserve the video's aspect ratio without allocating a surface
            // larger than the viewport for a high-resolution source.
            const limit = Math.min(
              gpu.device.limits.maxTextureDimension2D,
              Math.max(innerWidth, innerHeight) * devicePixelRatio,
            );
            const scale = Math.min(
              1,
              limit / Math.max(video.videoWidth, video.videoHeight),
            );
            const width = Math.ceil(video.videoWidth * scale);
            const height = Math.ceil(video.videoHeight * scale);
            if (canvas.width !== width) canvas.width = width;
            if (canvas.height !== height) canvas.height = height;
            position();
            gpu.draw(context, frame);
            if (canvas.parentNode !== video.parentNode) video.before(canvas);
          } finally {
            frame.close();
          }
        }
        state.callback = video.requestVideoFrameCallback(paint);
      } catch {
        // Cross-origin, unavailable or protected media stays with WebKit.
        stop(video);
      }
    }

    state.resize = new ResizeObserver(position);
    state.resize.observe(video);
    state.changes = new MutationObserver(position);
    state.changes.observe(video, {
      attributes: true,
      attributeFilter: ["style", "class"],
    });
    paint();
  }

  const visibility = new IntersectionObserver((entries) => {
    for (const { target, isIntersecting } of entries) {
      if (isIntersecting && eligible(target)) {
        start(target);
      } else {
        stop(target);
        if (!target.isConnected) visibility.unobserve(target);
      }
    }
  });

  function mediaEvent({ target, type, isTrusted }) {
    if (!isTrusted || !(target instanceof HTMLVideoElement)) return;
    if (type === "loadeddata" || type === "playing") {
      if (eligible(target)) visibility.observe(target);
      return;
    }
    if (type === "encrypted" || type === "webkitneedkey") encrypted.add(target);
    if (type === "emptied") encrypted.delete(target);
    visibility.unobserve(target);
    stop(target);
  }

  for (const type of [
    "loadeddata",
    "playing",
    "encrypted",
    "webkitneedkey",
    "emptied",
    "error",
  ]) {
    document.addEventListener(type, mediaEvent, true);
  }
})();
