import { createElement, Fragment } from "react";
import { physicsComponentContract as contract } from "./fields.js";
import { MeshInstance, type ComponentProps } from "../components.js";
import type {
  PhysicsShape,
  PhysicsRotation,
  PhysicsVector,
  PhysicsJointDefinition,
  PhysicsLattice,
} from "./types.js";

const bodyKinds = {
  dynamic: 0,
  fixed: 1,
  kinematicPosition: 2,
  kinematicVelocity: 3,
} as const;

export interface PhysicsRigidBodyProps extends ComponentProps {
  options?: import("./types.js").PhysicsBodySettings;
  kind?: keyof typeof bodyKinds;
  velocity?: PhysicsVector;
  angularVelocity?: PhysicsVector;
  gravityScale?: number;
  linearDamping?: number;
  angularDamping?: number;
  ccd?: boolean;
}

export function PhysicsRigidBody({
  options,
  kind,
  velocity: v,
  angularVelocity: w,
  gravityScale,
  linearDamping,
  angularDamping,
  ...props
}: PhysicsRigidBodyProps) {
  return createElement(contract.PhysicsRigidBody.host, {
    options: options && JSON.stringify(options),
    ...props,
    kind: kind && bodyKinds[kind],
    vx: v?.[0],
    vy: v?.[1],
    vz: v?.[2],
    wx: w?.[0],
    wy: w?.[1],
    wz: w?.[2],
    gravity_scale: gravityScale,
    linear_damping: linearDamping,
    angular_damping: angularDamping,
  });
}

export interface PhysicsColliderProps extends ComponentProps {
  standalone?: boolean;
  options?: import("./types.js").PhysicsColliderSettings;
  shape: PhysicsShape;
  body?: string | bigint;
  position?: PhysicsVector;
  rotation?: PhysicsRotation;
  density?: number;
  friction?: number;
  restitution?: number;
  membership?: number;
  filter?: number;
  sensor?: boolean;
  events?: boolean;
  contactForceThreshold?: number;
  callback?: import("@ipp/client").PhysicsBinding;
}

export function PhysicsCollider({
  options,
  shape,
  contactForceThreshold,
  callback,
  position: p,
  rotation: q,
  ...props
}: PhysicsColliderProps) {
  return createElement(contract.PhysicsCollider.host, {
    options: options && JSON.stringify(options),
    ...props,
    shape: JSON.stringify(shape),
    contact_force_threshold: contactForceThreshold,
    callback: callback && JSON.stringify(callback),
    x: p?.[0],
    y: p?.[1],
    z: p?.[2],
    qx: q?.[0],
    qy: q?.[1],
    qz: q?.[2],
    qw: q?.[3],
  });
}

export interface PhysicsJointProps extends ComponentProps {
  piece1?: number;
  cluster1?: number;
  piece2?: number;
  cluster2?: number;
  kinematic?: boolean;
  body1: string | bigint;
  body2: string | bigint;
  joint: PhysicsJointDefinition;
  multibody?: boolean;
}

export function PhysicsJoint({ joint, ...props }: PhysicsJointProps) {
  const encoded = jointSettings(joint);
  return createElement(contract.PhysicsJoint.host, {
    ...props,
    joint: JSON.stringify(encoded),
  });
}

function jointSettings(joint: PhysicsJointDefinition) {
  if (joint.kind === "rope") {
    const { kind, maxLength, limits = [], ...fields } = joint;
    return {
      ...fields,
      locked: 0,
      coupled: 7,
      limits: [{ axis: 0, min: 0, max: maxLength }, ...limits],
    };
  }
  if (joint.kind === "spring") {
    const {
      kind,
      restLength,
      stiffness,
      damping,
      motors = [],
      ...fields
    } = joint;
    return {
      ...fields,
      locked: 0,
      coupled: 7,
      motors: [
        {
          axis: 0,
          position: restLength,
          velocity: 0,
          stiffness,
          damping,
          max_force: 3.4028234663852886e38,
          force_based: true,
        },
        ...motors,
      ],
    };
  }
  if (joint.kind === "generic") {
    const { kind, ...fields } = joint;
    return fields;
  }
  const { kind, ...fields } = joint;
  const masks = { fixed: 63, hinge: 55, prismatic: 62, spherical: 7 };
  return { ...fields, locked: masks[kind] };
}

export interface PhysicsSoftBodyProps extends ComponentProps {
  lattice: PhysicsLattice;
}
export function PhysicsSoftBody({ lattice, ...props }: PhysicsSoftBodyProps) {
  return createElement(contract.PhysicsSoftBody.host, {
    ...props,
    lattice: JSON.stringify(lattice),
  });
}

export interface PhysicsParticlePointProps extends ComponentProps {
  body: string | bigint;
  particle: number;
}
export function PhysicsParticlePoint(props: PhysicsParticlePointProps) {
  return createElement(contract.PhysicsParticlePoint.host, props);
}

export interface PhysicsCharacterControllerProps extends ComponentProps {
  options?: import("./types.js").PhysicsCharacterSettings;
  velocity: PhysicsVector;
}

export function PhysicsCharacterController({
  options,
  velocity,
  ...props
}: PhysicsCharacterControllerProps) {
  return createElement(contract.PhysicsCharacterController.host, {
    options: options && JSON.stringify(options),
    ...props,
    vx: velocity[0],
    vy: velocity[1],
    vz: velocity[2],
  });
}

export interface PhysicsVehicleControllerProps extends ComponentProps {
  options?: import("./types.js").PhysicsVehicleSettings;
  wheels: readonly {
    connection: PhysicsVector;
    radius: number;
    suspension: number;
    direction?: PhysicsVector;
    axle?: PhysicsVector;
    engineForce?: number;
    steering?: number;
    brake?: number;
    tuning?: import("./types.js").PhysicsWheelTuning;
    drive?: boolean;
    steer?: boolean;
  }[];
  engineForce?: number;
  steering?: number;
  brake?: number;
}

export function PhysicsVehicleController({
  options,
  wheels,
  engineForce,
  ...props
}: PhysicsVehicleControllerProps) {
  return createElement(contract.PhysicsVehicleController.host, {
    ...props,
    options: JSON.stringify(options),
    wheels: JSON.stringify(wheels),
    engine_force: engineForce,
  });
}

export interface PhysicsSoftSkinProps extends ComponentProps {
  body: string | bigint;
}

/** Draw the current solver boundary of every fragment with the entity's material. */
export function PhysicsSoftSurface(props: PhysicsSoftSkinProps) {
  return createElement(
    Fragment,
    null,
    createElement(contract.PhysicsSoftSkin.host, { ...props, surface: true }),
    createElement(MeshInstance, { source: "ipp://mesh/unit-triangle" }),
  );
}

export function PhysicsSoftSkin(props: PhysicsSoftSkinProps) {
  return createElement(contract.PhysicsSoftSkin.host, props);
}

export interface PhysicsPoseControllerProps extends ComponentProps {
  options?: import("./types.js").PhysicsPoseSettings;
  position: PhysicsVector;
  rotation?: PhysicsRotation;
  proportionalGain?: number;
  integralGain?: number;
  derivativeGain?: number;
}

export function PhysicsPoseController({
  options,
  position: p,
  rotation: q,
  proportionalGain,
  integralGain,
  derivativeGain,
  ...props
}: PhysicsPoseControllerProps) {
  return createElement(contract.PhysicsPoseController.host, {
    options: options && JSON.stringify(options),
    ...props,
    x: p[0],
    y: p[1],
    z: p[2],
    qx: q?.[0],
    qy: q?.[1],
    qz: q?.[2],
    qw: q?.[3],
    kp: proportionalGain,
    ki: integralGain,
    kd: derivativeGain,
  });
}
