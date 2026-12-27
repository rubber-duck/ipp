import type { PhysicsBinding, PhysicsShape } from "@ipp/client";

/** Convex hull of the supplied XZ profile and its translated, scaled upper profile. */
export function taperedPrism(parameters: {
  profile: readonly (readonly [number, number])[];
  height: number;
  topScale?: number;
  topOffset?: readonly [number, number];
}): Extract<PhysicsShape, { kind: "custom" }> {
  return { kind: "custom", name: "ipp.taperedPrism", parameters };
}

/** Compile collider-local decisions in the runtime. The membership mask selects the peer. */
export function contactRules(parameters: {
  otherMembership?: number;
  contact?: "solve" | "detect" | "ignore";
  intersection?: boolean;
  friction?: number;
  restitution?: number;
  stepSample?: "speed" | "height";
}): PhysicsBinding {
  return { name: "ipp.contactRules", parameters };
}
