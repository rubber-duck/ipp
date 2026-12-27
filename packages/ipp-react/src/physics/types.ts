import type { PhysicsVector, PhysicsRotation } from "@ipp/client";
export type { PhysicsShape, PhysicsVector, PhysicsRotation } from "@ipp/client";
type Edge = readonly [number, number];
type Triangle = readonly [number, number, number];
type Cell = readonly [number, number, number, number];

/** Axis order for bitmasks and per-axis settings is linear XYZ, angular XYZ. */
export type PhysicsAxis = 0 | 1 | 2 | 3 | 4 | 5;
export type PhysicsJointDefinition = (
  | { kind: "fixed" | "hinge" | "prismatic" | "spherical" }
  | { kind: "generic"; locked: number }
  | { kind: "rope"; maxLength: number }
  | { kind: "spring"; restLength: number; stiffness: number; damping: number }
) & {
  coupled?: number;
  softness?: Softness;
  enabled?: boolean;
  anchor1?: PhysicsVector;
  anchor2?: PhysicsVector;
  rotation1?: PhysicsRotation;
  rotation2?: PhysicsRotation;
  contacts?: boolean;
  limits?: readonly { axis: PhysicsAxis; min: number; max: number }[];
  motors?: readonly {
    axis: PhysicsAxis;
    position: number;
    velocity: number;
    stiffness: number;
    damping: number;
    max_force: number;
    force_based?: boolean;
  }[];
};

export type PhysicsElasticMaterial = {
  model: "corotational" | "neoHookean";
  youngModulus: number;
  poissonRatio: number;
  dampingRatio?: number;
};

/** Initial particle positions are in World space; all topology references vertex ordinals. */
export type PhysicsLattice = {
  vertices: readonly PhysicsVector[];
  edges?: readonly Edge[];
  bend?: readonly Edge[];
  cells?: readonly Cell[];
  surface?: readonly Triangle[];
  pinned?: readonly number[];
  particle_mass?: number;
  masses?: readonly number[];
  volumeFactor?: number;
  oriented?: boolean;
  tensionOnly?: boolean;
  wire?: readonly Edge[];
  clusters?: readonly (readonly number[])[];
  skin?: {
    vertices: readonly PhysicsVector[];
    triangles: readonly Triangle[];
    collision?: boolean;
  };
  material?: {
    edge?: Softness;
    bend?: Softness;
    volume?: Softness;
    shapeMatching?: Softness;
    deformationDamping?: number;
  };
  particleSettings?: {
    linearDamping?: number;
    canSleep?: boolean;
    dominance?: number;
    solverIterations?: number;
    pgsIterations?: number;
  };

  particle_radius?: number;
  shape_matching?: boolean;
  volume_preservation?: boolean;
  self_contacts?: boolean;
  gravityScale?: number;
  dihedrals?: readonly Cell[];
  plasticity?: import("@ipp/client").PhysicsPlasticityMaterial;
  tearing?: {
    strain?: number;
    force?: number;
    smoothing?: number;
    maxTearsPerStep?: number;
    minPiece?: number;
    interiorStrength?: number;
  };
} & (
  | { fem?: PhysicsElasticMaterial; elasticity?: never }
  | { elasticity: PhysicsElasticMaterial; fem?: never }
);

export interface PhysicsInertia {
  mass: number;
  center: PhysicsVector;
  principal: PhysicsVector;
  rotation?: PhysicsRotation;
}
export interface PhysicsBodySettings {
  lockedAxes?: number;
  mass?: number;
  inertia?: PhysicsInertia;
  enabled?: boolean;
  dominance?: number;
  solverIterations?: number;
  pgsIterations?: number;
  softCcdPrediction?: number;
  gyroscopicForces?: boolean;
  allowFastRotation?: boolean;
  canSleep?: boolean;
  sleepLinearThreshold?: number;
  sleepAngularThreshold?: number;
  sleepTime?: number;
}
type CombineRule = "average" | "min" | "multiply" | "max";
export interface PhysicsColliderSettings {
  solverMembership?: number;
  solverFilter?: number;
  groupsOr?: boolean;
  solverGroupsOr?: boolean;
  contactSkin?: number;
  frictionCombine?: CombineRule;
  restitutionCombine?: CombineRule;
  collisionTypes?: number;
  enabled?: boolean;
  mass?: number;
  inertia?: PhysicsInertia;
}
type CharacterLength = number | { relative: number };
export interface PhysicsControllerQuery {
  membership?: number;
  filter?: number;
  includeSensors?: boolean;
  excludeDynamic?: boolean;
  excludeFixed?: boolean;
  excludeKinematic?: boolean;
}
export interface PhysicsVehicleSettings {
  upAxis?: 0 | 1 | 2;
  forwardAxis?: 0 | 1 | 2;
  query?: PhysicsControllerQuery;
}
export interface PhysicsCharacterSettings {
  /** Positive acceleration opposite up. Enables fixed-step gravity and grounded jumps. */
  gravity?: number;
  query?: PhysicsControllerQuery;
  up?: PhysicsVector;
  offset?: CharacterLength;
  slide?: boolean;
  autostep?: {
    maxHeight: CharacterLength;
    minWidth: CharacterLength;
    includeDynamicBodies?: boolean;
  };
  maxSlopeClimbAngle?: number;
  minSlopeSlideAngle?: number;
  snapToGround?: CharacterLength;
  disableSnap?: boolean;
  normalNudgeFactor?: number;
  pushMass?: number;
  reportHits?: boolean;
}
export interface PhysicsPoseSettings {
  axes?: number;
  linearKp?: PhysicsVector;
  linearKi?: PhysicsVector;
  linearKd?: PhysicsVector;
  angularKp?: PhysicsVector;
  angularKi?: PhysicsVector;
  angularKd?: PhysicsVector;
  velocity?: PhysicsVector;
  angularVelocity?: PhysicsVector;
}
export interface PhysicsWheelTuning {
  stiffness?: number;
  compression?: number;
  damping?: number;
  maxTravel?: number;
  sideFriction?: number;
  frictionSlip?: number;
  maxForce?: number;
}
type Softness = { frequency: number; damping: number };
