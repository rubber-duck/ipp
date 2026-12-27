import test from "node:test";
import { renderPhysicsFrame } from "./drivers/physics-rendering.js";

test("React physics produces a completed webgl frame", {
  timeout: 90000,
}, async (context) => {
  await renderPhysicsFrame(
    "webgl",
    "target/browser-build/render",
    context.signal,
  );
});
