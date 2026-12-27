import type { ReactNode } from "react";
import { CanvasWorld, type CanvasWorldProps } from "../../canvas/world.js";
import { Entity, FlatSurface, Transform } from "../../components.js";
import { useEntityId } from "../../scope/identity.js";

export interface WindowBounds {
  /** Lower left of the plane, in parent World metres, facing +Z. */
  readonly x: number;
  readonly y: number;
  readonly z: number;
  readonly width: number;
  readonly height: number;
  readonly unitsPerMetre: number;
}

export interface WindowSurfaceProps extends WindowBounds {
  readonly id?: string;
  readonly create: CanvasWorldProps["create"];
  readonly children?: ReactNode;
}

/** One planar attachment, independent of whether the window belongs to a stack. */
export function WindowSurface({
  id: providedId,
  x,
  y,
  z,
  width,
  height,
  unitsPerMetre,
  create,
  children,
}: WindowSurfaceProps) {
  const id = useEntityId(providedId);
  return (
    <>
      <Entity id={id}>
        <Transform x={x + width / 2} y={y + height / 2} z={z} />
        <FlatSurface width={width} height={height} />
      </Entity>
      <CanvasWorld
        create={create}
        extent={[width * unitsPerMetre, height * unitsPerMetre]}
        unitsPerMetre={unitsPerMetre}
        presentation={{ anchor: id }}
      >
        {children}
      </CanvasWorld>
    </>
  );
}

export interface WindowStackOptions<T extends { readonly id: string }>
  extends WindowBounds {
  /** Application order, nearest first. The front stays pinned while browsing. */
  readonly windows: readonly T[];
  readonly front: string;
  /** Height in canvas units. One header stays exposed per step. */
  readonly headerHeight: number;
  /** Number of background windows to keep mounted. */
  readonly behind: number;
  readonly position?: number;
  /** Positive spacing into the scene and optional lateral stagger, in metres. */
  readonly depthStep: number;
  readonly sideStep?: number;
}

export interface WindowSlot<T> extends WindowBounds {
  readonly window: T;
  readonly depth: number;
  readonly headerHeight: number;
}

/** Shared by the scene and clients that project their own hit regions. */
export function windowStackLayout<T extends { readonly id: string }>({
  windows,
  front,
  headerHeight,
  behind,
  position = 0,
  depthStep,
  sideStep = 0,
  x,
  y,
  z,
  width,
  height,
  unitsPerMetre,
}: WindowStackOptions<T>) {
  if (
    ![width, height, unitsPerMetre, headerHeight, depthStep].every(
      (n) => Number.isFinite(n) && n > 0,
    ) ||
    ![x, y, z, position, sideStep].every(Number.isFinite) ||
    headerHeight > height * unitsPerMetre ||
    !Number.isSafeInteger(behind) ||
    behind < 0
  )
    throw new RangeError("Invalid window stack geometry");
  const ids = new Set(windows.map((w) => w.id));
  const selected = windows.find((w) => w.id === front);
  if (
    ids.size !== windows.length ||
    ids.has("") ||
    (!selected && windows.length)
  )
    throw new RangeError(
      "Window ids must be unique and include the front window",
    );
  const others = windows.filter((w) => w !== selected);
  const max = behind ? Math.max(0, others.length - behind) : 0;
  // Retain fractional wheel input, snapping only the rendered range.
  const offset = Math.max(0, Math.min(position, max));
  const start = Math.round(offset);
  const visible = selected
    ? [selected, ...others.slice(start, start + behind)]
    : [];
  const slots: WindowSlot<T>[] = visible.map((window, depth) => ({
    window,
    depth,
    width,
    height,
    headerHeight,
    unitsPerMetre,
    x: x + sideStep * depth,
    y: y + (headerHeight * depth) / unitsPerMetre,
    z: z - depthStep * depth,
  }));
  // Back to front. Reverse hit testing stops at the nearest covering plane.
  return { slots: slots.reverse(), position: offset, max };
}

export interface WindowStackProps<T extends { readonly id: string }> {
  readonly id?: string;
  readonly create: CanvasWorldProps["create"];
  readonly slots: readonly WindowSlot<T>[];
  /** Supply a skin provider inside each canvas, as for a standalone surface. */
  readonly children: (slot: WindowSlot<T>) => ReactNode;
}

/** Key by window identity so changing depth never transfers local UI state. */
export function WindowStack<T extends { readonly id: string }>({
  id: providedId,
  slots,
  create,
  children,
}: WindowStackProps<T>) {
  const id = useEntityId(providedId);
  return slots.map((slot) => (
    <WindowSurface
      key={slot.window.id}
      {...slot}
      id={`${id}/${slot.window.id}`}
      create={create}
    >
      {children(slot)}
    </WindowSurface>
  ));
}
