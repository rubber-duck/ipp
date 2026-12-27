import assets from "../../examples/demos/shared/native-assets.json" with {
  type: "json",
};

/** Both desktop and iOS mount the same gallery products under one prefix. */
export const GALLERY_ASSET_PREFIX = assets.prefix;
export const galleryAssetProducts = assets.products;

export function galleryReadSources(root: string) {
  return [{ prefix: GALLERY_ASSET_PREFIX, directory: root }];
}

export function nativeGalleryPath(path: string) {
  return path.startsWith(GALLERY_ASSET_PREFIX)
    ? path.slice(GALLERY_ASSET_PREFIX.length)
    : path.replace(/^\/?target\//, "");
}
