import test from "node:test";
import { mkdir, mkdtemp } from "node:fs/promises";
import { resolve, join } from "node:path";
import { withNativeHtml } from "../../dist/tests/rendering/drivers/native-cef.js";
import {
  nativeHtmlScenario,
  nativeFrameScenario,
} from "./scenarios/native-cef.mjs";

test("macOS WebKit receives routed input through the native HTML bridge", {
  skip: process.platform !== "darwin",
  timeout: 120_000,
}, async () => {
  const parent = resolve("target/integration-artifacts/metal-webkit-input");
  await mkdir(parent, { recursive: true });
  const evidence = await mkdtemp(join(parent, "run-"));
  await withNativeHtml("webkit", evidence, (driver) =>
    nativeHtmlScenario(driver, "webkit"),
  );
});

test("macOS WebKit composites a cross-origin HTTPS iframe into Metal", {
  skip: process.platform !== "darwin" || process.env.IPP_WEBKIT_LIVE !== "1",
  timeout: 90000,
}, async () => {
  const parent = resolve("target/integration-artifacts/metal-webkit-input");
  await mkdir(parent, { recursive: true });
  const evidence = await mkdtemp(join(parent, "https-"));
  await withNativeHtml(
    "webkit",
    evidence,
    (driver) => nativeFrameScenario(driver, "https://httpbin.org/html"),
    true,
  );
});
