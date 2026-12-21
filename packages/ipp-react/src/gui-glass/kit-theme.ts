import { nativeControlLooks } from "../gui-kit/native-parts.js";
import { glassAlpha } from "./palette.js";
import { glassBaseTokens } from "./tokens.js";
import { glassControlMetrics } from "./metrics.js";
import type { GuiKitRecipeInputs } from "../gui-kit/themes.js";
import type {
  GuiKitContract,
  GuiKitLook,
  GuiKitTokens,
} from "../gui-kit/kit.js";
import type { KitTheme } from "../gui-kit/themes.js";
import { extendGlassLook, glassFocusRows, glassTextRows } from "./rows.js";
import type {
  GlassColor,
  GlassContract,
  GlassRecipeInputs,
  GlassPalette,
  GlassRow,
  GlassTheme,
} from "./types.js";

export type GlassKitContract = GlassContract & GuiKitContract;
export type GlassKitRecipes = GlassKitContract & GuiKitRecipeInputs;

export interface GlassKitTheme extends GlassTheme {
  readonly accent?: GlassColor;
  readonly body?: readonly [number, number, number, number];
}

export interface GlassKitThemeOptions {
  readonly parts?: readonly string[];
  readonly accent?: GlassColor;
  readonly body?: readonly [number, number, number, number];
  readonly rows?: readonly GlassRow[];
}

/** Native coverage supplies the silhouette; painted boxes own their optical rim. */
export function glassKitTheme(
  contract: GlassKitRecipes,
  palette: GlassPalette,
  base: KitTheme,
  options: GlassKitThemeOptions = {},
): GlassKitTheme {
  const rows = (options.parts ?? ["background"]).flatMap((part) => {
    const index = contract.guiPaintPartIndex({ part });
    const shape = base.rows.find((row) => row.part === index)?.shape ?? 0;
    return [undefined, "checked", "unchecked"].flatMap((variant) =>
      (variant
        ? ["idle", "hovered", "pressed", "disabled"]
        : [undefined, "idle", "hovered", "pressed", "disabled"]
      ).map((state) => ({
        part: contract.guiPaintPartIndex({
          part,
          ...(state ? { state } : {}),
          ...(variant ? { variant } : {}),
        }),
        paint: true,
        paint_data: [
          state === "hovered" || state === "pressed" ? 1 : 0,
          state === "pressed" ? 1 : 0,
          state === "disabled" ? 1 : 0,
          variant === "checked" ? 1 : 0,
        ],
        color: palette.surface,
        fill_mode: 0,
        opacity: 1,
        corner_cut: [0, 0, 0, 0],
        corner_radius: [0, 0],
        // Box borders cover the shader's rim; arc/stroke widths define their
        // geometry and must survive. Native glow needs no blur or extra pass.
        ...(shape === 0 ? { border_width: 0, corner_accent_width: 0 } : {}),
        glow_color: options.accent ?? palette.primary,
        glow_intensity: 0,
        glow_radius: 0,
        glow_inner_radius: 0,
      })),
    );
  });
  return {
    ...extendGlassLook(
      {
        parts: base.rows,
        em: base.em,
        metrics: base.metrics,
        motion: base.motion,
      },
      [
        ...rows,
        ...glassTextRows(contract, palette),
        ...glassFocusRows(contract, palette),
        ...(options.rows ?? []),
      ],
    ),
    accent: options.accent ?? palette.primary,
    body: options.body ?? [6, 0, 1, 0],
  };
}

export function glassKitTokens(p: GlassPalette): GuiKitTokens {
  return {
    ...glassBaseTokens,
    page: p.background,
    surface: p.surface,
    accent: p.primary,
    text: p.text,
    neutral: p.neutral,
    line: p.secondary,
    amber: p.warning,
    error: p.error,
    rowTint: [p.primary[0], p.primary[1], p.primary[2], 0.04],
    focusGlowIntensity: 0,
    frameGlowReach: 0,
  };
}

/** Optical recipes own the rim and glow. Native rows use opaque palette colours
 * except where the part itself specifies an alpha, such as a slider rail. */
export function glassKitContract<T extends GlassContract>(
  contract: T,
  p: GlassPalette,
  overrides: Partial<GuiKitTokens> = {},
): T & GlassRecipeInputs & Pick<GuiKitRecipeInputs, "tokens" | "looks"> {
  const tokens = { ...glassKitTokens(p), ...overrides };
  const looks = nativeControlLooks(
    contract,
    {
      ...glassBaseTokens,
      accent: glassAlpha(tokens.accent, 1),
      text: glassAlpha(tokens.text, 1),
      surface: glassAlpha(tokens.surface, 1),
      line: glassAlpha(tokens.line, 1),
      neutral: glassAlpha(tokens.neutral, 1),
      amber: glassAlpha(tokens.amber, 1),
      railFill: glassAlpha(tokens.line, glassBaseTokens.railFill[3]),
    },
    {
      switchLabels: false,
      trackCut: 0,
      thumbCut: 0,
      thumbScale: 1.5,
      markerGlow: 0,
      markerRadius: 0,
    },
  );
  return {
    ...contract,
    tokens,
    looks: Object.fromEntries<GuiKitLook>(
      Object.entries(looks).map(([name, look]) => [
        name,
        { ...look, metrics: glassControlMetrics(name) },
      ]),
    ) as GlassKitRecipes["looks"],
  };
}
