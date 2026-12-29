import type { Signal } from "../signals.js";
import {
  KitLayout,
  useGuiKitLayout,
  type GuiKitLayoutProps,
  LAYOUT_LEAF,
} from "./layout.js";

import type { ReactNode } from "react";
import { useEntityId } from "../scope/identity.js";
/**
 * Text leaves of the kit: one line in a tone of the palette at a size of the
 * type scale, one icon glyph, and the check mark. Each is an ordinary entity
 * vertically centred in a row by default; a text's layout box is its line box.
 */
import { PresentationGate, Entity } from "../components.js";
import { Font, Style, Text } from "../gui/components.js";
import { Skin } from "../gui/theme.js";
import { GUI_KIT_ICONS, type GuiKitIcon } from "./icons.js";
import { useGuiKit, type GuiKitTone, type GuiKitTypeSize } from "./kit.js";

/** Design calibration of the kit's Nerd Font icon artwork. */
const ICON_ADVANCE = 0.54;

/** The font size whose glyph ink, which fills the advance, is `width` wide. */
export function glyphSizeForWidth(width: number): number {
  return width / ICON_ADVANCE;
}

interface TextLineFrameProps extends GuiKitLayoutProps {
  /** Nonnegative layer offset applied once at this component root; zero inherits. */
  readonly layer?: number;
  readonly id?: string;
  /** Palette role: accent for titles and labels, text for content, neutral for secondary. */
  readonly tone?: GuiKitTone;
}

export interface TextLineProps extends TextLineFrameProps {
  /** Protect this text in a protected presentation capture. */
  readonly sensitive?: boolean;
  readonly text: string | Signal<string>;
  readonly size?: GuiKitTypeSize;
}

/** One line of text in a tone of the palette at a size of the type scale. */
export function TextLine({
  text,
  sensitive = false,
  size = "body",
  ...props
}: TextLineProps) {
  const kit = useGuiKit();
  return (
    <TextLineFrame {...props}>
      <Text
        text={text}
        sensitive={sensitive}
        source={kit.font}
        font_size={kit.typeSize(size)}
      />
    </TextLineFrame>
  );
}

/** Let live text update independently of the line's entity, layout and color. */
export function TextLineFrame(
  props: TextLineFrameProps & { readonly children: ReactNode },
) {
  const {
    id: providedId,
    layer = 0,
    tone = "text",
    layout,
    children,
  } = useGuiKitLayout(props);
  const id = useEntityId(providedId);
  const kit = useGuiKit();
  const color = kit.color(tone);
  return (
    <Entity id={id}>
      <PresentationGate open />
      <KitLayout kind={LAYOUT_LEAF} align_y={0} {...layout} />
      <Style
        layer={layer}
        red={color[0]}
        green={color[1]}
        blue={color[2]}
        alpha={color[3]}
      />
      {children}
    </Entity>
  );
}

export interface IconProps extends GuiKitLayoutProps {
  /** Nonnegative layer offset applied once at this component root; zero inherits. */
  readonly layer?: number;
  readonly id?: string;
  readonly icon: GuiKitIcon;
  readonly tone?: GuiKitTone;
  /** Font size at the tokens' `em`; the icon size by default. */
  readonly size?: number;
}

/** A named skin icon or a glyph of the shared icon font, in the requested palette tone. */
export function Icon(props: IconProps) {
  const {
    id: providedId,
    layer = 0,
    icon,
    tone = "accent",
    size,
    layout,
  } = useGuiKitLayout(props);
  const id = useEntityId(providedId);
  const kit = useGuiKit();
  const color = kit.color(tone);
  const theme = kit.iconThemes?.[icon];
  const extent = kit.unit(size ?? kit.tokens.icon);
  return (
    <Entity id={id}>
      <PresentationGate open />
      <KitLayout
        kind={LAYOUT_LEAF}
        align_y={0}
        {...(theme && { width: extent, height: extent })}
        {...layout}
      />
      <Style
        layer={layer}
        red={color[0]}
        green={color[1]}
        blue={color[2]}
        alpha={color[3]}
      />
      {theme ? (
        <Skin theme={theme} />
      ) : (
        <Text
          text={GUI_KIT_ICONS[icon]}
          source={kit.iconFont}
          font_size={extent}
        />
      )}
    </Entity>
  );
}

/**
 * Side of the check mark at which its stroke is designed: the checkbox's icon
 * rectangle, half its box.
 */
export const CHECK_MARK = 16;

export interface CheckMarkProps extends GuiKitLayoutProps {
  /** Nonnegative layer offset applied once at this component root; zero inherits. */
  readonly layer?: number;
  readonly id?: string;
  /** Lit on the page, or the surface colour on a lit fill. */
  readonly tone?: "accent" | "surface";
  /** Side at the tokens' `em`; the checkbox's icon size by default. */
  readonly size?: number;
}

/**
 * The language's one check mark, the checkbox's stroke mark, in a square of
 * `size`; its own font size draws the stroke in proportion.
 */
export function CheckMark(props: CheckMarkProps) {
  const {
    id: providedId,
    layer = 0,
    tone = "accent",
    size = CHECK_MARK,
    layout,
  } = useGuiKitLayout(props);
  const id = useEntityId(providedId);
  const kit = useGuiKit();
  return (
    <Entity id={id}>
      <PresentationGate open />
      <Style layer={layer} />
      <KitLayout
        kind={LAYOUT_LEAF}
        width={kit.unit(size)}
        height={kit.unit(size)}
        align_y={0}
        {...layout}
      />
      <Font source={kit.font} font_size={(kit.fontSize * size) / CHECK_MARK} />
      <Skin theme={kit.theme(tone === "accent" ? "checkLit" : "check")} />
    </Entity>
  );
}

/**
 * A completion in 0..1 as a whole percentage, floored so that it reaches
 * 100% only when the task does, but never below the report through rounding:
 * 0.57 reads 57%, though `0.57 * 100` is 56.99999999999999.
 */
export function percentage(fraction: number): string {
  return `${Math.floor(fraction * 100 + 1e-9)}%`;
}
