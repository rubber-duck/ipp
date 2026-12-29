import { copyFields } from "./field-values.js";
import type { Signal } from "../signals.js";
import type { ComponentShape } from "./tree-equality.js";
import type { ReactWorldFieldValue, ReactWorldInstance } from "./tree.js";

export interface BoundField {
  readonly offset: number;
  readonly source: Signal<string | number | boolean>;
}

/** Resample only bound offsets. Retain all other authored inputs, including
 * owned byte snapshots, and never mutate a description waiting for an ack. */
export function sampleBindings(
  shape: ComponentShape,
  bindings: readonly BoundField[],
): ComponentShape {
  let fields: Map<number, ReactWorldFieldValue> | undefined;
  for (const { offset, source } of bindings) {
    const field = shape.fields.get(offset)!;
    const value = source.value;
    if ("value" in field && Object.is(field.value, value)) continue;
    // The descriptor validated the initial scalar. The signal setter preserves
    // its primitive type, so the declared wire kind is still correct.
    (fields ??= copyFields(shape.fields)).set(offset, {
      kind: field.kind,
      value,
    } as ReactWorldFieldValue);
  }
  if (!fields) return shape;
  const next = { ...shape, fields };
  delete next.resolved;
  return next;
}

/** Subscriptions belong to committed host instances, including portal instances. */
export class ReactFieldBindings {
  private readonly active = new Map<
    ReactWorldInstance,
    {
      fields: readonly BoundField[];
      release: () => void;
    }
  >();
  schedule: (() => void) | undefined;

  sync(
    instance: ReactWorldInstance,
    fields: readonly BoundField[] | undefined,
  ): void {
    const current = this.active.get(instance);
    if (current?.fields === fields) return;
    current?.release();
    if (!fields || !this.schedule) {
      this.active.delete(instance);
      return;
    }
    const changed = () => {
      instance.tree.touch(instance);
      this.schedule?.();
    };
    const releases = fields.map(({ source }) => source.subscribe(changed));
    this.active.set(instance, {
      fields,
      release: () => {
        for (const release of releases) release();
      },
    });
  }

  clear(): void {
    for (const { release } of this.active.values()) release();
    this.active.clear();
  }

  fence(): void {
    this.schedule = undefined;
    this.clear();
  }
}
