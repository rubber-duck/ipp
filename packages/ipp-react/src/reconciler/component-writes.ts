import { isAssetReference } from "../assets/declarations.js";
import { fieldIdentity, type DeclarationFieldValue } from "./field-values.js";
import type { ReactAssetRegistry } from "../assets/registry.js";
import type {
  ComponentDescriptor,
  DynamicValue,
  EntityRef,
  FieldWrite,
} from "@ipp/client";
import type { ReactWorldClient } from "./world-client.js";
import type {
  ReactComponentDescription,
  ReactWorldFieldValue,
} from "./tree.js";
import { commitCounters } from "./statistics.js";
import type { DeclarationRecords, ComponentRecord } from "./records.js";
import {
  acknowledgedValue,
  type AppliedBatch,
  type PlannedCommand,
} from "./acknowledgement.js";

function equalField(
  left: DeclarationFieldValue | undefined,
  right: DeclarationFieldValue,
): boolean {
  return left !== undefined && fieldIdentity(left) === fieldIdentity(right);
}

function writes(
  fields: ReadonlyMap<number, DeclarationFieldValue>,
): FieldWrite[] {
  return [...fields].map(([offset, value]) => ({ offset, value }));
}

/** Plan component field and property writes against the prepared asset set. */
export class ComponentWrites {
  private nextSerial = 1;
  private componentsById: Map<number, ComponentDescriptor> | undefined;

  constructor(
    private readonly client: ReactWorldClient,
    private readonly assets: ReactAssetRegistry,
    private readonly records: DeclarationRecords,
  ) {}

  private component(id: number): ComponentDescriptor | undefined {
    this.componentsById ??= new Map(
      Object.values(this.client.components).map((component) => [
        component.id,
        component,
      ]),
    );
    return this.componentsById.get(id);
  }

  /** Replace asset references with the prepared asset each names. */
  private resolveAssets(
    declared: ReactComponentDescription,
  ): ReadonlyMap<number, ReactWorldFieldValue> {
    let fields: Map<number, ReactWorldFieldValue> | undefined;
    for (const [offset, value] of declared.fields) {
      if (value.kind !== "row-asset" && value.kind !== "asset") continue;
      fields ??= new Map(declared.fields);
      const current = this.assets.get(value.value)?.current;
      if (value.kind === "row-asset") {
        fields.set(
          offset,
          current
            ? { kind: "dynamic", value: { kind: "asset", value: current } }
            : { kind: "unset" },
        );
        continue;
      }
      fields.set(offset, { kind: "string", value: current?.source ?? "" });
      const variant = this.component(declared.component)?.fields.variant;
      if (variant)
        fields.set(variant.offset, {
          kind: "u32",
          value: current?.variant ?? 0,
        });
    }
    return fields ?? declared.fields;
  }

  /**
   * The declared fields of `declared` with asset and entity references
   * resolved: `resolved` as declared, `fields` as written.
   */
  private declaredFields(
    declared: ReactComponentDescription,
    entityRef: (identity: number) => EntityRef,
  ): {
    resolved: ReadonlyMap<number, ReactWorldFieldValue>;
    fields: Map<number, DeclarationFieldValue>;
  } {
    const resolved = this.resolveAssets(declared);
    const fields = new Map<number, DeclarationFieldValue>();
    for (const [offset, value] of resolved) {
      if (value.kind === "asset" || value.kind === "row-asset")
        throw new Error("Unresolved asset reference");
      if (value.kind !== "entity-reference") {
        fields.set(offset, value);
        continue;
      }
      if (typeof value.value === "string")
        throw new Error("Unresolved entity reference");
      fields.set(offset, {
        kind: "entity",
        value:
          typeof value.value === "bigint"
            ? { kind: "handle", id: value.value }
            : entityRef(value.value.entity),
      });
    }
    return { resolved, fields };
  }

  /** Resolve named asset references without losing a previous pending selection. */
  private declaredProperties(
    declared: ReactComponentDescription,
  ): Record<string, DynamicValue | null> {
    const properties: Record<string, DynamicValue | null> = {};
    for (const [name, value] of Object.entries(declared.properties ?? {})) {
      if (isAssetReference(value)) {
        const current = this.assets.get(value.assetId)?.current;
        if (current) properties[name] = { kind: "asset", value: current };
      } else properties[name] = value;
    }
    return properties;
  }

  /**
   * Plan the writes that bring the component `record` acknowledges to the
   * declaration `declared`, and take its description.
   */
  update(
    record: ComponentRecord,
    declared: ReactComponentDescription,
    entityRef: (identity: number) => EntityRef,
  ): PlannedCommand[] {
    // Structural validation still visits the scene, but stable plain fields
    // need no field diff or asset resolution merely because a sibling moved.
    if (
      record.description === declared &&
      record.declared === declared.fields &&
      declared.properties === undefined &&
      ![...declared.fields.values()].some(
        (value) => value.kind === "entity-reference",
      )
    )
      return [];
    commitCounters.compared++;
    const { resolved, fields } = this.declaredFields(declared, entityRef);
    const properties = this.declaredProperties(declared);
    record.description = declared;
    // An unchanged field map needs no comparison unless it names
    // entities, whose handles may have changed.
    if (
      resolved === record.declared &&
      declared.properties === undefined &&
      ![...resolved.values()].some((value) => value.kind === "entity-reference")
    )
      return [];
    // A removed prop leaves its last value in place; declaring it again
    // writes it again.
    for (const offset of record.fields.keys())
      if (!fields.has(offset)) record.fields.delete(offset);
    const commands: PlannedCommand[] = [];
    const changed = new Map(
      [...fields].filter(
        ([offset, value]) => !equalField(record.fields.get(offset), value),
      ),
    );
    // Several changed fields are one write, validated together, so a
    // constraint between fields, such as a slider's bounds or a range's
    // two values, never sees half of the change.
    const acknowledge = (batch: AppliedBatch) => {
      for (const [offset, value] of changed)
        record.fields.set(offset, acknowledgedValue(value, batch));
    };
    if (changed.size > 1)
      commands.push({
        command: {
          kind: "insertComponent",
          entity: entityRef(declared.entity),
          component: declared.component,
          fields: writes(changed),
          adopt: true,
        },
        applied: acknowledge,
      });
    else
      for (const [offset, value] of changed)
        commands.push({
          command: {
            kind: "setField",
            entity: entityRef(declared.entity),
            component: declared.component,
            field: { offset, value },
          },
          applied: acknowledge,
        });
    for (const [name, value] of Object.entries(properties)) {
      if (
        Object.hasOwn(record.properties, name) &&
        JSON.stringify(record.properties[name]) === JSON.stringify(value)
      )
        continue;
      commands.push({
        command:
          value === null
            ? {
                kind: "removeDynamicProperty",
                entity: entityRef(declared.entity),
                component: declared.component,
                name,
              }
            : {
                kind: "setDynamicProperty",
                entity: entityRef(declared.entity),
                component: declared.component,
                name,
                value,
              },
        applied: () => {
          record.properties[name] = value;
        },
      });
    }
    const last = commands.at(-1);
    if (!last) record.declared = resolved;
    else
      commands[commands.length - 1] = {
        command: last.command,
        applied: (batch, operation) => {
          last.applied!(batch, operation);
          record.declared = resolved;
        },
      };
    return commands;
  }

  append(
    plan: PlannedCommand[],
    declarations: readonly ReactComponentDescription[],
    retained: ReadonlyMap<number, ComponentRecord>,
    entityRef: (identity: number) => EntityRef,
  ): void {
    for (const declared of declarations) {
      const record = retained.get(declared.identity);
      if (record) {
        plan.push(...this.update(record, declared, entityRef));
        continue;
      }
      const { resolved, fields } = this.declaredFields(declared, entityRef);
      const properties = this.declaredProperties(declared);
      let inserted: ComponentRecord | undefined;
      plan.push({
        command: {
          kind: "insertComponent",
          entity: entityRef(declared.entity),
          component: declared.component,
          fields: writes(fields),
          adopt: true,
        },
        applied: (batch) => {
          const entity = this.records.entities.get(declared.entity);
          if (!entity) throw new Error("Missing declaration entity");
          inserted = {
            description: declared,
            entity,
            serial: this.nextSerial++,
            fields: new Map(
              [...fields].map(([offset, value]) => [
                offset,
                acknowledgedValue(value, batch),
              ]),
            ),
            properties: {},
            declared: Object.keys(properties).length ? undefined : resolved,
          };
          this.records.components.set(declared.identity, inserted);
          this.records.reacknowledged.add(declared.identity);
        },
      });
      const names = Object.keys(properties);
      names.forEach((name, index) =>
        plan.push({
          command:
            properties[name] === null
              ? {
                  kind: "removeDynamicProperty",
                  entity: entityRef(declared.entity),
                  component: declared.component,
                  name,
                }
              : {
                  kind: "setDynamicProperty",
                  entity: entityRef(declared.entity),
                  component: declared.component,
                  name,
                  value: properties[name]!,
                },
          applied: () => {
            if (!inserted) return;
            inserted.properties[name] = properties[name]!;
            if (index === names.length - 1) inserted.declared = resolved;
          },
        }),
      );
    }
  }
}
