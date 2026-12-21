import { join } from "node:path";
import assets from "../../examples/demos/shared/native-assets.json" with {
  type: "json",
};

/** The gallery owns the products, mount points and browser-to-native names. */
export const GALLERY_ASSET_PREFIX = assets.prefix;

export const galleryAssetProducts = [
  ...assets.common,
  ...assets.scenes.map(({ directory }) => directory),
];

export function galleryReadSources(root: string) {
  return [
    { prefix: assets.prefix, directory: root },
    ...assets.scenes.map(({ prefix, directory }) => ({
      prefix,
      directory: join(root, directory),
    })),
  ];
}

export function nativeGalleryPath(path: string) {
  const relative = path.startsWith(assets.prefix)
    ? path.slice(assets.prefix.length)
    : path.replace(/^\/?target\//, "");
  for (const { browserDirectory, directory } of assets.scenes) {
    if (relative.startsWith(browserDirectory + "/")) {
      return directory + relative.slice(browserDirectory.length);
    }
  }
  return relative;
}
