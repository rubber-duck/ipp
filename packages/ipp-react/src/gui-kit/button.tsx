import { VariantSkin } from "./variant-skin.js";
import { useEntityId } from "../scope/identity.js";
import { GuiSkinContext } from "../gui/skin-context.js";
import { useContext, useState, type ReactNode } from "react";
import { PresentationGate, Children, Entity } from "../components.js";
import {
  Button as NativeButton,
  type ButtonProps as NativeButtonProps,
} from "../gui/controls.js";
import { Behavior, Font, Layout, Style } from "../gui/components.js";
import { useGuiKit } from "./kit.js";
import {
  LAYOUT_LEAF,
  useLayoutFields,
  type GuiKitLayoutProps,
} from "./layout.js";

/** A complete entity-owning button; native Button remains a component declaration. */
export interface ButtonProps
  extends Omit<NativeButtonProps, "children" | "fields">,
    GuiKitLayoutProps {
  readonly id?: string;
  readonly disabled?: boolean;
  readonly layer?: number;
  readonly semanticLabel?: string;
  readonly variant?: "primary" | "secondary" | "destructive";
  readonly children?: ReactNode;
}

export function Button({
  id: providedId,
  disabled = false,
  layer = 0,
  semanticLabel,
  variant = "primary",
  children,
  label,
  selected = false,
  layout,
  width,
  height,
  minWidth,
  minHeight,
  maxWidth,
  maxHeight,
  flex,
  fitWidth,
  fitHeight,
  alignX,
  alignY,
  padding,
  margin,
  clip,
  ...control
}: ButtonProps) {
  const id = useEntityId(providedId);
  const kit = useGuiKit();
  const [nativeSelection, observeSelection] = useState(selected);
  const text =
    label ??
    (typeof children === "string" || typeof children === "number"
      ? String(children)
      : "");
  const custom =
    children !== undefined &&
    typeof children !== "string" &&
    typeof children !== "number";
  const role =
    variant === "primary"
      ? "button"
      : variant === "secondary"
        ? "secondary"
        : "amber";
  const theme = role === "button" ? kit.controlTheme(role) : kit.theme(role);
  // A variant follows the native selection, including changes made while
  // another skin is visible. Keep one subscription across the retained set.
  const retained = useContext(GuiSkinContext)?.retainedSkins;
  const observeVariant =
    (theme && kit.themeVariants?.[theme]) ||
    retained?.some(
      (skin) =>
        skin.themeVariants?.[
          role === "button" ? skin.controls.button : skin.kit[role]
        ],
    );
  const fields = useLayoutFields(
    {
      layout,
      width,
      height,
      minWidth,
      minHeight,
      maxWidth,
      maxHeight,
      flex,
      fitWidth,
      fitHeight,
      alignX,
      alignY,
      padding,
      margin,
      clip,
    },
    {
      fit_width: true,
      padding_left: kit.unit(kit.tokens.inset),
      padding_right: kit.unit(kit.tokens.inset),
      height: kit.unit(kit.tokens.controlHeight),
    },
  );
  return (
    <Entity id={id}>
      <PresentationGate open />
      <Layout kind={LAYOUT_LEAF} {...fields} />
      <Style layer={layer} />
      <Font source={kit.font} font_size={kit.fontSize} />
      <Behavior enabled={!disabled} semantic_label={semanticLabel ?? text} />
      {theme && control.skin !== false && (
        <VariantSkin theme={theme} selected={nativeSelection} />
      )}
      <NativeButton
        {...control}
        {...(observeVariant && {
          onSelectedChange: (event) => {
            observeSelection(event.value);
            control.onSelectedChange?.(event);
          },
        })}
        selected={selected}
        label={text}
      />
      {custom && <Children>{children}</Children>}
    </Entity>
  );
}
