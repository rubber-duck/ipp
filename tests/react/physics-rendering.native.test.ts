import test from "node:test";
import { renderPhysicsFrame } from "./drivers/physics-rendering.js";

test("React physics produces a completed gles frame", {
  timeout: 90000,
}, async (context) => {
  await renderPhysicsFrame("gles", "target/gles-host", context.signal);
});
