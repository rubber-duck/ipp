import { RESOURCES_HOST_TYPE } from "../resources.js";
import {
  DATA_SOURCE_HOST_TYPE,
  type DataSourceDescription,
  type DataSourceProps,
} from "../data/declarations.js";
import {
  controlFeedbackCallbackNames,
  controlValueCallbackNames,
} from "../gui/callbacks.js";
import {
  ANIMATION_HOST_TYPE,
  type AnimationProps,
  type AnimationMailbox,
} from "../animation/declarations.js";
import { describeAnimation } from "../animation/description.js";
import type { ReactEntityReference } from "./entity-references.js";
import {
  ATTACHED_WORLD_HOST_TYPE,
  type AttachedWorldDescription,
} from "../composition/attached-world.js";
import {
  isAsset,
  ASSET_HOST_TYPE,
  SHADER_ASSET_HOST_TYPE,
  type AssetDescription,
} from "../assets/declarations.js";
import { isShader } from "../shaders.js";
import {
  componentNames,
  ENTITY_HOST_TYPE,
  CHILDREN_HOST_TYPE,
  ENTITY_LINK_HOST_TYPE,
} from "../components.js";
import {
  resolvedFields,
  resourceSignature,
  sameComponent,
  sameEach,
  sameEntity,
  sameLink,
  type ComponentShape,
} from "./tree-equality.js";
import type {
  ReactWorldInstance,
  ReactEntityDescription,
  ReactComponentDescription,
  ReactEntityLinkDescription,
  ReactWorldDescription,
} from "./tree.js";
import type { WorldDeclarations } from "./declarations.js";
import { commitCounters } from "./statistics.js";
import { skinFallbackHosts } from "./validation.js";

/**
 * A render declares two `<Entity id>` nodes with the same symbolic id. Like
 * other invalid trees, the render is rejected locally before anything is
 * sent. An id may still move to another node across renders.
 */
export class ReactWorldDuplicateEntityError extends Error {
  constructor(readonly symbolicId: string) {
    super(`Duplicate Entity id: ${symbolicId}`);
    this.name = "ReactWorldDuplicateEntityError";
  }
}

/** Where the last full describe placed an instance. */
type InstanceRole =
  | {
      readonly kind: "entity" | "component" | "asset" | "attachment";
      readonly index: number;
    }
  | {
      readonly kind: "animation";
      readonly index: number;
      readonly parent: number | undefined;
    }
  | { readonly kind: "stage"; readonly asset: ReactWorldInstance }
  | { readonly kind: "placement" }
  | { readonly kind: "data-source" };

/** The last description and what describing a commit's changes needs of it. */
export interface DescribedTree {
  readonly revision: number;
  readonly description: ReactWorldDescription;
  readonly resources: string;
  /** Each instance the last full describe visited. */
  readonly roles: ReadonlyMap<ReactWorldInstance, InstanceRole>;
  readonly assetIds: ReadonlySet<string>;
  readonly animationAssets: ReadonlyMap<
    string,
    { kind: number; clip?: import("@ipp/client").AnimationClipSource }
  >;
  readonly reference: (value: string | bigint) => ReactEntityReference;
}

/** Full structural traversal and retained presentation state of this React tree. */
export class TreeDescriptionBuilder {
  private readonly retainedGates = new Set<number>();
  private readonly hiddenInstances = new WeakSet<ReactWorldInstance>();

  constructor(private readonly declarations: WorldDeclarations) {}

  isHidden(instance: ReactWorldInstance): boolean {
    return this.hiddenInstances.has(instance);
  }

  describe(
    children: readonly ReactWorldInstance[],
    previous: DescribedTree | undefined,
  ): DescribedTree {
    const { declarations } = this;
    const { validation } = declarations;
    const { client } = validation;
    const roles = new Map<ReactWorldInstance, InstanceRole>();
    const attachments: AttachedWorldDescription[] = [];
    const explicitSkins = new Set<string>();
    const skinOwners = new Map<number, string>();
    const pending = children.toReversed().map((instance) => ({
      instance,
      hidden: false,
      entity: undefined as string | undefined,
    }));
    while (pending.length) {
      const { instance, hidden, entity } = pending.pop()!;
      const suspended = hidden || instance.hidden;
      const owner =
        instance.type === ENTITY_HOST_TYPE
          ? ((instance.props.id ?? instance.props.bindTo) as string)
          : entity;
      if (instance.type === ENTITY_HOST_TYPE && owner)
        skinOwners.set(instance.identity, owner);
      if (
        owner &&
        skinFallbackHosts.has(instance.type) &&
        !instance.props.skinFallback
      )
        explicitSkins.add(`${owner}:${instance.type}`);
      if (instance.type === ATTACHED_WORLD_HOST_TYPE) {
        commitCounters.described++;
        roles.set(instance, { kind: "attachment", index: attachments.length });
        attachments.push(declarations.describeAttachment(instance, suspended));
      } else
        for (const child of instance.children.toReversed())
          pending.push({ instance: child, hidden: suspended, entity: owner });
    }
    const dataSources: DataSourceDescription[] = [];
    const sourceNames = new Set<string>();
    const assets: AssetDescription[] = [];
    const animationNodes: {
      instance: ReactWorldInstance;
      parent: number | undefined;
    }[] = [];
    const animationClips = new Map<
      string,
      import("@ipp/client").AnimationClipSource
    >();
    const entities: ReactEntityDescription[] = [];
    const hiddenEntities = new Map<number, boolean>();
    const components: ReactComponentDescription[] = [];
    const shapes: ComponentShape[] = [];
    const unresolvedLinks: (Omit<
      ReactEntityLinkDescription,
      "parent" | "before"
    > & {
      parent: ReactEntityReference | string | null;
      before: ReactEntityReference | string | null;
    })[] = [];
    const precedingChildren = new Map<
      number,
      (typeof unresolvedLinks)[number]
    >();
    const visit = (
      instance: ReactWorldInstance,
      parent?: number,
      hierarchyParent?: number,
      inheritedHidden = false,
    ): void => {
      const hidden = inheritedHidden || instance.hidden;
      if (hidden) this.hiddenInstances.add(instance);
      else this.hiddenInstances.delete(instance);
      if (
        instance.hidden &&
        !inheritedHidden &&
        parent !== undefined &&
        instance.type !== ENTITY_HOST_TYPE &&
        instance.type !== RESOURCES_HOST_TYPE &&
        !isAsset(instance.type) &&
        instance.type !== ATTACHED_WORLD_HOST_TYPE
      )
        throw new Error(
          "Suspense requires a complete Entity presentation boundary; partial-owner hiding is unsupported",
        );
      if (instance.type === ATTACHED_WORLD_HOST_TYPE) {
        return;
      }
      commitCounters.described++;
      const props = instance.props;
      if (instance.type === DATA_SOURCE_HOST_TYPE) {
        validation.validateOnce(instance);
        roles.set(instance, { kind: "data-source" });
        const source = props as unknown as DataSourceProps;
        if (sourceNames.has(source.name))
          throw new Error(`Duplicate DataSource name: ${source.name}`);
        sourceNames.add(source.name);
        const captured: DataSourceProps =
          source.ownership === "borrowed"
            ? { name: source.name, ownership: "borrowed" }
            : {
                ...source,
                schema: source.schema.map((column) => ({ ...column })),
              };
        dataSources.push({
          identity: instance.identity,
          props: captured,
          signature: JSON.stringify(
            [source.name, source.ownership, source.kind, source.schema],
            (_, value) => (typeof value === "bigint" ? String(value) : value),
          ),
        });
        for (const child of instance.children)
          visit(child, parent, hierarchyParent, hidden);
        return;
      }
      if (instance.type === ANIMATION_HOST_TYPE) {
        validation.validateOnce(instance);
        if (instance.children.length)
          throw new Error("Animation cannot contain declarations");
        roles.set(instance, {
          kind: "animation",
          index: animationNodes.length,
          parent,
        });
        animationNodes.push({ instance, parent });
        return;
      }
      if (isAsset(instance.type)) {
        const { description, clip } = declarations.describeAsset(instance);
        if (clip) animationClips.set(description.id, clip);
        roles.set(instance, { kind: "asset", index: assets.length });
        if (instance.type === SHADER_ASSET_HOST_TYPE)
          for (const child of instance.children)
            if (!child.hidden)
              roles.set(child, { kind: "stage", asset: instance });
        assets.push(description);
        if (instance.type === ASSET_HOST_TYPE)
          for (const child of instance.children)
            visit(child, parent, hierarchyParent, hidden);
        return;
      }
      if (isShader(instance.type)) {
        validation.validateOnce(instance);
        throw new Error("Shader declarations must be children of ShaderAsset");
      }
      if (instance.type === RESOURCES_HOST_TYPE) {
        validation.validateOnce(instance);
        roles.set(instance, { kind: "placement" });
        for (const child of instance.children) {
          if (
            child.type !== ENTITY_HOST_TYPE &&
            child.type !== RESOURCES_HOST_TYPE &&
            !isAsset(child.type) &&
            child.type !== DATA_SOURCE_HOST_TYPE &&
            child.type !== ATTACHED_WORLD_HOST_TYPE
          )
            throw new Error(
              "Resources must contain explicit Entity or resource declarations",
            );
          visit(child, parent, undefined, hidden);
        }
        return;
      }
      if (hierarchyParent !== undefined && instance.type !== ENTITY_HOST_TYPE)
        throw new Error("Children must contain Entity declarations");
      if (instance.type === CHILDREN_HOST_TYPE) {
        validation.validateOnce(instance);
        if (parent === undefined)
          throw new Error("Children must be inside an Entity");
        roles.set(instance, { kind: "placement" });
        for (const child of instance.children) {
          if (child.type === RESOURCES_HOST_TYPE) {
            visit(child, parent, undefined, hidden);
            continue;
          }
          if (child.type !== ENTITY_HOST_TYPE)
            throw new Error("Children must contain Entity declarations");
          const preceding = precedingChildren.get(parent);
          if (preceding) preceding.before = { entity: child.identity };
          const link = {
            identity: -child.identity,
            entity: child.identity,
            parent: { entity: parent },
            before: null,
          };
          unresolvedLinks.push(link);
          precedingChildren.set(parent, link);
          visit(child, parent, parent, hidden);
        }
        return;
      }
      if (instance.type === ENTITY_HOST_TYPE) {
        roles.set(instance, { kind: "entity", index: entities.length });
        const entity = declarations.describeEntity(instance, parent);
        entities.push(
          hidden
            ? { ...entity, onAction: undefined, onActionCapture: undefined }
            : entity,
        );
        hiddenEntities.set(instance.identity, hidden);
        for (const child of instance.children)
          visit(child, instance.identity, undefined, hidden);
        return;
      }
      if (instance.type === ENTITY_LINK_HOST_TYPE) {
        validation.validateOnce(instance);
        if (parent === undefined)
          throw new Error("EntityLink must be inside an Entity");
        roles.set(instance, { kind: "placement" });
        unresolvedLinks.push({
          identity: instance.identity,
          entity: parent,
          parent: props.parent as string | bigint | null,
          before: (props.before ?? null) as string | bigint | null,
        });
        return;
      }
      if (parent === undefined) {
        validation.validateOnce(instance);
        throw new Error(
          `${componentNames[instance.type]} must be inside an Entity`,
        );
      }
      if (
        skinFallbackHosts.has(instance.type) &&
        props.skinFallback &&
        explicitSkins.has(`${skinOwners.get(parent)}:${instance.type}`)
      )
        return;
      const { description, structure } = declarations.describeComponent(
        instance,
        parent,
      );
      for (const child of instance.children) {
        if (!child.hidden && !isAsset(child.type))
          throw new Error(
            "Component children must be Asset declarations; shader stages require ShaderAsset",
          );
        visit(child, parent, undefined, hidden);
      }
      roles.set(instance, { kind: "component", index: components.length });
      components.push(
        hidden
          ? {
              ...description,
              control: undefined,
              controlRef: undefined,
              controlListeners: undefined,
            }
          : description,
      );
      shapes.push(structure);
    };
    for (const child of children) visit(child);

    // One node per created or adopted entity; `bindTo` only refers to one.
    // Checked before references and links, which would report the same
    // mistake less precisely.
    const declared = new Set<string>();
    for (const entity of entities) {
      if (entity.kind !== "declared") continue;
      if (declared.has(entity.symbolicId))
        throw new ReactWorldDuplicateEntityError(entity.symbolicId);
      declared.add(entity.symbolicId);
    }

    const guiActions = entities.some(
      (entity) => entity.onAction || entity.onActionCapture,
    );
    const guiEffects =
      guiActions ||
      components.some(
        (component) =>
          component.controlListeners?.onPress ||
          component.controlListeners?.onSubmit ||
          component.controlListeners?.onReject ||
          component.controlListeners?.onDiscard ||
          component.controlListeners?.onContextMenu,
      );
    const guiValues =
      (guiActions &&
        components.some((component) => component.controlListeners)) ||
      components.some(
        (component) =>
          component.controlListeners &&
          controlValueCallbackNames.some(
            (name) => component.controlListeners![name],
          ),
      );
    const guiFeedback = components.some((component) =>
      controlFeedbackCallbackNames.some(
        (name) => component.controlListeners?.[name],
      ),
    );
    if (guiEffects || guiValues || guiFeedback)
      validation.requireOperation("gui");
    if ((guiEffects || guiFeedback) && !client.subscribeGuiEffects)
      throw new Error(
        "GUI callbacks require the ordinary GUI observation client",
      );
    if (guiValues) {
      if (!client.watchLifecycle)
        throw new Error("GUI value callbacks require lifecycle watches");
      validation.requireLifecyclePublisher("GUI value callbacks");
    }

    const ids = new Set<string>();
    for (const asset of assets) {
      if (ids.has(asset.id)) throw new Error(`Duplicate asset id: ${asset.id}`);
      ids.add(asset.id);
    }
    for (const shape of shapes)
      for (const id of shape.assetIds)
        if (!ids.has(id)) throw new Error(`Unknown asset id: ${id}`);
    const symbolic = new Map<string, number[]>();
    const symbols = new Map(
      entities.map((entity) => [entity.identity, entity.symbolicId]),
    );
    for (const entity of entities) {
      const matches = symbolic.get(entity.symbolicId);
      if (matches) matches.push(entity.identity);
      else symbolic.set(entity.symbolicId, [entity.identity]);
    }
    const reference = (value: string | bigint): ReactEntityReference => {
      if (typeof value === "bigint") return value;
      const matches = symbolic.get(value);
      if (matches?.length !== 1)
        throw new Error(`Reference must identify one scene Entity: ${value}`);
      return { entity: matches[0]! };
    };
    for (let index = 0; index < components.length; index++) {
      const shape = shapes[index]!;
      if (shape.entityReferences)
        components[index] = {
          ...components[index]!,
          fields: resolvedFields(shape, reference),
        };
    }
    const animationAssets = new Map(
      assets.map((asset) => [
        asset.id,
        {
          kind: asset.kind,
          ...(animationClips.has(asset.id)
            ? { clip: animationClips.get(asset.id)! }
            : {}),
        },
      ]),
    );
    const animations = animationNodes.map(({ instance, parent }) =>
      describeAnimation(
        instance.identity,
        instance.props as unknown as AnimationProps & {
          mailbox: AnimationMailbox;
        },
        parent,
        entities,
        animationAssets,
      ),
    );
    for (const animation of animations) validation.checkAnimation(animation);
    // Declarations sharing a symbolic id reach one entity, so at most one of
    // them may place it.
    const parented = new Set<string>();
    const links = unresolvedLinks.map((link): ReactEntityLinkDescription => {
      const symbol = symbols.get(link.entity)!;
      if (parented.has(symbol))
        throw new Error(
          "Children or EntityLink conflicts with another link declaration",
        );
      parented.add(symbol);
      return {
        ...link,
        parent:
          typeof link.parent === "string"
            ? reference(link.parent)
            : link.parent,
        before:
          typeof link.before === "string"
            ? reference(link.before)
            : link.before,
      };
    });

    // Font fallback is contextual declaration metadata, not a second field store.
    // Resolve declared native ancestry; JSX entity nesting alone has no link.
    const explicitFonts = new Set<string>();
    const fallbackFonts = new Set<number>();
    for (const [instance, role] of roles) {
      if (role.kind !== "component" || instance.type !== "ipp-gui-font")
        continue;
      const component = components[role.index]!;
      if (instance.props.fontFallback) fallbackFonts.add(component.identity);
      else explicitFonts.add(symbols.get(component.entity)!);
    }
    const nativeParents = new Map<string, string>();
    for (const link of links) {
      if (link.parent && typeof link.parent === "object")
        nativeParents.set(
          symbols.get(link.entity)!,
          symbols.get(link.parent.entity)!,
        );
    }
    const covered = (entity: number): boolean => {
      let symbol: string | undefined = symbols.get(entity);
      const visited = new Set<string>();
      while (symbol && !visited.has(symbol)) {
        if (explicitFonts.has(symbol)) return true;
        visited.add(symbol);
        symbol = nativeParents.get(symbol);
      }
      return false;
    };
    const filtered = components.filter(
      (component) =>
        !fallbackFonts.has(component.identity) || !covered(component.entity),
    );
    if (filtered.length !== components.length) {
      components.splice(0, components.length, ...filtered);
      const indices = new Map(
        components.map((component, index) => [component.identity, index]),
      );
      for (const [instance, role] of roles) {
        if (role.kind !== "component") continue;
        const index = indices.get(instance.identity);
        if (index === undefined) roles.delete(instance);
        else roles.set(instance, { kind: "component", index });
      }
    }

    const hiddenSymbols = new Set(
      entities
        .filter((entity) => hiddenEntities.get(entity.identity))
        .map((entity) => entity.symbolicId),
    );
    const nativeHiddenAncestor = (symbol: string): boolean => {
      const visited = new Set<string>();
      let parent = nativeParents.get(symbol);
      while (parent && !visited.has(parent)) {
        if (hiddenSymbols.has(parent)) return true;
        visited.add(parent);
        parent = nativeParents.get(parent);
      }
      return false;
    };
    const gate = validation.components.PresentationGate;
    const gateDeclarations = new Map<
      string,
      { component: ReactComponentDescription; index: number }[]
    >();
    if (gate)
      for (const [index, component] of components.entries()) {
        if (component.component !== gate.id) continue;
        const symbol = symbols.get(component.entity)!;
        const entries = gateDeclarations.get(symbol) ?? [];
        entries.push({ component, index });
        gateDeclarations.set(symbol, entries);
      }
    for (const entity of entities) {
      const hidden =
        hiddenEntities.get(entity.identity)! &&
        !nativeHiddenAncestor(entity.symbolicId);
      if (hidden) this.retainedGates.add(entity.identity);
      if (!this.retainedGates.has(entity.identity)) continue;
      if (!gate)
        throw new Error(
          "Retained presentation requires PresentationGate support",
        );
      const matches = gateDeclarations.get(entity.symbolicId) ?? [];
      if (matches.length) {
        for (const { component, index } of matches)
          components[index] = {
            ...component,
            fields: new Map([
              ...component.fields,
              [
                gate.fields.open!.offset,
                hidden
                  ? { kind: "bool", value: false }
                  : (component.fields.get(gate.fields.open!.offset) ?? {
                      kind: "bool",
                      value: true,
                    }),
              ],
            ]),
          };
      } else {
        if (entity.kind === "bound")
          throw new Error(
            "Suspense on bindTo requires an explicit PresentationGate boundary",
          );
        components.push({
          identity: -entity.identity,
          entity: entity.identity,
          component: gate.id,
          managedGate: true,
          fields: new Map([
            [gate.fields.open!.offset, { kind: "bool", value: !hidden }],
          ]),
        });
      }
    }
    for (const identity of this.retainedGates)
      if (!hiddenEntities.has(identity)) this.retainedGates.delete(identity);

    const resources = resourceSignature(assets, animations, dataSources);
    let revision = previous?.revision ?? 0;
    if (
      !previous ||
      previous.resources !== resources ||
      !sameEach(
        previous.description.dataSources ?? [],
        dataSources,
        (a, b) => a.props.datasets === b.props.datasets,
      ) ||
      !sameEach(previous.description.entities, entities, sameEntity) ||
      !sameEach(previous.description.components, components, sameComponent) ||
      !sameEach(previous.description.links, links, sameLink)
    )
      revision++;
    const description: ReactWorldDescription = {
      dataSources,
      guiActions,
      guiEffects,
      guiFeedback,
      assets,
      animations,
      entities,
      components,
      links,
      attachments,
      signature: String(revision),
      serial: (previous?.description.serial ?? 0) + 1,
    };
    return {
      revision,
      description,
      resources,
      roles,
      assetIds: ids,
      animationAssets,
      reference,
    };
  }
}
