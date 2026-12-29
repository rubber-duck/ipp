import { Signal } from "../signals.js";
import { sampleBindings, type BoundField } from "./field-bindings.js";
import {
  declarationFields,
  type DeclarationFieldValue,
} from "./field-values.js";
import { guiControlNames } from "../gui/fields.js";
import {
  controlCallbackNames,
  type GuiActionListeners,
  type GuiControlListeners,
} from "../gui/callbacks.js";
import type { GuiControlRef } from "../gui/control-ref.js";
import {
  describeAttachedWorld,
  type AttachedWorldDescription,
} from "../composition/attached-world.js";
import {
  ANIMATION_ASSET_HOST_TYPE,
  SHADER_ASSET_HOST_TYPE,
  isAssetReference,
  byteSignature,
  type AssetDescription,
  type AssetProps,
  type ShaderAssetProps,
} from "../assets/declarations.js";
import { isShader, shaderProps, describeShader } from "../shaders.js";
import type { ReactWorldClient } from "./world-client.js";
import {
  FieldKind,
  inferDynamicValue,
  encodeShaderDefinition,
} from "@ipp/client";
import { componentNames, type ReactWorldComponentType } from "../components.js";
import {
  sameDeclarationProps,
  sameListeners,
  sameShape,
  type ComponentShape,
} from "./tree-equality.js";
import type {
  ReactWorldFieldValue,
  ReactWorldElementProps,
  ReactWorldInstance,
  ReactEntityDescription,
  ReactComponentDescription,
} from "./tree.js";
import { DeclarationValidation } from "./validation.js";

/** Per-instance declarations and asset encodings shared by full and incremental descriptions. */
export class WorldDeclarations {
  readonly validation: DeclarationValidation;
  private readonly sources = new WeakMap<ReactWorldInstance, BoundField[]>();
  hasBindings = false;

  bindings(instance: ReactWorldInstance) {
    return this.sources.get(instance);
  }

  private nextAssetVersion = 1;
  private readonly entityDescriptions = new WeakMap<
    ReactWorldInstance,
    {
      props: ReactWorldElementProps;
      parent: number | undefined;
      description: ReactEntityDescription;
    }
  >();
  private readonly componentDescriptions = new WeakMap<
    ReactWorldInstance,
    {
      props: ReactWorldElementProps;
      structure: ComponentShape;
      description: ReactComponentDescription;
    }
  >();
  private readonly attachmentDescriptions = new WeakMap<
    ReactWorldInstance,
    { props: ReactWorldElementProps; description: AttachedWorldDescription }
  >();
  private readonly assetEncodings = new WeakMap<
    ReactWorldInstance,
    {
      inputs: readonly unknown[];
      bytes: Uint8Array<ArrayBuffer>;
      signature: string;
      version: number;
    }
  >();

  constructor(private readonly client: ReactWorldClient) {
    this.validation = new DeclarationValidation(client);
  }

  cachedComponent(
    instance: ReactWorldInstance,
  ): ReactComponentDescription | undefined {
    return this.componentDescriptions.get(instance)?.description;
  }

  private encodedAsset(
    instance: ReactWorldInstance,
    inputs: readonly unknown[],
    encode: () => Uint8Array<ArrayBuffer>,
  ) {
    const previous = this.assetEncodings.get(instance);
    if (
      previous &&
      inputs.length === previous.inputs.length &&
      inputs.every((value, index) => Object.is(value, previous.inputs[index]))
    )
      return previous;
    const encoded = encode();
    if (!(encoded instanceof Uint8Array))
      throw new Error("Asset encoder must return Uint8Array synchronously");
    // A fresh encoder (often an inline JSX function) must still run. Compare
    // its output with our owned snapshot before copying and constructing a
    // large exact signature. Never retain the caller's mutable byte view.
    if (previous && sameBytes(previous.bytes, encoded)) {
      previous.inputs = inputs;
      return previous;
    }
    const bytes = new Uint8Array(encoded);
    const result = {
      inputs,
      bytes,
      signature: byteSignature(bytes),
      version: this.nextAssetVersion++,
    };
    this.assetEncodings.set(instance, result);
    return result;
  }

  describeEntity(
    instance: ReactWorldInstance,
    parent: number | undefined,
  ): ReactEntityDescription {
    const props = instance.props;
    const cached = this.entityDescriptions.get(instance);
    if (cached?.props === props && cached.parent === parent)
      return cached.description;
    this.validation.validateOnce(instance);
    const symbolicId = (props.id ?? props.bindTo) as string;
    const kind: ReactEntityDescription["kind"] =
      props.id === undefined ? "bound" : "declared";
    const onAction = props.onAction as GuiActionListeners["onAction"];
    const onActionCapture =
      props.onActionCapture as GuiActionListeners["onActionCapture"];
    const previous = cached?.description;
    const description =
      previous &&
      previous.symbolicId === symbolicId &&
      previous.kind === kind &&
      previous.parent === parent &&
      previous.onAction === onAction &&
      previous.onActionCapture === onActionCapture
        ? previous
        : {
            identity: instance.identity,
            symbolicId,
            kind,
            parent,
            onAction,
            onActionCapture,
          };
    this.entityDescriptions.set(instance, { props, parent, description });
    return description;
  }

  /**
   * Describe one component declaration from its own props. Unchanged values
   * keep their field map and property objects, so the commit diff and change
   * detection compare them by identity instead of by value.
   */
  describeComponent(
    instance: ReactWorldInstance,
    parent: number,
  ): { description: ReactComponentDescription; structure: ComponentShape } {
    const props = instance.props;
    const cached = this.componentDescriptions.get(instance);
    let structure = cached?.structure;
    if (
      cached &&
      (cached.props === props || sameDeclarationProps(cached.props, props))
    ) {
      const sources = this.hasBindings && this.sources.get(instance);
      structure = sources
        ? sampleBindings(cached.structure, sources)
        : cached.structure;
      if (
        cached.props === props &&
        structure === cached.structure &&
        cached.description.entity === parent
      )
        return cached;
      this.validation.remember(instance);
    } else {
      this.validation.validateOnce(instance);
      const next = this.componentShape(instance);
      if (!structure || !sameShape(structure, next)) structure = next;
    }
    const name = componentNames[instance.type as ReactWorldComponentType];
    const control = guiControlNames.has(name);
    const controlRef = props.controlRef as GuiControlRef | undefined;
    const controlListeners =
      control || name === "GuiBehavior"
        ? (Object.fromEntries(
            controlCallbackNames
              .filter((key) => props[key] !== undefined)
              .map((key) => [key, props[key]]),
          ) as GuiControlListeners)
        : undefined;
    const previous = cached?.description;
    const description: ReactComponentDescription =
      previous &&
      previous.entity === parent &&
      previous.fields === structure!.fields &&
      previous.properties === structure!.properties &&
      previous.controlRef === controlRef &&
      sameListeners(previous.controlListeners, controlListeners)
        ? previous
        : {
            identity: instance.identity,
            entity: parent,
            component: structure!.component,
            fields: structure!.fields,
            ...(control
              ? { control: true as const, controlRef, controlListeners }
              : controlListeners
                ? { controlRef, controlListeners }
                : {}),
            ...(structure!.properties
              ? { properties: structure!.properties }
              : {}),
          };
    const result = { props, structure: structure!, description };
    this.componentDescriptions.set(instance, result);
    return result;
  }

  private componentShape(instance: ReactWorldInstance): ComponentShape {
    const { type, props } = instance;
    let bindings: BoundField[] | undefined;
    const descriptor = this.validation.descriptor(type);
    const fields = new Map<number, ReactWorldFieldValue>();
    const assetIds: string[] = [];
    let entityReferences = false;
    for (const [name, field] of Object.entries(descriptor.fields)) {
      let value = props[name];
      if (value === undefined) continue;
      if (value instanceof Signal) {
        (bindings ??= []).push({ offset: field.offset, source: value });
        value = value.value;
      }
      if (name === "source" && isAssetReference(value)) {
        fields.set(field.offset, { kind: "asset", value: value.assetId });
        assetIds.push(value.assetId);
        continue;
      }
      if (field.kind === FieldKind.Entity && typeof value === "string") {
        fields.set(field.offset, { kind: "entity-reference", value });
        entityReferences = true;
        continue;
      }
      fields.set(
        field.offset,
        field.kind === FieldKind.String
          ? { kind: "string", value: value as string }
          : field.kind === FieldKind.Bool
            ? { kind: "bool", value: value as boolean }
            : field.kind === FieldKind.Bytes || field.kind === FieldKind.Rows
              ? {
                  kind: field.kind === FieldKind.Rows ? "rows" : "bytes",
                  value: (value as Uint8Array<ArrayBuffer>).slice(),
                }
              : field.kind === FieldKind.U64 || field.kind === FieldKind.Entity
                ? field.kind === FieldKind.Entity
                  ? {
                      kind: "entity",
                      value: { kind: "handle", id: value as bigint },
                    }
                  : { kind: "u64", value: value as bigint }
                : {
                    kind: field.kind === FieldKind.U32 ? "u32" : "f32",
                    value: value as number,
                  },
      );
    }
    for (const write of declarationFields(props.fields)) {
      if (fields.has(write.offset))
        throw new Error("Component prop and FieldWrite overlap");
      if ("asset" in write) assetIds.push(write.asset.assetId);
      fields.set(
        write.offset,
        "asset" in write
          ? { kind: "row-asset", value: write.asset.assetId }
          : (structuredClone(write.value) as DeclarationFieldValue),
      );
    }
    const properties = descriptor.dynamicProperties
      ? Object.fromEntries(
          Object.entries(props)
            .filter(
              ([name, value]) =>
                value !== undefined &&
                ![
                  "ref",
                  "children",
                  "fields",
                  "properties",
                  "controlRef",
                  "fontFallback",
                  "skinFallback",
                  ...controlCallbackNames,
                ].includes(name) &&
                !Object.hasOwn(descriptor.fields, name),
            )
            .map(([name, value]) => [
              name,
              value === null || isAssetReference(value)
                ? value
                : inferDynamicValue(value),
            ])
            .concat(
              Object.entries(
                (props.properties ?? {}) as Record<string, unknown>,
              ).map(([name, value]) => [
                name,
                value === null || isAssetReference(value)
                  ? value
                  : inferDynamicValue(value),
              ]),
            ),
        )
      : undefined;
    for (const value of Object.values(properties ?? {}))
      if (isAssetReference(value)) assetIds.push(value.assetId);
    if (bindings) {
      this.hasBindings = true;
      const previous = this.sources.get(instance);
      if (
        !previous ||
        previous.length !== bindings.length ||
        bindings.some(
          ({ source, offset }, i) =>
            previous[i]!.source !== source || previous[i]!.offset !== offset,
        )
      )
        this.sources.set(instance, bindings);
    } else if (this.hasBindings) this.sources.delete(instance);
    return {
      component: descriptor.id,
      fields,
      properties,
      assetIds,
      entityReferences,
    };
  }

  describeAttachment(
    instance: ReactWorldInstance,
    suspended: boolean,
  ): AttachedWorldDescription {
    let cached = this.attachmentDescriptions.get(instance);
    if (cached?.props !== instance.props) {
      cached = {
        props: instance.props,
        description: describeAttachedWorld(instance.props),
      };
      this.attachmentDescriptions.set(instance, cached);
    }
    return { ...cached.description, suspended };
  }

  /** Describe one asset declaration, encoding it only when its inputs changed. */
  describeAsset(instance: ReactWorldInstance): {
    description: AssetDescription;
    clip: import("@ipp/client").AnimationClipSource | undefined;
  } {
    this.validation.validateOnce(instance);
    const props = instance.props;
    let encoded: ReturnType<WorldDeclarations["encodedAsset"]>;
    let kind: number;
    let clip: import("@ipp/client").AnimationClipSource | undefined;
    if (instance.type === SHADER_ASSET_HOST_TYPE) {
      const shader = props as unknown as ShaderAssetProps;
      const stages = instance.children
        .filter((child) => !child.hidden)
        .map((child) => {
          if (!isShader(child.type))
            throw new Error("ShaderAsset children must be shader stages");
          return { type: child.type, props: shaderProps(child.props) };
        });
      encoded = this.encodedAsset(
        instance,
        [
          encodeShaderDefinition,
          // Parameter and recipe tables are plain data that renders
          // commonly pass as fresh literals; compare them by value.
          JSON.stringify(shader.parameters),
          JSON.stringify(shader.recipe),
          ...stages.flatMap(({ type, props }) => [
            type,
            props.children,
            props.backend,
            props.requiredAttributes,
            props.references,
          ]),
        ],
        () =>
          encodeShaderDefinition(
            describeShader(stages, shader.parameters, shader.recipe),
          ),
      );
      kind = 13;
    } else if (instance.type === ANIMATION_ASSET_HOST_TYPE) {
      if (!this.client.encodeAnimationClip)
        throw new Error("AnimationAsset requires an animation-capable client");
      encoded = this.encodedAsset(
        instance,
        [this.client.encodeAnimationClip, props.clip],
        () =>
          this.client.encodeAnimationClip!(
            props.clip as import("@ipp/client").AnimationClipSource,
          ),
      );
      kind = 10;
      clip = props.clip as import("@ipp/client").AnimationClipSource;
    } else {
      const asset = props as unknown as AssetProps<unknown>;
      encoded = this.encodedAsset(instance, [asset.encode, asset.data], () =>
        asset.encode(asset.data),
      );
      kind = asset.kind;
    }
    const variant = (props.variant ?? 0) as number;
    if (!Number.isInteger(variant) || variant < 0 || variant > 0xffffffff)
      throw new Error("Invalid asset variant");
    return {
      description: {
        identity: instance.identity,
        id: props.id as string,
        kind,
        variant,
        bytes: encoded.bytes,
        signature: encoded.signature,
        version: encoded.version,
      },
      clip,
    };
  }
}

function sameBytes(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}
