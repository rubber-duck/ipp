import assert from "node:assert/strict";

/** Pixel expectations are independent of producer/import implementation. */
export async function nativeHtmlScenario(driver, engine) {
  const opaque = engine === "webkit";
  const panel = opaque ? [255, 150, 150, 255] : [188, 0, 188, 255];
  const changed = opaque ? [156, 255, 161, 255] : [0, 188, 188, 255];
  const backing = opaque ? [255, 255, 255, 255] : [0, 0, 255, 255];
  const near = (a, b, tolerance = 5) =>
    a.every((v, i) => Math.abs(v - b[i]) <= tolerance);
  const pixel = (frame, x, y) =>
    Array.from(
      frame.pixels.slice(
        (y * frame.width + x) * 4,
        (y * frame.width + x) * 4 + 4,
      ),
    );
  const expectPixels = async (label, samples) => {
    const deadline = Date.now() + 15_000;
    for (;;) {
      const frame = await driver.capture();
      const mismatch = samples.find(
        ([x, y, color, tolerance]) =>
          !near(pixel(frame, x, y), color, tolerance),
      );
      if (!mismatch) {
        await driver.save(label, frame);
        return frame;
      }
      if (Date.now() > deadline) {
        await driver.save(`${label}-failed`, frame);
        const [x, y, color] = mismatch;
        assert.fail(
          `${label}: expected ${color} at (${x},${y}), got ${pixel(frame, x, y)}, errors ${await driver.errors()}`,
        );
      }
      await new Promise((resolve) => setTimeout(resolve, 30));
    }
  };
  const expect = (label, marker, center) =>
    expectPixels(label, [
      [4, 4, marker],
      [32, 24, center],
    ]);
  const initial = await expect("initial-alpha", [0, 255, 0, 255], panel);
  assert.ok(
    near(pixel(initial, 100, 110), [255, 128, 0, 255]),
    "nested canvas is included in the accelerated frame",
  );
  // The WebKit producer publishes continuously, even for static content.
  if (engine === "cef") await checkIdleAllocations(driver);
  await driver.click(64, 44);
  await expect("clicked", [255, 0, 0, 255], changed);
  await driver.click(110, 44);
  await driver.text("CEF");
  await expect("typed", [255, 255, 0, 255], changed);
  await driver.key("Backspace");
  await expect("backspace", [255, 255, 255, 255], changed);
  await driver.text("F");
  await expect("retyped", [255, 255, 0, 255], changed);
  assert.ok(driver.hasPageFocus());
  await driver.key("Escape", 3);
  assert.equal(
    driver.hasPageFocus(),
    false,
    "Ctrl+Shift+Escape releases page focus",
  );
  await driver.click(16, 88);
  const navigationDeadline = Date.now() + 5000;
  while (
    !(await driver.navigations()).length &&
    Date.now() < navigationDeadline
  )
    await new Promise((resolve) => setTimeout(resolve, 20));
  assert.match(
    (await driver.navigations())[0] ?? "",
    /replacement\.html$/,
    "links return navigation to the client",
  );
  await expect("navigation-awaits-client", [255, 255, 0, 255], changed);
  await driver.replace("form.html");
  await expect("form-ready", [255, 0, 0, 255], backing);
  await driver.click(64, 44);
  await expect("form-submitted", [22, 128, 75, 255], backing);
  await driver.replace("scroll.html");
  await expect("scroll-ready", [255, 0, 0, 255], [255, 0, 0, 255]);
  await driver.hover(80, 60);
  await expect("hovered", [0, 255, 0, 255], [0, 255, 0, 255]);
  // AppKit has a dedicated mouseDragged path. The current CEF bridge sends
  // a plain mouse move without a held-button flag.
  if (engine === "webkit") {
    await driver.drag(24, 160, 84);
    await expect("dragged", [0, 255, 255, 255], [0, 255, 255, 255]);
  }
  await driver.wheel(80, 60, 200);
  await expect("scrolled", [255, 255, 0, 255], [255, 255, 0, 255]);
  if (engine === "webkit") {
    await driver.replace("webgl.html");
    await expect("webgl", [0, 255, 255, 255], [255, 0, 0, 255]);
    await driver.click(32, 24);
    await expect("webgl-repaint", [0, 255, 255, 255], [0, 255, 0, 255]);

    const white = [255, 255, 255, 255];
    const red = [255, 0, 0, 255];
    const green = [0, 255, 0, 255];
    // Allow codec color conversion error only inside the decoded picture.
    const bottom = [64, 88, [0, 0, 255, 255], 32];
    const playing = (label, color) =>
      expectPixels(label, [[4, 4, green], [32, 24, color, 32], bottom]);

    await driver.replace("video.html");
    await expect("video-ready", [255, 255, 0, 255], white);
    await driver.click(64, 40);
    await playing("video-red", red);
    await playing("video-green", green);
    await driver.click(64, 40);
    await expectPixels("video-paused", [
      [4, 4, [0, 255, 255, 255]],
      [32, 24, white],
      [64, 24, red, 32],
      bottom,
    ]);
    await driver.click(64, 40);
    await expectPixels("video-removed", [
      [4, 4, [255, 0, 255, 255]],
      [32, 24, white],
      [64, 88, white],
    ]);

    await driver.replace("webrtc.html");
    await playing("webrtc-red", red);
    await driver.click(64, 40);
    await playing("webrtc-green", green);
  }
  await driver.replace("replacement.html");
  const replacement = opaque ? [127, 255, 127, 255] : changed;
  await expect("replaced", [255, 0, 0, 255], replacement);
  await driver.resize(63, 31);
  const resized = await expect("resized", [255, 0, 0, 255], replacement);
  assert.ok(
    near(pixel(resized, 80, 48), [0, 0, 255, 255]),
    "old extent is no longer visible",
  );
  await driver.recover();
  await expect("recovered", [255, 0, 0, 255], replacement);
  driver.disconnect();
  await expect("disconnected", [0, 0, 255, 255], [0, 0, 255, 255]);
  await driver.resize(192, 128);
  await driver.reconnect();
  await expect("reconnected", [0, 255, 0, 255], panel);
  await driver.click(64, 44);
  await expect("reconnected-click", [255, 0, 0, 255], changed);
  await driver.withdraw();
  await expect("withdrawn", [0, 0, 255, 255], [0, 0, 255, 255]);
  assert.deepEqual(await driver.errors(), []);
}

async function checkIdleAllocations(driver) {
  const allocations = await driver.allocations();
  assert.equal(allocations.availability.allocations, "available");
  assert.ok(
    BigInt(allocations.window.lastBoundary) -
      BigInt(allocations.window.firstBoundary) >=
      10n,
    "measure several completed native frames",
  );
  const recurring = allocations.categories.filter(
    (category) => category.name !== "unattributed",
  );
  assert.ok(
    allocations.stages.some((stage) => BigInt(stage.calls) >= 10n),
    "Host frame processing was measured",
  );
  assert.deepEqual(
    recurring.filter((category) => BigInt(category.allocationCalls) !== 0n),
    [],
    "unchanged native evaluation and rendering reuse their storage",
  );
  assert.deepEqual(
    allocations.stages.filter((stage) => BigInt(stage.allocationCalls) !== 0n),
    [],
    "unchanged World System passes reuse their storage",
  );
}

/** Compare the same 176x112 document as a top-level page and a subframe. */
export async function nativeFrameScenario(driver, address) {
  async function capture(label, ready) {
    const deadline = Date.now() + 20000;
    for (;;) {
      const frame = await driver.capture();
      const result = await ready(frame.pixels);
      if (result || Date.now() > deadline) {
        await driver.save(label, frame);
        assert.ok(
          result,
          `${label} was not visible, errors ${await driver.errors()}`,
        );
        return frame.pixels;
      }
      await new Promise((resolve) => setTimeout(resolve, 70));
    }
  }
  await driver.resize(176, 112);
  await driver.replace(address);
  const reference = await capture("direct", async (pixels) => {
    let ink = 0,
      paper = 0;
    for (let y = 0; y < 112; y++)
      for (let x = 0; x < 176; x++) {
        const i = 4 * (192 * y + x);
        if (pixels[i] < 100 && pixels[i + 1] < 100 && pixels[i + 2] < 100)
          ink++;
        if (pixels[i] > 225 && pixels[i + 1] > 225 && pixels[i + 2] > 225)
          paper++;
      }
    return (
      ink > 100 &&
      paper > 10000 &&
      (await driver.navigations()).includes(address)
    );
  });
  // A transparent child lets the cyan parent show through anti-aliased
  // edges. Compare the shapes of the letters in both directions.
  const inkAt = (pixels, offset) =>
    Math.max(pixels[offset], pixels[offset + 1], pixels[offset + 2]) <= 160;
  await driver.resize(192, 128);
  await driver.replace("https-frame.html");
  await capture("embedded", (pixels) => {
    if (pixels[0] > 5 || pixels[1] < 250 || pixels[2] < 250) return false;
    let union = 0,
      intersection = 0;
    for (let y = 0; y < 112; y++) {
      for (let x = 0; x < 176; x++) {
        const src = 4 * (192 * y + x);
        const direct = inkAt(reference, src);
        const embedded = inkAt(pixels, src + 4 * (8 * 192 + 8));
        if (direct || embedded) union++;
        if (direct && embedded) intersection++;
      }
    }
    return intersection > 100 && intersection / union > 0.95;
  });
  assert.deepEqual(await driver.errors(), []);
}
