export type PhysicsVector = readonly [number, number, number];
export type PhysicsRotation = readonly [number, number, number, number];
type Edge = readonly [number, number];
type Triangle = readonly [number, number, number];

export type PhysicsParameter =
  | null
  | boolean
  | number
  | string
  | readonly PhysicsParameter[]
  | { readonly [key: string]: PhysicsParameter };

export type PhysicsBinding = { name: string; parameters: PhysicsParameter };

/** Distances in metres. Heightfield samples are column-major (row + rows * column). */
export type PhysicsShape =
  | {
      kind: "convexDecomposition";
      vertices: readonly PhysicsVector[];
      triangles: readonly Triangle[];
      resolution?: number;
      maxHulls?: number;
    }
  | {
      kind: "voxelizedMesh";
      vertices: readonly PhysicsVector[];
      triangles: readonly Triangle[];
      size: number;
      surfaceOnly?: boolean;
      detectCavities?: boolean;
    }
  | ({ kind: "custom" } & PhysicsBinding)
  | { kind: "ball"; radius: number }
  | { kind: "cuboid"; half: PhysicsVector; border?: number }
  | {
      kind: "cylinder" | "cone";
      half_height: number;
      radius: number;
      border?: number;
    }
  | { kind: "capsule"; a: PhysicsVector; b: PhysicsVector; radius: number }
  | { kind: "halfspace"; normal: PhysicsVector }
  | { kind: "segment"; a: PhysicsVector; b: PhysicsVector }
  | {
      kind: "triangle";
      a: PhysicsVector;
      b: PhysicsVector;
      c: PhysicsVector;
      border?: number;
    }
  | { kind: "convex"; vertices: readonly PhysicsVector[]; border?: number }
  | {
      kind: "trimesh";
      flags?: number;
      vertices: readonly PhysicsVector[];
      triangles: readonly Triangle[];
    }
  | {
      kind: "polyline";
      flags?: number;
      vertices: readonly PhysicsVector[];
      segments: readonly Edge[];
    }
  | {
      kind: "heightfield";
      flags?: number;
      rows: number;
      columns: number;
      heights: readonly number[];
      scale: PhysicsVector;
    }
  | { kind: "voxels"; size: PhysicsVector; cells: readonly PhysicsVector[] }
  | {
      kind: "compound";
      parts: readonly {
        position?: PhysicsVector;
        rotation?: PhysicsRotation;
        shape: PhysicsConvexPart;
      }[];
    };

type PhysicsConvexPart = Exclude<
  PhysicsShape,
  {
    kind:
      | "convexDecomposition"
      | "voxelizedMesh"
      | "compound"
      | "trimesh"
      | "heightfield"
      | "polyline"
      | "voxels";
  }
>;

/** One filtered operation in an asynchronous World-space query batch. */
export type PhysicsSceneQuery = {
  op:
    | {
        kind: "ray" | "rayAll";
        origin: PhysicsVector;
        direction: PhysicsVector;
        distance: number;
      }
    | { kind: "point"; point: PhysicsVector }
    | { kind: "aabb"; min: PhysicsVector; max: PhysicsVector }
    | {
        kind: "project" | "projectFeature";
        point: PhysicsVector;
        distance: number;
      }
    | {
        kind: "overlap";
        shape: PhysicsShape;
        position: PhysicsVector;
        rotation?: PhysicsRotation;
      }
    | {
        kind: "nonlinearSweep";
        shape: PhysicsShape;
        position: PhysicsVector;
        rotation?: PhysicsRotation;
        localCenter?: PhysicsVector;
        linearVelocity: PhysicsVector;
        angularVelocity: PhysicsVector;
        startTime?: number;
        endTime: number;
        stopAtPenetration?: boolean;
      }
    | {
        kind: "sweep";
        targetDistance?: number;
        stopAtPenetration?: boolean;
        impactGeometry?: boolean;
        shape: PhysicsShape;
        position: PhysicsVector;
        rotation?: PhysicsRotation;
        direction: PhysicsVector;
        distance: number;
      };
  excludeSensors?: boolean;
  predicate?: PhysicsBinding;
  excludeSolids?: boolean;
  excludeBody?: bigint;
  excludeCollider?: bigint;
  only?: readonly bigint[];
  bodyType?: "dynamic" | "fixed" | "kinematic";
  solid?: boolean;
  groupsOr?: boolean;
  membership?: number;
  filter?: number;
};

export interface PhysicsQueryHit {
  feature: { kind: "vertex" | "edge" | "face"; index: number } | null;
  collider: bigint;
  timeOfImpact: number | null;
  distance: number;
  point: PhysicsVector | null;
  normal: PhysicsVector | null;
}

export interface PhysicsQueryResult {
  tick: bigint;
  results: readonly (readonly PhysicsQueryHit[])[];
}

export interface PhysicsCollision {
  substep: number;
  colliders: readonly [bigint, bigint];
  kind: "started" | "stopped";
  sensor: boolean;
  removed: boolean;
}

export interface PhysicsCollisionBatch {
  tick: bigint;
  events: readonly PhysicsCollision[];
}

export type PhysicsPlasticityMaterial = {
  edges?: {
    yield: number;
    creep: number;
    max: number;
    direction?: "both" | "compression" | "tension";
  };
  cells?: { yield: number; creep: number; max: number };
};

export interface PhysicsConstraintMaterial {
  edge?: { frequency: number; damping: number };
  bend?: { frequency: number; damping: number };
  volume?: { frequency: number; damping: number };
  shapeMatching?: { frequency: number; damping: number };
  deformationDamping?: number;
}

/** Addresses a particle in a particular fracture or refinement result. */
interface LocalParticle {
  piece: number;
  revision: number;
}

export type PhysicsSoftEdit =
  | {
      kind: "clusterCreate";
      piece?: number;
      revision: number;
      particles: readonly number[];
    }
  | { kind: "clusterRemove"; piece?: number; revision: number; cluster: number }
  | {
      kind: "softImpulseAtPoint";
      piece?: number;
      point: PhysicsVector;
      impulse: PhysicsVector;
      radius: number;
    }
  | {
      kind: "softRadialImpulse";
      piece?: number;
      center: PhysicsVector;
      magnitude: number;
      radius: number;
    }
  | {
      kind: "particleLoad";
      local?: LocalParticle;
      particle: number;
      value: PhysicsVector;
      impulse?: boolean;
    }
  | {
      kind: "particleAttachment";
      local?: LocalParticle;
      particle: number;
      body: bigint | null;
    }
  | {
      kind: "particleState";
      local?: LocalParticle;
      particle: number;
      position?: PhysicsVector;
      velocity?: PhysicsVector;
      damaged?: boolean;
    }
  | {
      kind: "softLoad";
      piece?: number;
      value: PhysicsVector;
      impulse?: boolean;
    }
  | {
      kind: "tearResistance";
      piece?: number;
      revision: number;
      edge?: number;
      cell?: number;
      resistance: number;
    }
  | {
      kind: "clusterTarget";
      piece?: number;
      cluster: number;
      pinned?: boolean;
      position?: PhysicsVector;
      rotation?: PhysicsRotation;
      stiffness?: number;
      tearResistance?: number;
    }
  | {
      kind: "softSettings";
      piece?: number;
      material?: PhysicsConstraintMaterial;
      volumeFactor?: number;
      volumePreservation?: boolean;
      enabled?: boolean;
      pgsIterations?: number;
    }
  | { kind: "setPlasticity"; material: PhysicsPlasticityMaterial | null }
  | { kind: "resetPlasticity" }
  | {
      kind: "particlePin";
      local?: LocalParticle;
      particle: number;
      target: PhysicsVector | null;
    }
  | { kind: "remesh"; revision: number; piece?: number }
  | {
      kind: "cut";
      piece?: number;
      blade: readonly [PhysicsVector, PhysicsVector, PhysicsVector];
    }
  | {
      kind: "tear";
      piece?: number;
      revision: number;
      edges?: readonly number[];
      cells?: readonly number[];
    };

export interface PhysicsContactForce {
  substep: number;
  colliders: readonly [bigint, bigint];
  totalForce: PhysicsVector;
  totalMagnitude: number;
  strongestDirection: PhysicsVector;
  strongestMagnitude: number;
}

export interface PhysicsTopologyEvent {
  kind: "torn" | "remeshed";
  body: bigint;
  substep: number;
  piece: number;
  revision: number;
  pieceCount: number;
  particles: number;
  faces: number;
  tornEdges: number;
  tornCells: number;
}

export type PhysicsContactForceBatch = {
  tick: bigint;
  events: readonly PhysicsContactForce[];
};
export type PhysicsTopologyBatch = {
  tick: bigint;
  events: readonly PhysicsTopologyEvent[];
};

/** Filter decisions are the owning program's contribution to this pair. */
export type PhysicsCallbackSample = { substep: number; owner: bigint } & (
  | { phase: "beforeStep" | "afterStep"; other: null; value: number }
  | {
      phase: "contact";
      other: bigint | null;
      decision: "ignore" | "detect" | "solve";
    }
  | { phase: "intersection"; other: bigint | null; allowed: boolean }
  | { phase: "modify"; other: bigint | null; value: number }
);

export type PhysicsCallbackBatch = {
  tick: bigint;
  events: readonly PhysicsCallbackSample[];
};

/** Complete settings declaration; omitted fields restore Rapier defaults. */

export type PhysicsRecoverySettings = {
  authoredVelocityMargin?: boolean;
  edgeSpeculation?: boolean;
  invertedCellDetection?: boolean;
  selfCrossingDetection?: boolean;
  detectionMotionGating?: boolean;
  crossBodyDetection?: boolean;
  selfStandDown?: boolean;
  crossBodyExpelGate?: boolean;
  edgeStandDown?: boolean;
  crossingRepulsion?: boolean;
  crossingRepulsionGuide?: boolean;
  crossingRepulsionSelfGuide?: boolean;
  recoveryPace?: number;
  overlapConstraints?: boolean;
  overlapRigid?: boolean;
  overlapSkipSelfTangled?: boolean;
  overlapEdgeStandDown?: boolean;
  overlapConstraintPace?: number;
  overlapPatchConstraints?: "keep" | "standDown" | "alongNormal";
  overlapSkinVolume?: boolean;
  overlapKeptDepth?: number;
  overlapSelfRegions?: boolean;
  overlapNormalPush?: boolean;
  overlapMultiVolume?: boolean;
  overlapSplit?: number;
  overlapPatience?: number;
  overlapProgressMargin?: number;
};
export interface PhysicsWorldSettings {
  recovery?: PhysicsRecoverySettings;
  gravity?: PhysicsVector;
  coulombFriction?: boolean;
  solverIterations?: number;
  pgsIterations?: number;
  stabilizationIterations?: number;
  ccdSubsteps?: number;
  minCcdDt?: number;
  lengthUnit?: number;
  warmstart?: number;
  allowedError?: number;
  maxCorrection?: number;
  predictionDistance?: number;
  maxVelocity?: number;
  contactClustering?: boolean;
  contactRecycling?: boolean;
  recycleDistance?: number;
  frictionInBiasPass?: boolean;
  warmstartJoints?: boolean;
  femTolerance?: number;
  femIterations?: number;
  femDenseDofs?: number;
  softExtraSteps?: number;
  resweepStrain?: number;
  contactStiffening?: number;
  contactFrequency?: number;
  contactDamping?: number;
  staticContactFrequency?: number;
  staticContactDamping?: number;
}

export type PhysicsEdit =
  /** Launch a gravity-enabled controller along its up axis if grounded. */
  | { kind: "characterJump"; speed: number }
  | {
      kind: "articulationSettings";
      damping?: readonly number[];
      armature?: readonly number[];
      frictions?: readonly number[];
      selfContacts?: boolean;
    }
  | PhysicsSoftEdit
  | { kind: "world"; settings: PhysicsWorldSettings }
  | {
      kind: "load";
      mode: "force" | "impulse" | "torque" | "torqueImpulse";
      value: PhysicsVector;
      point?: PhysicsVector;
    }
  | { kind: "clearLoads" | "clearCouplings" }
  | { kind: "sleep"; sleeping: boolean }
  | {
      kind: "articulationDisplacement" | "articulationVelocity";
      values: readonly number[];
    }
  | {
      kind: "coupleJoints";
      other: bigint;
      axis: number;
      otherAxis: number;
      coefficient: number;
      offset: number;
    }
  | { kind: "resetController" };

interface SoftElements {
  particles: {
    position: PhysicsVector;
    velocity: PhysicsVector;
    force: PhysicsVector;
    mass: number;
    pinned: boolean;
    damaged: boolean;
  };
  edges: {
    vertices: Edge;
    stress: number;
    impulse: number;
    plasticStrain: number;
    restLength: number;
  };
  cells: {
    vertices: readonly number[];
    stress: number;
    plasticStretch: readonly number[];
    restVolume: number;
  };
  dihedrals: {
    vertices: readonly number[];
    plasticSet: number;
    restAngle: number;
  };
  faces: Triangle;
  clusters: { live: boolean; particles: number; shapeMatching: boolean };
  attachments: { particle: number; body: bigint; anchor: PhysicsVector };
}
type PhysicsPose = { position: PhysicsVector; rotation: PhysicsRotation };
interface Observations {
  world: {
    gravity: PhysicsVector;
    solverIterations: number;
    stepSeconds: number;
    settings: Partial<{
      [K in keyof PhysicsWorldSettings]: PhysicsWorldSettings[K] | null;
    }>;
  };
  collider: PhysicsPose & {
    body: bigint | null;
    min: PhysicsVector;
    max: PhysicsVector;
    membership: number;
    filter: number;
    solverMembership: number;
    solverFilter: number;
    mass: number;
    volume: number;
    friction: number;
    restitution: number;
    sensor: boolean;
    enabled: boolean;
    contactSkin: number;
  };
  body: PhysicsPose & {
    effectiveInverseMass: PhysicsVector;
    kineticEnergy: number;
    velocityAtPoint: PhysicsVector | null;
    mass: number;
    centerOfMass: PhysicsVector;
    velocity: PhysicsVector;
    angularVelocity: PhysicsVector;
    force: PhysicsVector;
    torque: PhysicsVector;
    sleeping: boolean;
    enabled: boolean;
    lockedAxes: number;
  };
  joint:
    | {
        multibody: false;
        impulses: readonly number[];
        limitImpulses: readonly number[];
        motorImpulses: readonly number[];
      }
    | {
        multibody: true;
        link: number;
        dofs: number;
        velocity: readonly number[];
        acceleration: readonly number[];
        couplings: number;
      };
  forwardKinematics: PhysicsPose;
  inverseKinematics: readonly number[];
  contacts: {
    intersecting: boolean;
    reversed: boolean;
    impulse: PhysicsVector;
    softImpulses: readonly {
      normal: PhysicsVector;
      impulse: number;
      tangentImpulse: PhysicsVector;
    }[];
    manifolds: readonly {
      normal: PhysicsVector;
      subshape1: number;
      localNormal1: PhysicsVector;
      localNormal2: PhysicsVector;
      friction: number;
      restitution: number;
      solver: readonly {
        point1: PhysicsVector;
        point2: PhysicsVector;
        distance: number;
        tangentVelocity: PhysicsVector;
      }[];
      subshape2: number;
      points: readonly {
        local1: PhysicsVector;
        local2: PhysicsVector;
        distance: number;
        impulse: number;
        tangentImpulse: readonly number[];
      }[];
    }[];
  };
  wheels: {
    speed: number;
    upAxis: number;
    forwardAxis: number;
    wheels: readonly {
      groundObject: bigint | null;
      center: PhysicsVector;
      axle: PhysicsVector;
      suspension: PhysicsVector;
      grounded: boolean;
      point: PhysicsVector;
      normal: PhysicsVector;
      suspensionLength: number;
      suspensionForce: number;
      rotation: number;
      forwardImpulse: number;
      sideImpulse: number;
    }[];
  };
  character: {
    grounded: boolean;
    verticalSpeed: number;
    jumping: boolean;
    sliding: boolean;
    translation: PhysicsVector;
    hitCount: number;
    hits: readonly {
      collider: bigint;
      normal: PhysicsVector;
      point: PhysicsVector;
      applied: PhysicsVector;
      remaining: PhysicsVector;
    }[];
  };
}
interface ContactMeshSelection {
  piece?: number;
  cluster?: number;
  mesh?: number;
}

export type PhysicsRead =
  | { kind: "world" }
  | { kind: "body"; target: bigint; point?: PhysicsVector }
  | { kind: "collider"; target: bigint; mesh?: ContactMeshSelection }
  | { kind: "joint" | "wheels" | "character"; target: bigint }
  | {
      kind: "forwardKinematics";
      target: bigint;
      displacements?: readonly number[];
    }
  | {
      kind: "inverseKinematics";
      target: bigint;
      position: PhysicsVector;
      rotation?: PhysicsRotation;
      axes?: number;
      damping?: number;
      iterations?: number;
      angularTolerance?: number;
      linearTolerance?: number;
      movableLinks?: readonly bigint[];
    }
  | {
      kind: "contacts";
      target: bigint;
      other: bigint;
      targetMesh?: ContactMeshSelection;
      otherMesh?: ContactMeshSelection;
    }
  | {
      kind: "soft";
      target: bigint;
      piece?: number;
      elements: keyof SoftElements;
      offset?: number;
      limit?: number;
    };
type Observation<R extends PhysicsRead> = R extends {
  kind: "soft";
  elements: infer E extends keyof SoftElements;
}
  ? {
      total: number;
      offset: number;
      revision: number;
      items: readonly SoftElements[E][];
    }
  : R["kind"] extends keyof Observations
    ? Observations[R["kind"]]
    : never;
export type PhysicsReadBatch<Q extends readonly PhysicsRead[]> = {
  tick: bigint;
  results: { readonly [I in keyof Q]: Observation<Q[I]> };
};
