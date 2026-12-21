import type { RowPropertyValue } from "@ipp/client";
import type { GuiKitColor, GuiKitContract, GuiKitTokens } from "./kit.js";

interface NativeControlTokens extends GuiKitTokens {
  readonly selection: GuiKitColor;
  readonly railFill: GuiKitColor;
  readonly checker: number;
  readonly hoverGlowIntensity: number;
  readonly partGlowReach: number;
  readonly hoverInSeconds: number;
  readonly hoverOutSeconds: number;
  readonly releaseSeconds: number;
  readonly fillSeconds: number;
  readonly switchSeconds: number;
  readonly switchEasing: number;
}

interface NativeControlStyle {
  readonly switchLabels: boolean;
  readonly trackCut: number;
  readonly thumbCut: number;
  readonly thumbScale: number;
  readonly markerGlow: number;
  readonly markerRadius: number;
}

type Row = { part: number } & Record<string, RowPropertyValue>;

/** Shared compact geometry and state transitions. Each skin supplies its own
 * palette, timing and contours, with no lookup into a peer skin. */
export function nativeControlLooks(
  contract: Pick<GuiKitContract, "guiPaintPartIndex">,
  t: NativeControlTokens,
  style: NativeControlStyle,
) {
  const key = (part: string, state?: string, variant?: string) =>
    contract.guiPaintPartIndex({
      part,
      ...(state ? { state } : {}),
      ...(variant ? { variant } : {}),
    });
  const {
    accent,
    surface,
    text,
    line,
    neutral,
    amber,
    cut,
    partCut,
    frameGlowReach,
    partGlowReach,
  } = t;
  const states = ["idle", "hovered", "pressed", "disabled"];

  function look(
    parts: Row[],
    moving: string[],
    toggled: string[] = [],
    duration = t.fillSeconds,
    easing = 0,
  ) {
    const motion: Row[] = [];
    for (const part of moving) {
      motion.push(
        { part: key(part), duration: t.hoverOutSeconds, easing: 0 },
        { part: key(part, "hovered"), duration: t.hoverInSeconds, easing: 0 },
        {
          part: key(part, "pressed"),
          duration: 0,
          easing: 0,
          exit: t.releaseSeconds,
        },
        { part: key(part, "disabled"), duration: 0, easing: 0, exit: 0 },
      );
    }
    for (const part of toggled) {
      for (const state of ["idle", "hovered"]) {
        for (const variant of ["checked", "unchecked"]) {
          motion.push({ part: key(part, state, variant), duration, easing });
        }
      }
    }
    return { em: t.em, parts, motion };
  }

  const glow = (
    color: GuiKitColor,
    intensity: number,
    reach: number,
    inner = reach,
  ) => ({
    glow_color: color,
    glow_intensity: intensity,
    glow_radius: reach,
    glow_falloff: t.glowFalloff,
    glow_inner_radius: inner,
  });
  const background = (corner: number, border = neutral) => ({
    part: key("background"),
    color: surface,
    border_width: t.lineWidth,
    border_color: border,
    corner_cut: [corner, 0, corner, 0],
  });
  const focus = (
    corner: number,
    reach = frameGlowReach,
    color = accent,
    inner = reach,
  ) => ({
    part: key("focusRing"),
    color,
    border_width: t.litLineWidth,
    ...glow(color, t.focusGlowIntensity, reach, inner),
    corner_cut: [corner, 0, corner, 0],
  });
  const lit = (
    part: string,
    state: string,
    reach: number,
    color = accent,
    inner = reach,
  ) => ({
    part: key(part, state),
    border_width: t.litLineWidth,
    border_color: color,
    ...glow(color, t.hoverGlowIntensity, reach, inner),
  });
  const labels = (color: GuiKitColor) => [
    { part: key("label"), color },
    { part: key("label", "disabled"), color: neutral },
  ];
  const checked = (highlight: GuiKitColor) =>
    states.map((state) => {
      const color = state === "disabled" ? neutral : highlight;
      return {
        part: key("background", state, "checked"),
        color,
        border_color: color,
      };
    });
  const button = (
    highlight: GuiKitColor,
    label: GuiKitColor,
    border: GuiKitColor,
    corner: number,
  ) =>
    look(
      [
        background(corner, border),
        lit("background", "hovered", frameGlowReach, highlight),
        {
          ...lit("background", "pressed", frameGlowReach, highlight),
          color: highlight,
        },
        { part: key("background", "disabled"), border_color: neutral },
        { part: key("label", "pressed"), color: surface },
        focus(corner, frameGlowReach, highlight),
        ...labels(label),
        ...checked(highlight),
        ...states.map((state) => ({
          part: key("label", state, "checked"),
          color: surface,
        })),
      ],
      ["background", "label", "icon"],
      ["background", "label"],
    );

  const step = (part: "decrement" | "increment") => {
    const mark = part + "Mark";
    const plus = part === "increment";
    return [
      {
        part: key(part),
        color: [accent[0], accent[1], accent[2], 0],
        border_width: t.lineWidth,
        border_color: neutral,
        corner_cut: plus ? [0, 0, cut, 0] : [cut, 0, 0, 0],
      },
      lit(part, "hovered", partGlowReach),
      { ...lit(part, "pressed", partGlowReach), color: accent },
      { part: key(part, "disabled"), border_color: neutral },
      {
        part: key(mark),
        color: text,
        border_width: 2,
        shape: 1,
        stroke_a: [0, 0.5, 1, 0.5],
        stroke_b: plus ? [0.5, 0, 0.5, 1] : [0, 0, 0, 0],
      },
      { part: key(mark, "pressed"), color: surface },
      { part: key(mark, "disabled"), color: neutral },
    ];
  };
  const rail = {
    color: t.railFill,
    border_width: t.lineWidth,
    border_color: line,
  };
  const scrollBar = (axis: "X" | "Y") => {
    const thumb = "scrollThumb" + axis;
    return [
      {
        part: key("scrollTrack" + axis),
        ...rail,
        corner_cut: [partCut, partCut, partCut, partCut],
      },
      { part: key(thumb), color: accent, corner_cut: [partCut, 0, partCut, 0] },
      lit(thumb, "hovered", partGlowReach),
      lit(thumb, "pressed", partGlowReach),
      { part: key(thumb, "disabled"), opacity: 0 },
    ];
  };
  const checker = {
    border_width: t.lineWidth,
    border_color: line,
    checker_size: t.checker,
    checker_color0: [0.60382736, 0.60382736, 0.60382736, 1],
    checker_color1: [0.31854677, 0.31854677, 0.31854677, 1],
  };
  const marker = {
    color: [0, 0, 0, 0],
    border_width: t.litLineWidth,
    border_color: text,
    glow_color: surface,
    glow_intensity: style.markerGlow,
    glow_radius: style.markerRadius,
    glow_falloff: 1,
    glow_inner_radius: 0,
  };

  return {
    button: button(accent, accent, neutral, cut),
    checkbox: look(
      [
        background(partCut),
        lit("background", "hovered", frameGlowReach),
        { ...lit("background", "pressed", frameGlowReach), color: accent },
        ...checked(accent),
        {
          part: key("icon"),
          color: surface,
          border_width: 4,
          shape: 1,
          stroke_a: [0.0324, 0.5265, 0.4067, 0.9008],
          stroke_b: [0.2403, 0.9008, 0.9682, 0.1729],
        },
        focus(partCut),
        ...labels(text),
      ],
      ["background", "label"],
      ["background"],
    ),
    slider: look(
      [
        { part: key("background"), ...rail },
        { part: key("fill"), color: accent },
        { part: key("fill", "disabled"), color: neutral },
        {
          part: key("icon"),
          color: surface,
          border_width: t.lineWidth,
          border_color: accent,
          corner_cut: [partCut, 0, partCut, 0],
        },
        lit("icon", "hovered", partGlowReach),
        { ...lit("icon", "pressed", partGlowReach), color: accent },
        { part: key("icon", "disabled"), border_color: neutral },
        focus(partCut, partGlowReach),
      ],
      ["background", "fill", "icon", "label"],
    ),
    dial: look(
      [
        background(cut),
        lit("background", "hovered", frameGlowReach),
        lit("background", "pressed", frameGlowReach),
        { part: key("background", "disabled"), border_color: neutral },
        focus(cut),
        {
          part: key("ticks"),
          color: line,
          border_width: 4,
          shape: 2,
          arc_dashes: [13.333333, 0.08841941],
        },
        {
          part: key("track"),
          color: line,
          border_width: t.lineWidth,
          shape: 2,
        },
        { part: key("fill"), color: accent, border_width: 4, shape: 2 },
        { part: key("fill", "disabled"), color: neutral },
        {
          part: key("icon"),
          color: accent,
          border_width: 2,
          shape: 1,
          stroke_a: [0.5, 0.3, 0.5, 0],
        },
        {
          part: key("icon", "pressed"),
          ...glow(accent, t.hoverGlowIntensity, partGlowReach),
        },
        { part: key("icon", "disabled"), color: neutral },
      ],
      ["background", "fill", "icon"],
    ),
    textInput: look(
      [
        background(cut),
        lit("background", "hovered", frameGlowReach),
        { part: key("caret"), color: accent },
        { part: key("selection"), color: t.selection },
        focus(cut),
        ...labels(text),
        ...step("decrement"),
        ...step("increment"),
      ],
      [
        "background",
        "label",
        "decrement",
        "increment",
        "decrementMark",
        "incrementMark",
      ],
    ),
    scroll: look(
      [background(cut), ...scrollBar("X"), ...scrollBar("Y")],
      ["background"],
    ),
    color: look(
      [
        { part: key("background"), color: [0, 0, 0, 0] },
        { part: key("track"), ...checker },
        lit("track", "hovered", frameGlowReach, accent, 0),
        lit("track", "pressed", frameGlowReach, accent, 0),
        { part: key("track", "disabled"), opacity: 0.4 },
        { part: key("fill"), ...checker },
        { part: key("marker"), ...marker, corner_radius: [6, 6] },
        { part: key("icon"), ...marker, corner_cut: [partCut, 0, partCut, 0] },
        focus(0, frameGlowReach, accent, 0),
        { part: key("marker", "disabled"), border_color: neutral },
        { part: key("icon", "disabled"), border_color: neutral },
      ],
      ["track"],
    ),
    switch: look(
      [
        ...(style.switchLabels ? labels(text) : []),
        background(style.trackCut),
        lit("background", "hovered", frameGlowReach),
        lit("background", "pressed", frameGlowReach),
        {
          part: key("icon"),
          color: accent,
          scale: [style.thumbScale, style.thumbScale],
          align_x: 1,
          border_width: 0,
          corner_cut: [style.thumbCut, 0, style.thumbCut, 0],
          shape: 0,
        },
        { part: key("icon", "disabled", "checked"), color: neutral },
        focus(style.trackCut),
        ...states.map((state) => ({
          part: key("background", state, "checked"),
          color: surface,
          border_color:
            state === "hovered" || state === "pressed" ? accent : neutral,
        })),
        ...states.map((state) => ({
          part: key("icon", state, "unchecked"),
          color: state === "pressed" ? accent : neutral,
          align_x: -1,
        })),
      ],
      ["icon"],
      ["icon"],
      t.switchSeconds,
      t.switchEasing,
    ),
    amber: button(amber, amber, amber, cut),
    secondary: button(accent, text, neutral, partCut),
    secondaryAmber: button(amber, text, amber, partCut),
    docked: button(accent, text, neutral, 0),
  };
}
