import { mountBrowserApplication } from "./browser.js";
import { gallerySceneFromHash } from "./scene-catalog.js";
import { GALLERY_SCENE_DEFINITIONS } from "./scene-registry.js";

const sandcastle = document.documentElement.dataset.sandcastle;
mountBrowserApplication({
  title: "IPP interactive demos",
  scenes: GALLERY_SCENE_DEFINITIONS,
  initial: gallerySceneFromHash(location.hash),
  ...(sandcastle && {
    link: {
      label: "Open Sandcastle",
      open: () => location.assign(sandcastle),
    },
  }),
});
