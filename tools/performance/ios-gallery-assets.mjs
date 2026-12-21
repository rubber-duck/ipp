/** Save the two Blender Worlds through the same iOS Host that will render them. */
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { constants, readFileSync } from "node:fs";
import { cp, mkdir, readFile, symlink, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import assets from "../../examples/demos/shared/native-assets.json" with {
  type: "json",
};
import { importBlenderScene } from "../../dist/integrations/blender/client/disk-import.js";

export async function prepareGalleryAssets(output, url, sdk, requested) {
  const assetRoot = join(output, "assets");
  await mkdir(assetRoot);
  for (const folder of assets.common)
    await symlink(resolve("target", folder), join(assetRoot, folder));
  const ioRead = [{ prefix: assets.prefix, directory: assetRoot }];
  const importer = await sdk.IppHostClient.connectWebSocket(url, {
    timeoutMs: 60000,
    logLevel: "warn",
  });
  try {
    for (const { scene, prefix, directory: folder } of assets.scenes) {
      if (requested && !requested.includes(scene)) continue;
      const directory = join(assetRoot, folder);
      await cp(resolve("target", folder), directory, {
        recursive: true,
        mode: constants.COPYFILE_FICLONE,
      });
      ioRead.push({ prefix, directory });
      const assetName = (value) => {
        const match = /^\/assets\/([a-zA-Z0-9_-]+(?:\/[a-zA-Z0-9_-]+)*)$/.exec(
          value,
        );
        assert.ok(match, `Invalid Blender source: ${value}`);
        return match[1];
      };
      const snapshot = JSON.parse(
        await readFile(join(directory, "blender-scene.json"), "utf8"),
      );
      const saved = await importBlenderScene(
        importer,
        sdk,
        snapshot,
        {
          resolve: (value) => prefix + assetName(value),
          read: (value) =>
            "data:application/octet-stream;base64," +
            readFileSync(join(directory, assetName(value))).toString("base64"),
          publishAnimation: async (bytes) => {
            const name = createHash("sha256").update(bytes).digest("hex");
            assert.ok(
              (await readFile(join(directory, name))).equals(bytes),
              "Device animation must match its bundled resource",
            );
            return prefix + name;
          },
        },
        {
          symbolicId: scene,
          clipsOnly: scene === "platformer",
          additionalSystems: [
            "ipp.surface",
            "ipp.world-attachment",
            "ipp.lifecycle-publisher",
          ],
        },
      );
      await writeFile(join(directory, scene + ".ipp"), saved.bytes);
      const manifestPath = join(directory, "manifest.json");
      const manifest = JSON.parse(await readFile(manifestPath, "utf8"));
      await writeFile(
        manifestPath,
        JSON.stringify({ ...manifest, ...saved.manifest }),
      );
    }
  } finally {
    await importer.close();
  }
  return { assetRoot, ioRead };
}
