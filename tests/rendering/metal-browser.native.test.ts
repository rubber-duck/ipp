import { readFile, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import test from "node:test";
import { pathToFileURL } from "node:url";
import { encodePng } from "../harness/images.js";
import { runNativeEnvironment } from "../harness/native.js";
import { assertBrowserCanvas } from "./scenarios/metal-browser.js";

for (const engine of ["webkit", "cef"]) {
  test(`${engine} repaints and navigates an isolated 1920x1080 Metal texture`, {
    timeout: 90_000,
  }, async ({ signal }) => {
    const product = resolve("target/metal-host");
    const contract = (await import(
      pathToFileURL(join(product, "generated.js")).href
    )) as typeof import("@ipp/host-contract");
    const root = resolve("tests/rendering/fixtures/native-cef");
    const font = new Uint8Array(
      await readFile("target/font-assets/noto-sans.ippf"),
    );
    await runNativeEnvironment(
      `metal-browser-${engine}`,
      {
        executable: join(product, "ipp-metal-host"),
        schemaArtifact: join(product, "contract.bin"),
        workingDirectory: process.cwd(),
        extraArguments: [
          ...(engine === "webkit"
            ? ["--webkit", root, "--webkit-fps", "60"]
            : ["--cef", resolve("target/cef-engine"), root]),
          `--${engine}-page`,
          "test:motion",
          "motion.html",
          `--${engine}-page`,
          "test:second",
          "replacement.html",
        ],
        operationTimeoutMs: 55_000,
      },
      signal,
      async (env) => {
        const host = await contract.IppHostClient.connectWebSocket(env.url);
        try {
          await assertBrowserCanvas(
            host as unknown as Parameters<typeof assertBrowserCanvas>[0],
            font.buffer,
            (name, frame) =>
              writeFile(
                join(env.evidence.directory, `${name}.png`),
                encodePng(frame),
              ),
          );
        } finally {
          await host.close();
        }
      },
    );
  });
}
