export {
  AttachedWorld,
  AttachedWorldCleanupError,
} from "./composition/attached-world.js";
export type {
  AttachedWorldProps,
  AttachedWorldChild,
  AttachedWorldAttachment,
  AttachedWorldHandle,
  AttachedWorldCleanupJournal,
  AttachedWorldCleanupRecovery,
  ReactCompositionHost,
} from "./composition/attached-world.js";

export { signal, useSignal, useSignalValue, type Signal } from "./signals.js";

export { CanvasWorld } from "./canvas/world.js";
export type {
  CanvasWorldHandle,
  CanvasWorldPresentation,
  CanvasWorldProps,
} from "./canvas/world.js";

export { ReactWorldBatchRejectedError } from "./reconciler/acknowledgement.js";
export { ReactWorldDuplicateEntityError } from "./reconciler/description.js";
export type { ReactWorldRootOptions } from "./reconciler/commits.js";
export type { ReactWorldClient } from "./reconciler/world-client.js";
export type {
  EntityProps,
  ChildrenProps,
  EntityLinkProps,
  ParentJointProps,
  LookAtProps,
  ScalarProps,
  TransformProps,
  UnlitMaterialProps,
  PbrMaterialProps,
  CustomMaterialProps,
  LightProps,
  UnlitTextureProps,
  MeshInstanceProps,
  MeshPoseProps,
  SkeletonProps,
  SkinBindingProps,
  CameraProps,
  PickingGeometryProps,
  BoundingGeometryProps,
  ComponentProps,
  FlatSurfaceProps,
  CylinderSurfaceProps,
  SphereSurfaceProps,
  SurfaceCacheProps,
} from "./components.js";
export {
  Entity,
  Children,
  EntityLink,
  ParentJoint,
  LookAt,
  Scalar,
  Transform,
  UnlitMaterial,
  PbrMaterial,
  CustomMaterial,
  Light,
  MeshInstance,
  MeshPose,
  Skeleton,
  SkinBinding,
  UnlitTexture,
  Camera,
  PickingGeometry,
  BoundingGeometry,
  FlatSurface,
  CylinderSurface,
  SphereSurface,
  SurfaceCache,
} from "./components.js";

export { createRoot } from "./root.js";
export type { ReactWorldRoot } from "./root.js";

export { CameraRig } from "./camera.js";
export type { CameraRigProps, CameraVec3 } from "./camera.js";

export {
  f32,
  i32,
  u32,
  bool,
  vec2,
  vec3,
  vec4,
  mat2,
  mat3,
  mat4,
  asset,
  texture2D,
} from "@ipp/client";
export type { DynamicPropertyInput } from "@ipp/client";

export { VertexShader, FragmentShader, PaintShader } from "./shaders.js";
export type { ShaderProps } from "./shaders.js";

export {
  Asset,
  AnimationAsset,
  ShaderAsset,
  assetRef,
  assetField,
} from "./assets/declarations.js";
export type {
  AssetProps,
  AnimationAssetProps,
  ShaderAssetProps,
  AssetReference,
  AssetFieldWrite,
} from "./assets/declarations.js";

export type { ReactAssetState } from "./assets/registry.js";

export { Animation } from "./animation/declarations.js";
export type {
  AnimationProps,
  AnimationHandle,
  AnimationBinding,
} from "./animation/declarations.js";

export {
  ParticleEmitter,
  ParticlePlayback,
  ParticleSprite,
  ParticleMesh,
} from "./components.js";
export type {
  ParticleEmitterProps,
  ParticlePlaybackProps,
  ParticleSpriteProps,
  ParticleMeshProps,
} from "./components.js";

export {
  DataSource,
  ColumnBindingAsset,
  BufferDataSourceBinding,
  StreamingDataSourceBinding,
  fixed,
  percent,
} from "./data/declarations.js";
export type {
  DataSourceProps,
  DataSourceHandle,
  ReactDataSourceState,
  ColumnBindingAssetProps,
  DataColumnBinding,
  DataColumnInterpolation,
  DataInterpolationKey,
  BufferDataSourceBindingProps,
  StreamingDataSourceBindingProps,
  DataWindow,
} from "./data/declarations.js";

export {
  PlotCalloutStyle,
  PlotAxisPaint,
  PlotCalloutPaint,
  PlotFrame2d,
  PlotFrame3d,
  PlotLine2d,
  PlotBars2d,
  PlotPie2d,
  PlotGridBars3d,
  PlotHeightSurface3d,
  PlotPoints3d,
  PlotPie3d,
} from "./plots/declarations.js";

export {
  PlotLegend,
  plotLegendSize,
  plotLegendPlacement,
  plotColorScaleColor,
} from "./plots/legend.js";
export type {
  PlotLegendColor,
  PlotLegendEntry,
  PlotColorScale,
  PlotLegendContent,
  PlotLegendStyle,
  PlotLegendProps,
  PlotLegendSide,
  PlotLegendOrigin,
  PlotLegendPlacementOptions,
  PlotLegendPlacement,
} from "./plots/legend.js";
export type {
  PlotContract,
  PlotSeries,
  PlotLabel,
  PlotRowsProps,
  PlotCalloutStyleProps,
  PlotAxisPaintProps,
  PlotCalloutPaintProps,
  PlotFrame2dProps,
  PlotFrame3dProps,
  PlotLine2dProps,
  PlotBars2dProps,
  PlotPie2dProps,
  PlotGridBars3dProps,
  PlotHeightSurface3dProps,
  PlotPoints3dProps,
  PlotPie3dProps,
} from "./plots/declarations.js";

export {
  curvedSurfaceFromRadius,
  cylinderSurfaceFromAngles,
  sphereSurfaceFromAngles,
  surfaceCurvatureFromRadius,
} from "@ipp/client";
export type {
  CurvedSurfaceFields,
  SurfaceFacing,
  SurfaceRadiusOptions,
  CylinderSurfaceAngleOptions,
  SphereSurfaceAngleOptions,
} from "@ipp/client";

export { useWorld, useOptionalWorld } from "./scope/world.js";
export type {
  ReactWorldScope,
  ReactWorldContract,
  ReactWorldCodecs,
  ReactWorldServiceOptions,
  ReactAssetCodec,
} from "./scope/world.js";
export { useEntityId, useAssetId, useAssetRef } from "./scope/identity.js";
export { useAsset, useDataSource } from "./scope/hooks.js";
export { usePlotRows, keyedPlotRows } from "./plots/rows.js";
export type { KeyedPlotRow } from "./plots/rows.js";
export { useCommitStatus } from "./scope/hooks.js";
export { useField } from "./scope/field.js";
export type { ReactFieldState } from "./scope/field.js";
export type { ReactCommitStatus } from "./reconciler/commits.js";
export { MeshAsset, FontAsset } from "./assets/typed.js";
export type { MeshAssetProps, FontAssetProps } from "./assets/typed.js";

export { Resources } from "./resources.js";

export { PresentationGate } from "./components.js";
export type { PresentationGateProps } from "./components.js";
export {
  createWorldRoot,
  canvasWorldOptions,
  guiWorldOptions,
  sceneWorldOptions,
} from "./scope/setup.js";
export type { OwnedReactWorldRoot, WorldPresetOptions } from "./scope/setup.js";

export { PlotSkinProvider } from "./plots/skin-provider.js";
export { usePlotSkin } from "./plots/declarations.js";
export type { PlotSkinAppearance } from "./plots/skin-types.js";

export {
  PhysicsCharacterController,
  PhysicsVehicleController,
  PhysicsSoftSkin,
  PhysicsSoftSurface,
  PhysicsPoseController,
  PhysicsRigidBody,
  PhysicsCollider,
  PhysicsJoint,
  PhysicsSoftBody,
  PhysicsParticlePoint,
} from "./physics/declarations.js";
export type {
  PhysicsCharacterControllerProps,
  PhysicsVehicleControllerProps,
  PhysicsSoftSkinProps,
  PhysicsPoseControllerProps,
  PhysicsRigidBodyProps,
  PhysicsColliderProps,
  PhysicsJointProps,
  PhysicsSoftBodyProps,
  PhysicsParticlePointProps,
} from "./physics/declarations.js";
export type {
  PhysicsShape,
  PhysicsRotation,
  PhysicsVector,
  PhysicsAxis,
  PhysicsJointDefinition,
  PhysicsLattice,
  PhysicsBodySettings,
  PhysicsColliderSettings,
  PhysicsCharacterSettings,
  PhysicsControllerQuery,
  PhysicsVehicleSettings,
  PhysicsPoseSettings,
  PhysicsWheelTuning,
  PhysicsInertia,
  PhysicsElasticMaterial,
} from "./physics/types.js";

export {
  usePhysicsQuery,
  usePhysicsCollisions,
  usePhysicsContactForces,
  usePhysicsCallbacks,
  usePhysicsTopology,
  usePhysicsTears,
  usePhysicsWorldSettings,
  usePhysicsAction,
  usePhysicsRead,
  usePhysicsSoftEdit,
} from "./physics/hooks.js";
export type {
  PhysicsSceneQuery,
  PhysicsQueryResult,
  PhysicsQueryHit,
  PhysicsCollision,
  PhysicsCollisionBatch,
  PhysicsContactForce,
  PhysicsContactForceBatch,
  PhysicsPlasticityMaterial,
  PhysicsParameter,
  PhysicsBinding,
  PhysicsCallbackSample,
  PhysicsCallbackBatch,
  PhysicsTopologyEvent,
  PhysicsTopologyBatch,
  PhysicsEdit,
  PhysicsRead,
  PhysicsReadBatch,
  PhysicsWorldSettings,
  PhysicsSoftEdit,
} from "@ipp/client";

export { taperedPrism, contactRules } from "./physics/extensions.js";
