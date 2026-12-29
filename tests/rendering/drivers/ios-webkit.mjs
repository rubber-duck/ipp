/** Run against an already launched iOS Metal gallery with its exported client. */
import { writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { encodePng } from "../../../dist/tests/harness/images.js";
import { assertWebKit } from "../../../dist/tests/rendering/scenarios/metal-webkit.js";

const directory = resolve(process.argv[2]);
const { IppHostClient } = await import(
  pathToFileURL(join(directory, "client/generated.js")).href
);
const host = await IppHostClient.connectWebSocket(
  process.argv[3] ?? "ws://127.0.0.1:47681",
);
try {
  await assertWebKit(
    host,
    (name, frame) =>
      writeFile(join(directory, `webkit-${name}.png`), encodePng(frame)),
    { recovery: false, platform: "ios" },
  );
} finally {
  await host.close();
}
