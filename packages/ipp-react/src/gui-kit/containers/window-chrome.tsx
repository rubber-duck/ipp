import { useRef, type ReactNode } from "react";
import { Children, Entity, PresentationGate } from "../../components.js";
import {
  Behavior,
  Box,
  InputTarget,
  Layout,
  Style,
} from "../../gui/components.js";
import { useTargetInput } from "../../gui/target-input.js";
import { useEntityId } from "../../scope/identity.js";
import { useGuiKit, type GuiKitTone } from "../kit.js";
import { LAYOUT_COLUMN, LAYOUT_ROW, LAYOUT_LEAF } from "../layout.js";
import { TextLine } from "../text.js";

export interface WindowStatus {
  readonly label: string;
  readonly tone?: GuiKitTone;
}

export interface WindowHeaderProps {
  readonly id?: string;
  readonly title: string;
  readonly status?: WindowStatus;
  readonly width: number;
  readonly height: number;
  readonly layer?: number;
  readonly onPick?: () => void;
  /** Relative header rows. Pass the accumulated position to windowStackLayout. */
  readonly onScroll?: (delta: number) => void;
}

/** Omit both callbacks for clients that route projected input themselves. */
function HeaderTarget({ width, height, onPick, onScroll }: WindowHeaderProps) {
  const held = useRef<{
    pointer: bigint;
    x: number;
    y: number;
    dragged: boolean;
  } | null>(null);
  const clear = () => {
    held.current = null;
  };
  const ref = useTargetInput((input) => {
    if (input.kind === "wheel") onScroll?.(input.delta[1] / height);
    if (input.kind === "key" && input.pressed) {
      if (input.key === "ArrowDown") onScroll?.(1);
      if (input.key === "ArrowUp") onScroll?.(-1);
      if (!input.repeat && (input.key === "Enter" || input.key === " "))
        onPick?.();
    }
    if (input.kind !== "pointer") return;
    const [x, y] = input.point;
    if (input.phase === "down" && input.button === "primary" && !held.current) {
      held.current = { pointer: input.pointer, x, y, dragged: false };
      return;
    }
    const drag = held.current;
    if (!drag || drag.pointer !== input.pointer) return;
    if (input.phase === "cancel") return clear();
    drag.dragged ||= Math.hypot(x - drag.x, y - drag.y) > height * 0.12;
    if (drag.dragged) {
      onScroll?.((drag.y - y) / height);
      drag.y = y;
    }
    if (input.phase === "up") {
      clear();
      if (!drag.dragged && x >= 0 && x < width && y >= 0 && y < height)
        onPick?.();
    }
  }, clear);
  return <InputTarget ref={ref} />;
}

/** The same strip is used at every depth. Clip the title before the status. */
export function WindowHeader(props: WindowHeaderProps) {
  const { id: providedId, title, status, width, height, layer = 0 } = props;
  const id = useEntityId(providedId);
  const kit = useGuiKit();
  const tone = status?.tone ?? "neutral";
  const [red, green, blue, alpha] = kit.color(tone);
  const dot = kit.fontSize * 0.46;
  const inset = Math.min(width / 12, kit.fontSize);
  return (
    <Entity id={id}>
      <PresentationGate open />
      <Style layer={layer} />
      <Layout
        kind={LAYOUT_ROW}
        width={width}
        height={height}
        gap={inset * 0.75}
        padding_left={inset}
        padding_right={inset}
        clip
      />
      <Behavior semantic_label={status ? `${title}, ${status.label}` : title} />
      {(props.onPick || props.onScroll) && <HeaderTarget {...props} />}
      <Children>
        {status && (
          <Entity id={`${id}/dot`}>
            <Layout kind={LAYOUT_LEAF} width={dot} height={dot} align_y={0} />
            <Style red={red} green={green} blue={blue} alpha={alpha} />
            <Box
              width={dot}
              height={dot}
              radius_x={dot / 2}
              radius_y={dot / 2}
            />
          </Entity>
        )}
        <TextLine id={`${id}/title`} text={title} flex={1} clip />
        {status && (
          <TextLine
            id={`${id}/status`}
            text={status.label}
            tone={tone}
            size="small"
            fitWidth
            maxWidth={width * 0.42}
            clip
          />
        )}
      </Children>
    </Entity>
  );
}

export interface WindowSidebarProps {
  readonly id?: string;
  readonly children?: ReactNode;
  /** Place the same actions horizontally beneath the header on narrow panels. */
  readonly horizontal?: boolean;
  readonly top: number;
  readonly width: number;
  readonly height: number;
  readonly layer?: number;
}

/** A window-local action rail. Child controls own their semantics and appearance. */
export function WindowSidebar({
  id: providedId,
  children,
  horizontal = false,
  top,
  width,
  height,
  layer = 0,
}: WindowSidebarProps) {
  const id = useEntityId(providedId);
  return (
    <Entity id={id}>
      <PresentationGate open />
      <Style y={top} layer={layer} />
      <Layout
        kind={horizontal ? LAYOUT_ROW : LAYOUT_COLUMN}
        width={width}
        height={height}
        clip
      />
      <Children>{children}</Children>
    </Entity>
  );
}
