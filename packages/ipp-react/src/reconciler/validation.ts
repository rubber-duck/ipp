import { Signal } from "../signals.js";
import { RESOURCES_HOST_TYPE } from "../resources.js";
import { DATA_SOURCE_HOST_TYPE } from "../data/declarations.js";
import { declarationFields } from "./field-values.js";
import { guiControlNames } from "../gui/fields.js";
import {
  controlCallbackNames,
  controlFeedbackCallbackNames,
} from "../gui/callbacks.js";
import { validateControlRef } from "../gui/control-ref.js";
import {
  ANIMATION_HOST_TYPE,
  type AnimationDescription,
} from "../animation/declarations.js";
import {
  ATTACHED_WORLD_HOST_TYPE,
  describeAttachedWorld,
} from "../composition/attached-world.js";
import {
  isAsset,
  ASSET_HOST_TYPE,
  SHADER_ASSET_HOST_TYPE,
  isAssetReference,
} from "../assets/declarations.js";
import { isShader, shaderProps } from "../shaders.js";
import type { ReactWorldClient } from "./world-client.js";
import {
  FieldKind,
  inferDynamicValue,
  type ComponentDescriptor,
  type FieldKind as FieldKindValue,
} from "@ipp/client";
import {
  componentNames,
  reactiveComponents,
  ENTITY_HOST_TYPE,
  CHILDREN_HOST_TYPE,
  ENTITY_LINK_HOST_TYPE,
} from "../components.js";
import { sameDeclarationProps } from "./tree-equality.js";
import type {
  ReactWorldElementType,
  ReactWorldElementProps,
  ReactWorldInstance,
} from "./tree.js";

/** Components whose provider declarations yield to explicit appearance on the entity. */
export const skinFallbackHosts: ReadonlySet<string> = new Set([
  "ipp-gui-skin",
  "ipp-canvas-paint",
  "ipp-custom-material",
  "ipp-plot-callout-style",
  "ipp-plot-axis-paint",
  "ipp-plot-callout-paint",
]);

const bindable: ReadonlySet<string> = new Set(reactiveComponents);

const declarationFieldKinds: ReadonlySet<FieldKindValue> = new Set([
  FieldKind.F32,
  FieldKind.U32,
  FieldKind.U64,
  FieldKind.Entity,
  FieldKind.String,
  FieldKind.Bytes,
  FieldKind.Rows,
  FieldKind.Bool,
]);

/** Validation of authored props and operation availability for one World. */
export class DeclarationValidation {
  readonly components: ReactWorldClient["components"];
  private readonly descriptors = new Map<
    ReactWorldElementType,
    ComponentDescriptor
  >();
  /** The props each instance last validated. */
  private readonly validated = new WeakMap<
    ReactWorldInstance,
    ReactWorldElementProps
  >();

  constructor(readonly client: ReactWorldClient) {
    this.components = client.components;
  }

  remember(instance: ReactWorldInstance): void {
    this.validated.set(instance, instance.props);
  }

  /** Reuse validated props only if all authored fields still match. */
  unchanged(instance: ReactWorldInstance): boolean {
    const previous = this.validated.get(instance);
    if (previous === instance.props) return true;
    if (!previous || !sameDeclarationProps(previous, instance.props))
      return false;
    this.remember(instance);
    return true;
  }

  validateOnce(instance: ReactWorldInstance): void {
    if (this.unchanged(instance)) return;
    this.validate(instance.type, instance.props);
    this.remember(instance);
  }

  validate(type: ReactWorldElementType, props: ReactWorldElementProps): void {
    if (type === DATA_SOURCE_HOST_TYPE) {
      if (
        typeof props.name !== "string" ||
        !props.name ||
        !["borrowed", "producer"].includes(props.ownership as string)
      )
        throw new Error("DataSource requires a name and explicit ownership");
      if (
        props.ownership === "producer" &&
        (!props.datasets ||
          !["buffer", "streaming"].includes(props.kind as string) ||
          !Array.isArray(props.schema))
      )
        throw new Error(
          "Producer DataSource requires datasets, kind and schema",
        );
      return;
    }
    if (type === ATTACHED_WORLD_HOST_TYPE) {
      describeAttachedWorld(props);
      return;
    }
    if (props.ref != null) throw new Error("Remote refs are not supported yet");
    if (type === ANIMATION_HOST_TYPE) {
      this.requireOperation("animation");
      if (
        !this.client.createAnimationController ||
        !this.client.updateAnimationController ||
        !this.client.deleteAnimationController ||
        !this.client.controlAnimationController ||
        !this.client.onPlaybackEvent
      )
        throw new Error("Animation requires an animation-capable client");
      if (
        props.onPlaybackEvent !== undefined &&
        typeof props.onPlaybackEvent !== "function"
      )
        throw new Error("Animation onPlaybackEvent must be a function");
      for (const key of Object.keys(props))
        if (
          ![
            "source",
            "target",
            "bindings",
            "speed",
            "looping",
            "transition",
            "autoPlay",
            "playing",
            "onPlaybackEvent",
            "mailbox",
          ].includes(key)
        )
          throw new Error(`Unsupported Animation prop: ${key}`);
      return;
    }
    if (isAsset(type)) {
      if (typeof props.id !== "string" || !props.id)
        throw new Error("Asset requires a nonempty id");
      if (
        type === ASSET_HOST_TYPE &&
        (typeof props.encode !== "function" ||
          !Number.isInteger(props.kind) ||
          (props.kind as number) <= 0 ||
          (props.kind as number) > 65535)
      )
        throw new Error("Asset requires a kind and synchronous encoder");
      if (
        type === SHADER_ASSET_HOST_TYPE &&
        (!props.recipe || !props.parameters)
      )
        throw new Error(
          "ShaderAsset requires explicit recipe and parameter types",
        );
      return;
    }
    if (isShader(type)) {
      shaderProps(props);
      return;
    }
    if (type === ENTITY_HOST_TYPE) {
      const owns = props.id !== undefined;
      const binds = props.bindTo !== undefined;
      const target = owns ? props.id : props.bindTo;
      if (owns === binds || typeof target !== "string" || target.length === 0) {
        throw new Error("Entity requires exactly one nonempty id or bindTo");
      }
      for (const key of Object.keys(props)) {
        if (
          ![
            "id",
            "bindTo",
            "children",
            "ref",
            "onAction",
            "onActionCapture",
          ].includes(key)
        ) {
          throw new Error(`Unsupported Entity prop: ${key}`);
        }
      }
      for (const key of ["onAction", "onActionCapture"] as const)
        if (props[key] !== undefined && typeof props[key] !== "function")
          throw new Error(`${key} must be a callback`);
      return;
    }
    if (type === RESOURCES_HOST_TYPE) {
      for (const key of Object.keys(props))
        if (key !== "children")
          throw new Error(`Unsupported Resources prop: ${key}`);
      return;
    }
    if (type === CHILDREN_HOST_TYPE) {
      this.requireOperation("entityLinks");
      for (const key of Object.keys(props)) {
        if (!["children", "ref"].includes(key))
          throw new Error(`Unsupported Children prop: ${key}`);
      }
      return;
    }
    if (type === ENTITY_LINK_HOST_TYPE) {
      this.requireOperation("entityLinks");
      for (const key of Object.keys(props))
        if (!["parent", "before", "ref"].includes(key))
          throw new Error(`Unsupported EntityLink prop: ${key}`);
      for (const key of ["parent", "before"] as const) {
        const value = props[key];
        if (key === "before" && value === undefined) continue;
        if (
          value !== null &&
          typeof value !== "bigint" &&
          !(typeof value === "string" && value.length > 0)
        )
          throw new Error(
            `EntityLink.${key} must be an Entity reference or null`,
          );
      }
      return;
    }
    const descriptor = this.descriptor(type);
    const name = componentNames[type];
    // Every control receives context requests and feedback.
    const roleCallbacks: readonly string[] =
      name === "GuiButton"
        ? ["onPress", "onSelectedChange"]
        : name === "GuiCheckbox"
          ? ["onToggle"]
          : name === "GuiSlider"
            ? ["onScalarCommit"]
            : name === "GuiColor"
              ? ["onColorCommit"]
              : name === "GuiTextInput"
                ? [
                    "onTextCommit",
                    "onScalarCommit",
                    "onSubmit",
                    "onReject",
                    "onDiscard",
                  ]
                : name === "GuiScrollView" || name === "GuiVirtualList"
                  ? ["onRangeChange", "onScroll"]
                  : name === "GuiBehavior"
                    ? ["onVisibleChange"]
                    : [];
    const supportedCallbacks = guiControlNames.has(name)
      ? [...roleCallbacks, "onContextMenu", ...controlFeedbackCallbackNames]
      : roleCallbacks;
    for (const key of controlCallbackNames) {
      if (props[key] === undefined) continue;
      if (!supportedCallbacks.includes(key) || typeof props[key] !== "function")
        throw new Error(`Unsupported ${name} callback: ${key}`);
    }
    declarationFields(props.fields);
    if (props.properties !== undefined) {
      if (
        !descriptor.dynamicProperties ||
        typeof props.properties !== "object" ||
        props.properties === null ||
        Array.isArray(props.properties)
      )
        throw new Error("Named properties require a dynamic component");
      for (const [name, value] of Object.entries(props.properties)) {
        if (!/^[A-Za-z_][A-Za-z_0-9]*$/.test(name))
          throw new Error(`Invalid dynamic property name: ${name}`);
        if (value !== null && !isAssetReference(value))
          inferDynamicValue(value);
      }
    }
    if (props.controlRef !== undefined) {
      if (!guiControlNames.has(name) && name !== "GuiBehavior")
        throw new Error("Only controls accept control refs");
      validateControlRef(props.controlRef);
      if (
        props.controlRef &&
        (!this.client.inspectPage || !this.client.watchLifecycle)
      )
        throw new Error("Control refs require the ordinary GUI client");
      if (props.controlRef) this.requireLifecyclePublisher("Control refs");
    }
    for (const key of Object.keys(props)) {
      // React controls author a fallback reference, resolved before submission.
      // This is declaration metadata, never a runtime component field.
      if (
        ((skinFallbackHosts.has(type) && key === "skinFallback") ||
          (name === "GuiFont" && key === "fontFallback")) &&
        props[key] === true
      )
        continue;
      if (
        [
          "ref",
          "children",
          "fields",
          "properties",
          "controlRef",
          ...supportedCallbacks,
        ].includes(key)
      )
        continue;
      const field = Object.hasOwn(descriptor.fields, key)
        ? descriptor.fields[key]
        : undefined;
      if (!field) {
        if (!descriptor.dynamicProperties || key === "children")
          throw new Error(`Unsupported ${name} prop: ${key}`);
        if (!/^[A-Za-z_][A-Za-z_0-9]*$/.test(key))
          throw new Error(`Invalid dynamic property name: ${key}`);
        if (
          props[key] !== undefined &&
          props[key] !== null &&
          !isAssetReference(props[key])
        )
          inferDynamicValue(props[key]);
        continue;
      }
      let value = props[key];
      if (value instanceof Signal) {
        if (
          !bindable.has(name) ||
          key === "source" ||
          field.kind === FieldKind.U64 ||
          field.kind === FieldKind.Entity ||
          field.kind === FieldKind.Bytes ||
          field.kind === FieldKind.Rows
        )
          throw new Error(`${name}.${key} does not accept field bindings`);
        value = value.value;
      }
      const valid =
        value === undefined ||
        (key === "source" && isAssetReference(value)) ||
        (field.kind === FieldKind.Entity &&
          typeof value === "string" &&
          value.length > 0) ||
        (field.kind === FieldKind.Bytes || field.kind === FieldKind.Rows
          ? value instanceof Uint8Array
          : typeof value ===
            (field.kind === FieldKind.String
              ? "string"
              : field.kind === FieldKind.Bool
                ? "boolean"
                : field.kind === FieldKind.U64 ||
                    field.kind === FieldKind.Entity
                  ? "bigint"
                  : "number"));
      if (!valid) {
        const expected =
          field.kind === FieldKind.Bytes
            ? "Uint8Array"
            : field.kind === FieldKind.String
              ? "string"
              : field.kind === FieldKind.Bool
                ? "boolean"
                : field.kind === FieldKind.U64 ||
                    field.kind === FieldKind.Entity
                  ? "bigint"
                  : "number";
        throw new Error(`${name}.${key} must be a ${expected} or undefined`);
      }
    }
  }

  requireLifecyclePublisher(feature: string): void {
    if (
      this.client.manifest &&
      !this.client.manifest.systems.includes("ipp.lifecycle-publisher")
    )
      throw new Error(`${feature} require the selected lifecycle publisher`);
  }

  requireOperation(
    operation: NonNullable<ReactWorldClient["manifest"]>["operations"][number],
  ): void {
    if (
      this.client.manifest &&
      !this.client.manifest.operations.includes(operation)
    )
      throw new Error(`This World does not select ${operation}`);
  }

  descriptor(type: ReactWorldElementType): ComponentDescriptor {
    const cached = this.descriptors.get(type);
    if (cached) return cached;
    if (
      type === DATA_SOURCE_HOST_TYPE ||
      type === ATTACHED_WORLD_HOST_TYPE ||
      type === ANIMATION_HOST_TYPE ||
      isAsset(type) ||
      isShader(type) ||
      type === ENTITY_HOST_TYPE ||
      type === RESOURCES_HOST_TYPE ||
      type === CHILDREN_HOST_TYPE ||
      type === ENTITY_LINK_HOST_TYPE ||
      !Object.hasOwn(componentNames, type)
    )
      throw new Error(`Unsupported element: ${type}`);
    const name = componentNames[type];
    const descriptor = this.components[name];
    if (!descriptor) throw new Error(`This runtime does not support ${name}`);
    if (
      this.client.manifest &&
      !this.client.manifest.components.includes(descriptor.id)
    )
      throw new Error(`This World does not select ${name}`);
    if (
      Object.values(descriptor.fields).some(
        (field) => !declarationFieldKinds.has(field.kind),
      )
    )
      throw new Error(`Unsupported ${name} field kind`);
    this.descriptors.set(type, descriptor);
    return descriptor;
  }

  /** Reject animation bindings this World cannot evaluate. */
  checkAnimation(animation: AnimationDescription): void {
    for (const binding of animation.bindings) {
      if (binding.property.entityLink) this.requireOperation("entityLinks");
      if (binding.property.joints) this.requireOperation("jointAnimation");
      const component = binding.property.component;
      if (
        component !== undefined &&
        this.client.manifest &&
        !this.client.manifest.components.includes(component)
      )
        throw new Error(
          `This World does not select animation component ${component}`,
        );
    }
  }
}
