import type { FieldValue, FieldWrite } from "@ipp/client";
import {
  isAssetReference,
  type AssetFieldWrite,
} from "../assets/declarations.js";
import { samePlainData } from "../plain-data.js";

export type DeclarationFieldValue = Exclude<
  FieldValue,
  { kind: "world" | "output" }
>;

/** Copy a snapshot without allocating an iterator pair for every field. */
export function copyFields<T>(fields: ReadonlyMap<number, T>): Map<number, T> {
  const copy = new Map<number, T>();
  fields.forEach((value, offset) => copy.set(offset, value));
  return copy;
}

/** Compare declared values without serializing them. Keep signed zero distinct. */
export function equalField(
  left: DeclarationFieldValue | undefined,
  right: DeclarationFieldValue,
): boolean {
  if (!left) return false;
  if (left === right) return true;
  if (left.kind === "unset" || right.kind === "unset")
    return left.kind === right.kind;
  if (left.kind !== right.kind) return false;
  if (
    (left.kind === "bytes" || left.kind === "rows") &&
    (right.kind === "bytes" || right.kind === "rows")
  ) {
    const a = left.value;
    const b = right.value;
    if (a.length !== b.length) return false;
    for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
    return true;
  }
  if (left.kind === "entity" || left.kind === "dynamic")
    return samePlainData(left.value, right.value);
  return Object.is(left.value, right.value);
}

export function declarationFields(
  value: unknown,
): readonly (FieldWrite | AssetFieldWrite)[] {
  if (value === undefined) return [];
  if (!Array.isArray(value))
    throw new Error("Component fields must be generated FieldWrites");
  const offsets = new Set<number>();
  for (const write of value) {
    if (
      !write ||
      !Number.isInteger(write.offset) ||
      write.offset < 0 ||
      write.offset > 0xffffffff ||
      offsets.has(write.offset)
    )
      throw new Error("Component fields require unique u32 offsets");
    offsets.add(write.offset);
    if ("asset" in write) {
      if (
        "value" in write ||
        !isAssetReference(write.asset) ||
        !write.asset.assetId
      )
        throw new Error("Invalid asset FieldWrite");
      continue;
    }
    if (
      !write.value ||
      ![
        "f32",
        "u32",
        "u64",
        "string",
        "bytes",
        "bool",
        "entity",
        "rows",
        "dynamic",
        "unset",
      ].includes(write.value.kind)
    )
      throw new Error("Unsupported declaration FieldWrite");
    if (write.value.kind === "entity" && write.value.value?.kind !== "handle")
      throw new Error("Declaration FieldWrites cannot refer to batch aliases");
  }
  return value;
}
