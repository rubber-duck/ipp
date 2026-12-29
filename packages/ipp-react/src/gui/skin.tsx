import { Animation } from "../animation/declarations.js";
import { createElement, memo, useMemo } from "react";
import { Entity } from "../components.js";
import { Paint } from "./components.js";
import { Metrics, Theme, ThemeMotion } from "./theme.js";
import { themeParts } from "./theme-parts.js";
import type { GuiKitAppearance, GuiKitContract } from "../gui-kit/kit.js";
import type { GuiSkinDefinition } from "./skin-types.js";

export function skinAppearance(
  id: string,
  skin: GuiSkinDefinition,
): GuiKitAppearance {
  const refs = (names: Readonly<Record<string, string>>) =>
    Object.fromEntries(
      Object.entries(names).map(([role, name]) => [
        role,
        `${id}/theme/${name}`,
      ]),
    );
  return {
    tokens: skin.tokens,
    themes: refs(skin.kit),
    notificationAngles: skin.notificationAngles,
    ...(skin.iconThemes && { iconThemes: refs(skin.iconThemes) }),
    ...(skin.themeVariants && {
      themeVariants: Object.fromEntries(
        Object.entries(skin.themeVariants).map(([name, variants]) => [
          `${id}/theme/${name}`,
          variants.map((name) => `${id}/theme/${name}`),
        ]),
      ),
    }),
    controls: refs(skin.controls),
    metrics: Object.fromEntries(
      Object.entries(skin.controls).flatMap(([role, name]) => {
        const metrics = skin.themes[name]?.metrics;
        return metrics ? [[role, metrics]] : [];
      }),
    ),
  };
}

/** Stable entity keys let a skin change without replacing any visible controls. */
export const SkinThemes = memo(function SkinThemes({
  id,
  skin,
  contract,
  assetScope = id,
}: {
  readonly id: string;
  readonly skin: GuiSkinDefinition;
  readonly contract: GuiKitContract;
  readonly assetScope?: string;
}) {
  const encoded = useMemo(
    () =>
      Object.entries(skin.themes).map(([name, theme]) => ({
        name,
        theme,
        parts: themeParts(contract.GuiTheme, theme.rows),
        motion: theme.motion
          ? themeParts(contract.GuiThemeMotion, theme.motion)
          : undefined,
      })),
    [skin, contract],
  );
  return (
    <>
      {encoded.map(({ name, theme, parts, motion }) => (
        <Entity key={name} id={`${id}/theme/${name}`}>
          <Theme em={theme.em} parts={parts} />
          {theme.metrics && <Metrics {...theme.metrics} />}
          {motion && <ThemeMotion parts={motion} />}
          {theme.paint && createElement(Paint, theme.paint(assetScope))}
          {theme.animation && <Animation source={theme.animation} looping />}
        </Entity>
      ))}
    </>
  );
});
