import {
  isGallerySkin,
  type GallerySkin,
} from "../../shared/skin-preference.js";
import {
  DEFAULT_DEMO_FONT,
  demoFont,
  type GalleryFont,
} from "../../shared/fonts.js";

export const COCKPIT_SCREEN_TITLES = [
  "Display controls",
  "System monitor",
  "Terminal",
  "Browser",
] as const;
export const COCKPIT_PANE_COUNT = COCKPIT_SCREEN_TITLES.length;

/** Operator settings; component state and animation clocks remain in the World. */
export interface CockpitOptions {
  panelOpacity: number;
  skin: GallerySkin;
  font: GalleryFont;
  projection: number;
  surface: "flat" | "curved";
  exploded: boolean;
  surfaceCaching: "off" | "auto" | "force";
  surfaceRefreshHz: number;
  surfaceTextureSize: number;
  carousel: number;
  carouselDragging: boolean;
}

export const COCKPIT_SCREEN_DISTANCE = { min: 8.8, max: 12 } as const;

export const COCKPIT_DEFAULTS: CockpitOptions = {
  panelOpacity: 0.98,
  skin: "glass",
  font: DEFAULT_DEMO_FONT,
  projection: 10,
  surface: "curved",
  exploded: false,
  surfaceCaching: "off",
  surfaceRefreshHz: 5,
  surfaceTextureSize: 2048,
  carousel: 0,
  carouselDragging: false,
};

export function cockpitOptions(
  value: Readonly<Record<string, unknown>>,
): CockpitOptions {
  const number = (
    name: keyof CockpitOptions,
    minimum: number,
    maximum: number,
  ) => {
    const result = Number(value[name] ?? COCKPIT_DEFAULTS[name]);
    if (!Number.isFinite(result)) throw new Error(`Invalid cockpit ${name}`);
    return Math.max(minimum, Math.min(maximum, result));
  };
  return {
    panelOpacity: number("panelOpacity", 0.55, 1),
    skin: isGallerySkin(value.skin) ? value.skin : "glass",
    font: demoFont(value.font).key,
    surface: value.surface === "flat" ? "flat" : "curved",
    exploded: Boolean(value.exploded),
    surfaceCaching:
      value.surfaceCaching === "auto" || value.surfaceCaching === "force"
        ? value.surfaceCaching
        : "off",
    surfaceRefreshHz: number("surfaceRefreshHz", 0.5, 30),
    surfaceTextureSize: Math.round(number("surfaceTextureSize", 256, 2048)),
    projection: number(
      "projection",
      COCKPIT_SCREEN_DISTANCE.min,
      COCKPIT_SCREEN_DISTANCE.max,
    ),
    carousel: number("carousel", 0, COCKPIT_PANE_COUNT - 1),
    carouselDragging: Boolean(value.carouselDragging),
  };
}
