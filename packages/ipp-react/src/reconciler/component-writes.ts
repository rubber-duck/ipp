import { isAssetReference } from "../assets/declarations.js";
import {
  copyFields,
  equalField,
  type DeclarationFieldValue,
} from "./field-values.js";
import type { ReactAssetRegistry } from "../assets/registry.js";
import type { ComponentDescriptor, DynamicValue, EntityRef } from "@ipp/client";
import type { ReactWorldClient } from "./world-client.js";
import type {
  ReactComponentDescription,
  ReactWorldFieldValue,
} from "./tree.js";
import { commitCounters } from "./statistics.js";
import type { DeclarationRecords, ComponentRecord } from "./records.js";
import { acknowledgedValue, type PlannedCommand } from "./acknowledgement.js";

type DeclaredWrite = { offset: number; value: DeclarationFieldValue };

function fieldValue(
  value: ReactWorldFieldValue,
  entityRef: (identity: number) => EntityRef,
): DeclarationFieldValue {
  if (value.kind === "asset" || value.kind === "row-asset")
    throw new Error("Unresolved asset reference");
  if (value.kind !== "entity-reference") return value;
  if (typeof value.value === "string")
    throw new Error("Unresolved entity reference");
  return {
    kind: "entity",
    value:
      typeof value.value === "bigint"
        ? { kind: "handle", id: value.value }
        : entityRef(value.value.entity),
  };
}

function hasEntityReference(
  fields: ReadonlyMap<number, ReactWorldFieldValue>,
): boolean {
  for (const value of fields.values())
    if (value.kind === "entity-reference") return true;
  return false;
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
    for (const offset of declared.fields.keys()) {
      const value = declared.fields.get(offset)!;
      if (value.kind !== "row-asset" && value.kind !== "asset") continue;
      fields ??= copyFields(declared.fields);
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
    plan: PlannedCommand[],
    record: ComponentRecord,
    declared: ReactComponentDescription,
    entityRef: (identity: number) => EntityRef,
  ): void {
    // Only unmodified, already resolved fields can pass this identity test.
    // Asset selections and symbolic handles must be resolved again.
    if (
      record.declared === declared.fields &&
      declared.properties === undefined &&
      !hasEntityReference(declared.fields)
    ) {
      record.description = declared;
      return;
    }
    commitCounters.compared++;
    const resolved = this.resolveAssets(declared);
    record.description = declared;

    // Forget omitted props without writing anything back to the World.
    for (const offset of record.fields.keys())
      if (!resolved.has(offset)) record.fields.delete(offset);

    // Keep the common one-field case allocation-light. Multiple changes must
    // be validated together, e.g. a range and both of its bounds.
    let first: DeclaredWrite | undefined;
    let group: DeclaredWrite[] | undefined;
    for (const offset of resolved.keys()) {
      const value = fieldValue(resolved.get(offset)!, entityRef);
      if (equalField(record.fields.get(offset), value)) continue;
      const write = { offset, value };
      if (!first) first = write;
      else (group ??= [first]).push(write);
    }
    const start = plan.length;
    if (first) {
      const field = first;
      const entity = entityRef(declared.entity);
      const component = declared.component;
      plan.push({
        command: group
          ? {
              kind: "insertComponent",
              entity,
              component,
              fields: group,
              adopt: true,
            }
          : { kind: "setField", entity, component, field },
        applied: (batch) => {
          if (group) {
            for (const write of group)
              record.fields.set(
                write.offset,
                acknowledgedValue(write.value, batch),
              );
          } else
            record.fields.set(
              field.offset,
              acknowledgedValue(field.value, batch),
            );
          if (!declared.properties) record.declared = resolved;
        },
      });
    }
    if (!declared.properties) {
      if (!first) record.declared = resolved;
      return;
    }

    const properties = this.declaredProperties(declared);
    for (const [name, value] of Object.entries(properties)) {
      if (
        Object.hasOwn(record.properties, name) &&
        JSON.stringify(record.properties[name]) === JSON.stringify(value)
      )
        continue;
      plan.push({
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
    // The full declaration is acknowledged only after its last property.
    if (plan.length === start) record.declared = resolved;
    else {
      const last = plan[plan.length - 1]!;
      plan[plan.length - 1] = {
        command: last.command,
        applied: (batch, operation) => {
          last.applied!(batch, operation);
          record.declared = resolved;
        },
      };
    }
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
        this.update(plan, record, declared, entityRef);
        continue;
      }
      const resolved = this.resolveAssets(declared);
      const fields: DeclaredWrite[] = [];
      for (const [offset, value] of resolved)
        fields.push({ offset, value: fieldValue(value, entityRef) });
      const properties = this.declaredProperties(declared);
      let inserted: ComponentRecord | undefined;
      plan.push({
        command: {
          kind: "insertComponent",
          entity: entityRef(declared.entity),
          component: declared.component,
          fields,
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
              fields.map(({ offset, value }) => [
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
