/** Static world components; contract resolution belongs to the receiving root. */
import type { Signal } from "./signals.js";
import { createElement } from "react";
import type { DynamicPropertyInput } from "@ipp/client";
import type { AssetReference, AssetFieldWrite } from "./assets/declarations.js";
import type { ReactNode } from "react";
import type { FieldWrite } from "@ipp/client";
import { guiComponentContract } from "./gui/fields.js";
import { useEntityId } from "./scope/identity.js";
import { plotComponentContract } from "./plots/fields.js";

import { physicsComponentContract } from "./physics/fields.js";

export const ENTITY_HOST_TYPE = "ipp-entity";
export const CHILDREN_HOST_TYPE = "ipp-children";
export const ENTITY_LINK_HOST_TYPE = "ipp-entity-link";
/** One static authoring manifest drives prop types and host-to-contract lookup. */
export const componentContract = {
  ...plotComponentContract,
  ...physicsComponentContract,
  ...guiComponentContract,
  BufferDataSourceBinding: {
    host: "ipp-buffer-data-source-binding",
    fields: { source: "string", interpolation_key: "number" },
  },
  StreamingDataSourceBinding: {
    host: "ipp-streaming-data-source-binding",
    fields: {
      source: "string",
      windows: "bytes",
      interpolation_key: "number",
    },
  },
  FlatSurface: {
    host: "ipp-flat-surface",
    fields: { width: "number", height: "number", layer_spacing: "number" },
  },
  CylinderSurface: {
    host: "ipp-cylinder-surface",
    fields: {
      width: "number",
      height: "number",
      curvature: "number",
      layer_spacing: "number",
    },
  },
  SphereSurface: {
    host: "ipp-sphere-surface",
    fields: {
      width: "number",
      height: "number",
      curvature: "number",
      layer_spacing: "number",
    },
  },
  SurfaceCache: {
    host: "ipp-surface-cache",
    fields: {
      direct_distance: "number",
      resolution_scale: "number",
      allocation_priority: "number",
      max_refresh_hz: "number",
      max_texture_size: "number",
      force_cache: "boolean",
    },
  },
  ParticleEmitter: {
    host: "ipp-particle-emitter",
    fields: {
      enabled: "boolean",
      seed: "number",
      restart: "number",
      capacity: "number",
      rate: "number",
      duration: "number",
      delay: "number",
      burst: "number",
      space: "number",
      shape: "number",
      source: "string",
      variant: "number",
      extent_x: "number",
      extent_y: "number",
      extent_z: "number",
      lifetime: "number",
      lifetime_random: "number",
      speed: "number",
      speed_random: "number",
      spread: "number",
      size: "number",
      size_random: "number",
      rotation_random: "number",
      spin: "number",
      acceleration_x: "number",
      acceleration_y: "number",
      acceleration_z: "number",
      drag: "number",
    },
  },
  ParticlePlayback: {
    host: "ipp-particle-playback",
    fields: { source: "string", variant: "number", time: "number" },
  },
  ParticleSprite: {
    host: "ipp-particle-sprite",
    fields: {
      source: "string",
      variant: "number",
      r: "number",
      g: "number",
      b: "number",
      opacity: "number",
      end_opacity: "number",
      end_size: "number",
      blend: "number",
      alignment: "number",
    },
  },
  ParticleMesh: {
    host: "ipp-particle-mesh",
    fields: { source: "string", variant: "number" },
  },

  PresentationGate: {
    host: "ipp-presentation-gate",
    fields: { open: "boolean" },
  },
  ParentJoint: {
    host: "ipp-parent-joint",
    fields: { ordinal: "number" },
  },
  LookAt: {
    host: "ipp-look-at",
    fields: {
      target: "bigint",
      enabled: "boolean",
      has_point: "boolean",
      point_x: "number",
      point_y: "number",
      point_z: "number",
    },
  },
  Scalar: { host: "ipp-scalar", fields: { value: "number" } },
  Transform: {
    host: "ipp-transform",
    fields: {
      x: "number",
      y: "number",
      z: "number",
      qx: "number",
      qy: "number",
      qz: "number",
      qw: "number",
      sx: "number",
      sy: "number",
      sz: "number",
    },
  },
  UnlitMaterial: {
    host: "ipp-unlit-material",
    fields: { r: "number", g: "number", b: "number" },
  },
  CustomMaterial: {
    host: "ipp-custom-material",
    fields: {
      source: "string",
      variant: "number",
      alpha_mode: "number",
      alpha_cutoff: "number",
      receives_light: "boolean",
      receives_shadows: "boolean",
      casts_shadows: "boolean",
      conservative_bounds: "boolean",
      reflect_planar: "boolean",
      reflection_y: "number",
    },
  },
  PbrMaterial: {
    host: "ipp-pbr-material",
    fields: {
      r: "number",
      g: "number",
      b: "number",
      metallic: "number",
      roughness: "number",
      cast_shadows: "boolean",
      receive_shadows: "boolean",
    },
  },
  Light: {
    host: "ipp-light",
    fields: {
      kind: "number",
      r: "number",
      g: "number",
      b: "number",
      intensity: "number",
      range: "number",
      inner_cone: "number",
      outer_cone: "number",
      cast_shadows: "boolean",
      shadow_near: "number",
      shadow_bias: "number",
      shadow_radius: "number",
    },
  },
  Skeleton: {
    host: "ipp-skeleton",
    fields: {
      source: "string",
      variant: "number",
      pose_source: "string",
      pose_variant: "number",
    },
  },
  Skin: {
    host: "ipp-skin-binding",
    fields: { source: "string", variant: "number", skeleton: "entity" },
  },
  MeshInstance: {
    host: "ipp-mesh-instance",
    fields: { source: "string", variant: "number" },
  },
  MeshPose: {
    host: "ipp-mesh-pose",
    fields: { source: "string", variant: "number", weight: "number" },
  },
  UnlitTexture: {
    host: "ipp-unlit-texture",
    fields: { source: "string", variant: "number" },
  },
  Camera: {
    host: "ipp-camera",
    fields: {
      projection: "number",
      fov_y: "number",
      near: "number",
      far: "number",
      ortho_height: "number",
      focus_distance: "number",
      bloom: "number",
      reflections: "number",
    },
  },
  BoundingGeometry: {
    host: "ipp-bounding-geometry",
    fields: {
      geometry: "bytes",
      source: "string",
      variant: "number",
      skeleton: "bigint",
      is_rendered: "boolean",
      outline: "boolean",
      stroke: "number",
      has_color_override: "boolean",
      r: "number",
      g: "number",
      b: "number",
    },
  },
  PickingGeometry: {
    host: "ipp-picking-geometry",
    fields: {
      geometry: "bytes",
      source: "string",
      variant: "number",
      skeleton: "bigint",
      is_rendered: "boolean",
      outline: "boolean",
      stroke: "number",
      has_color_override: "boolean",
      r: "number",
      g: "number",
      b: "number",
    },
  },
} as const;

export type ComponentName = keyof typeof componentContract;
export type ReactWorldComponentType =
  (typeof componentContract)[ComponentName]["host"];
export const componentNames = Object.fromEntries(
  Object.entries(componentContract).map(([name, definition]) => [
    definition.host,
    name,
  ]),
) as Readonly<Record<ReactWorldComponentType, ComponentName>>;

type Primitive<T> = T extends "number"
  ? number
  : T extends "boolean"
    ? boolean
    : T extends "bigint"
      ? bigint
      : T extends "string"
        ? string
        : T extends "bytes"
          ? Uint8Array<ArrayBuffer>
          : T extends "entity"
            ? string | bigint
            : never;
export type ComponentFields<Name extends ComponentName> = {
  [Field in keyof (typeof componentContract)[Name]["fields"]]?:
    | (Field extends "source"
        ? string | AssetReference
        : Primitive<(typeof componentContract)[Name]["fields"][Field]>)
    | undefined;
};

/** Only direct scalar fields can bypass React. Keep derived props and references literal. */
export const reactiveComponents = [
  "Scalar",
  "Transform",
  "Camera",
  "UnlitMaterial",
  "PbrMaterial",
  "Light",
  "CanvasText",
  "CanvasStyle",
  "CanvasBox",
  "GuiMeter",
] as const satisfies readonly ComponentName[];

type ReactiveValue<V> =
  | V
  | (NonNullable<V> extends string | number | boolean
      ? Signal<NonNullable<V>>
      : never);
export type ReactiveFields<Name extends (typeof reactiveComponents)[number]> = {
  [K in keyof ComponentFields<Name>]?: K extends "source"
    ? ComponentFields<Name>[K]
    : ReactiveValue<ComponentFields<Name>[K]>;
};

export type EntityProps = {
  children?: ReactNode;
} & import("./gui/callbacks.js").GuiActionListeners &
  (
    | { id?: string | undefined; bindTo?: never }
    | { id?: never; bindTo: string }
  );

export interface ComponentProps {
  children?: ReactNode;
  fields?: readonly (FieldWrite | AssetFieldWrite)[] | undefined;
}

export type FlatSurfaceProps = ComponentProps & ComponentFields<"FlatSurface">;

export function FlatSurface(props: FlatSurfaceProps) {
  return createElement(componentContract.FlatSurface.host, props);
}

/** Canonical cylindrical segment fields; use the shared client helpers for radius/angle authoring. */
export type CylinderSurfaceProps = ComponentProps &
  ComponentFields<"CylinderSurface">;

export function CylinderSurface(props: CylinderSurfaceProps) {
  return createElement(componentContract.CylinderSurface.host, props);
}

/** Canonical centred-equidistant spherical chart fields, independent of latitude/longitude. */
export type SphereSurfaceProps = ComponentProps &
  ComponentFields<"SphereSurface">;

export function SphereSurface(props: SphereSurfaceProps) {
  return createElement(componentContract.SphereSurface.host, props);
}

/**
 * Opt the Surface on the same entity into optional distant image caching.
 *
 * FlatSurface can present directly; curved providers require content images
 * even without this component. The policy reduces distant image quality and
 * refresh frequency. Nearby Surfaces and GUI content with focus, hover, press
 * or capture use current presentation; curved providers retain required images.
 * World, input and animation updates are never throttled.
 * Omitted props use the runtime defaults; the runtime rejects values outside
 * the documented ranges without changing other state. Only these authored
 * values persist in World snapshots; cached images and schedules do not.
 */
export type SurfaceCacheProps = ComponentProps & {
  /**
   * Camera-to-Surface distance in metres below which current full-quality
   * presentation is selected. Farther distances select bands that halve the
   * refresh rate each time the distance doubles. `0` caches at every
   * distance. Finite and non-negative.
   */
  direct_distance?: number | undefined;
  /** Multiplier of projected device-pixel demand, independent of Canvas layout. */
  resolution_scale?: number | undefined;
  /** Positive finite screen-coverage multiplier for image allocation; defaults to 1. */
  allocation_priority?: number | undefined;
  /**
   * Maximum content refresh rate in hertz in the nearest cached band;
   * positive. Pending content changes wait for the next refresh.
   */
  max_refresh_hz?: number | undefined;
  /** Per-image dimension cap in pixels; 0 uses renderer/device limits. */
  max_texture_size?: number | undefined;
  /** Keep animated paint cached; distance, interaction and safety still apply. */
  force_cache?: boolean | undefined;
};

export function SurfaceCache(props: SurfaceCacheProps) {
  return createElement(componentContract.SurfaceCache.host, props);
}

export interface ChildrenProps {
  children?: ReactNode;
}

export interface EntityLinkProps {
  parent: string | bigint | null;
  before?: string | bigint | null;
}

export type ParentJointProps = ComponentProps & ComponentFields<"ParentJoint">;
export type LookAtProps = ComponentProps & ComponentFields<"LookAt">;

export type ScalarProps = ComponentProps & ReactiveFields<"Scalar">;

export type TransformProps = ComponentProps &
  ReactiveFields<"Transform"> & {
    position?: readonly [number, number, number];
    rotation?: readonly [number, number, number];
    quaternion?: readonly [number, number, number, number];
    scale?: number | readonly [number, number, number];
    /** Euler angles in radians, intrinsic XYZ order. Cannot be mixed with q props. */
    rx?: number | undefined;
    ry?: number | undefined;
    rz?: number | undefined;
  };

export type UnlitMaterialProps = ComponentProps &
  ReactiveFields<"UnlitMaterial">;
export type MeshInstanceProps = ComponentProps &
  ComponentFields<"MeshInstance">;
export type SkeletonProps = ComponentProps & ComponentFields<"Skeleton">;
export type SkinBindingProps = ComponentProps & ComponentFields<"Skin">;
export type MeshPoseProps = ComponentProps & ComponentFields<"MeshPose">;
export type UnlitTextureProps = ComponentProps &
  ComponentFields<"UnlitTexture">;
export type CameraProps = ComponentProps & ReactiveFields<"Camera">;
export type BoundingGeometryProps = ComponentProps &
  Omit<
    ComponentFields<"BoundingGeometry">,
    "has_color_override" | "r" | "g" | "b"
  > & {
    /** Uniform linear RGB; omission follows the global geometry color. */
    color?: readonly [number, number, number] | undefined;
  };
export type PickingGeometryProps = BoundingGeometryProps;

export function Entity(props: EntityProps) {
  const id = useEntityId(props.id);
  return createElement(ENTITY_HOST_TYPE, {
    ...props,
    ...(props.bindTo === undefined ? { id } : {}),
  });
}

/** Declare ordered, non-owning links to the enclosing Entity. */
export function Children(props: ChildrenProps) {
  return createElement(CHILDREN_HOST_TYPE, props);
}

export function EntityLink(props: EntityLinkProps) {
  return createElement(ENTITY_LINK_HOST_TYPE, props);
}

export function ParentJoint(props: ParentJointProps) {
  return createElement(componentContract.ParentJoint.host, props);
}

export function LookAt(props: LookAtProps) {
  return createElement(componentContract.LookAt.host, props);
}

export function Scalar(props: ScalarProps) {
  return createElement(componentContract.Scalar.host, props);
}

export function Transform(props: TransformProps) {
  const { position, rotation, quaternion, scale, ...scalar } = props;
  const groups = [
    [position, [scalar.x, scalar.y, scalar.z], "position"],
    [rotation, [scalar.rx, scalar.ry, scalar.rz], "rotation"],
    [quaternion, [scalar.qx, scalar.qy, scalar.qz, scalar.qw], "quaternion"],
    [scale, [scalar.sx, scalar.sy, scalar.sz], "scale"],
  ] as const;
  for (const [tuple, values, name] of groups) {
    if (tuple !== undefined && values.some((value) => value !== undefined))
      throw new Error(`Transform cannot mix ${name} with its scalar fields`);
    if (
      tuple !== undefined &&
      ((typeof tuple !== "number" &&
        tuple.length !== (name === "quaternion" ? 4 : 3)) ||
        !(typeof tuple === "number" ? [tuple] : tuple).every(Number.isFinite))
    )
      throw new RangeError(`Transform ${name} must contain finite numbers`);
  }
  const expanded = {
    ...scalar,
    ...(position ? { x: position[0], y: position[1], z: position[2] } : {}),
    ...(rotation ? { rx: rotation[0], ry: rotation[1], rz: rotation[2] } : {}),
    ...(quaternion
      ? {
          qx: quaternion[0],
          qy: quaternion[1],
          qz: quaternion[2],
          qw: quaternion[3],
        }
      : {}),
    ...(scale === undefined
      ? {}
      : typeof scale === "number"
        ? { sx: scale, sy: scale, sz: scale }
        : { sx: scale[0], sy: scale[1], sz: scale[2] }),
  };
  const { rx, ry, rz, ...fields } = expanded;
  if (rx === undefined && ry === undefined && rz === undefined) {
    return createElement(componentContract.Transform.host, fields);
  }
  if (
    [fields.qx, fields.qy, fields.qz, fields.qw].some((q) => q !== undefined)
  ) {
    throw new Error("Transform cannot mix rx/ry/rz with qx/qy/qz/qw");
  }
  if ([rx, ry, rz].some((r) => r !== undefined && !Number.isFinite(r))) {
    throw new RangeError("Transform Euler angles must be finite radians");
  }

  const x = (rx ?? 0) / 2;
  const y = (ry ?? 0) / 2;
  const z = (rz ?? 0) / 2;
  const cx = Math.cos(x);
  const sx = Math.sin(x);
  const cy = Math.cos(y);
  const sy = Math.sin(y);
  const cz = Math.cos(z);
  const sz = Math.sin(z);

  // Intrinsic XYZ: qX * qY * qZ. Euler input supplies the whole rotation.
  return createElement(componentContract.Transform.host, {
    ...fields,
    qx: sx * cy * cz + cx * sy * sz,
    qy: cx * sy * cz - sx * cy * sz,
    qz: cx * cy * sz + sx * sy * cz,
    qw: cx * cy * cz - sx * sy * sz,
  });
}

export function UnlitMaterial(props: UnlitMaterialProps) {
  return createElement(componentContract.UnlitMaterial.host, props);
}

export function Skeleton(props: SkeletonProps) {
  return createElement(componentContract.Skeleton.host, props);
}

export function SkinBinding(props: SkinBindingProps) {
  return createElement(componentContract.Skin.host, props);
}

export function MeshInstance(props: MeshInstanceProps) {
  return createElement(componentContract.MeshInstance.host, props);
}

/** Interpolate an ordinary base MeshInstance toward a corresponding mesh asset. */
export function MeshPose(props: MeshPoseProps) {
  return createElement(componentContract.MeshPose.host, props);
}

export function UnlitTexture(props: UnlitTextureProps) {
  return createElement(componentContract.UnlitTexture.host, props);
}

export function Camera(props: CameraProps) {
  return createElement(componentContract.Camera.host, props);
}

export function BoundingGeometry(props: BoundingGeometryProps) {
  return geometryElement(componentContract.BoundingGeometry.host, props);
}

export function PickingGeometry(props: PickingGeometryProps) {
  return geometryElement(componentContract.PickingGeometry.host, props);
}

function geometryElement(
  host: string,
  { color, ...props }: BoundingGeometryProps,
) {
  return createElement(host, {
    ...props,
    has_color_override: color === undefined ? undefined : true,
    r: color?.[0],
    g: color?.[1],
    b: color?.[2],
  });
}

export type PbrMaterialProps = ComponentProps & ReactiveFields<"PbrMaterial">;
export type LightProps = ComponentProps & ReactiveFields<"Light">;

export function PbrMaterial(props: PbrMaterialProps) {
  return createElement(componentContract.PbrMaterial.host, props);
}

export function Light(props: LightProps) {
  return createElement(componentContract.Light.host, props);
}

/** Backend-specific immutable shader source with independently editable named parameters. */
export type CustomMaterialProps = ComponentProps &
  ComponentFields<"CustomMaterial"> & {
    children?: ReactNode;
    /** Unknown props are named dynamic values; fixed fields keep their normal meaning. */
    [name: string]: DynamicPropertyInput | ReactNode | AssetReference;
  };

export function CustomMaterial(props: CustomMaterialProps) {
  return createElement(componentContract.CustomMaterial.host, props);
}

export type ParticleEmitterProps = ComponentProps &
  ComponentFields<"ParticleEmitter">;

export function ParticleEmitter(props: ParticleEmitterProps) {
  return createElement(componentContract.ParticleEmitter.host, props);
}

export type ParticlePlaybackProps = ComponentProps &
  ComponentFields<"ParticlePlayback">;

export function ParticlePlayback(props: ParticlePlaybackProps) {
  return createElement(componentContract.ParticlePlayback.host, props);
}

export type ParticleSpriteProps = ComponentProps &
  ComponentFields<"ParticleSprite">;

export function ParticleSprite(props: ParticleSpriteProps) {
  return createElement(componentContract.ParticleSprite.host, props);
}

export type ParticleMeshProps = ComponentProps &
  ComponentFields<"ParticleMesh">;

export function ParticleMesh(props: ParticleMeshProps) {
  return createElement(componentContract.ParticleMesh.host, props);
}

export type PresentationGateProps = ComponentProps &
  ComponentFields<"PresentationGate">;

/** Keep native entities live while explicitly admitting or withholding presentation. */
export function PresentationGate(props: PresentationGateProps) {
  return createElement(componentContract.PresentationGate.host, props);
}
