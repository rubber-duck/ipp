import { ReactFieldBindings } from "./field-bindings.js";
import type { RESOURCES_HOST_TYPE } from "../resources.js";
import type {
  DATA_SOURCE_HOST_TYPE,
  DataSourceDescription,
} from "../data/declarations.js";
import type { DeclarationFieldValue } from "./field-values.js";
import type {
  GuiActionListeners,
  GuiControlListeners,
} from "../gui/callbacks.js";
import type { GuiControlRef } from "../gui/control-ref.js";
import type {
  ANIMATION_HOST_TYPE,
  AnimationDescription,
  AnimationProps,
  AnimationMailbox,
} from "../animation/declarations.js";
import { describeAnimation } from "../animation/description.js";
import type { ReactEntityReference } from "./entity-references.js";
import {
  ATTACHED_WORLD_HOST_TYPE,
  type AttachedWorldDescription,
} from "../composition/attached-world.js";
import {
  ANIMATION_ASSET_HOST_TYPE,
  type AssetHostType,
  type AssetDescription,
} from "../assets/declarations.js";
import type { ShaderHostType } from "../shaders.js";
import type { ReactWorldClient } from "./world-client.js";
import type { DynamicValue } from "@ipp/client";
import type {
  ENTITY_HOST_TYPE,
  CHILDREN_HOST_TYPE,
  ENTITY_LINK_HOST_TYPE,
  ReactWorldComponentType,
} from "../components.js";
import {
  Copied,
  resolvedFields,
  resourceSignature,
  sameComponent,
  sameListenerShape,
} from "./tree-equality.js";
import { WorldDeclarations } from "./declarations.js";
import { TreeDescriptionBuilder, type DescribedTree } from "./description.js";
import { commitCounters } from "./statistics.js";

export type ReactWorldElementType =
  | typeof DATA_SOURCE_HOST_TYPE
  | typeof ATTACHED_WORLD_HOST_TYPE
  | typeof ANIMATION_HOST_TYPE
  | typeof RESOURCES_HOST_TYPE
  | typeof CHILDREN_HOST_TYPE
  | typeof ENTITY_LINK_HOST_TYPE
  | typeof ENTITY_HOST_TYPE
  | ReactWorldComponentType
  | ShaderHostType
  | AssetHostType;
export type ReactWorldDynamicValue =
  | DynamicValue
  | null
  | import("../assets/declarations.js").AssetReference;
export type ReactWorldFieldValue =
  | DeclarationFieldValue
  | { kind: "asset"; value: string }
  | { kind: "row-asset"; value: string }
  | { kind: "entity-reference"; value: string | ReactEntityReference };
export type ReactWorldElementProps = Readonly<Record<string, unknown>>;

export interface ReactWorldInstance {
  readonly identity: number;
  readonly type: ReactWorldElementType;
  /** The tree whose container committed this instance. */
  readonly tree: ReactWorldTree;
  props: ReactWorldElementProps;
  children: ReactWorldInstance[];
  hidden: boolean;
}

/** One `<Entity>` declaration. */
export interface ReactEntityDescription extends GuiActionListeners {
  readonly identity: number;
  readonly symbolicId: string;
  /**
   * `declared` for `<Entity id>`: the root creates or adopts the entity with
   * this symbolic id and deletes it when the declaration disappears. `bound`
   * for `<Entity bindTo>`: the root only refers to an existing entity.
   */
  readonly kind: "declared" | "bound";
  /** The enclosing Entity declaration in React's element tree. */
  readonly parent: number | undefined;
}

/** One component declaration on the Entity declaration `entity`. */
export interface ReactComponentDescription {
  readonly identity: number;
  readonly entity: number;
  readonly component: number;
  /** Declared field values by offset; an omitted prop is not written. */
  readonly fields: ReadonlyMap<number, ReactWorldFieldValue>;
  readonly properties?: Readonly<Record<string, ReactWorldDynamicValue>>;
  /** Set exactly on GUI control components. */
  readonly managedGate?: true;
  readonly control?: true | undefined;
  readonly controlRef?: GuiControlRef | undefined;
  /**
   * The callbacks of a control or a Behavior, always present on one, whose
   * values the root observes for its callbacks and action listeners.
   */
  readonly controlListeners?: GuiControlListeners | undefined;
}

/** One `<Children>` or `<EntityLink>` placement of the Entity `entity`. */
export interface ReactEntityLinkDescription {
  readonly identity: number;
  readonly entity: number;
  readonly parent: ReactEntityReference | null;
  readonly before: ReactEntityReference | null;
}

export interface ReactWorldDescription {
  /** Some Entity declares `onAction` or `onActionCapture`. */
  readonly guiActions?: boolean;
  /** Momentary GUI effects (press, submit, actions) have listeners. */
  readonly guiEffects?: boolean;
  /** Feedback effects (focus and pointer interaction changes) have listeners. */
  readonly guiFeedback?: boolean;
  readonly attachments?: readonly AttachedWorldDescription[];
  readonly dataSources?: readonly DataSourceDescription[];
  readonly animations: readonly AnimationDescription[];
  readonly assets: readonly AssetDescription[];
  readonly entities: readonly ReactEntityDescription[];
  readonly components: readonly ReactComponentDescription[];
  readonly links: readonly ReactEntityLinkDescription[];
  readonly signature: string;
  /** This description's position among its tree's descriptions. */
  readonly serial?: number;
  /**
   * Present when this description differs from the tree's previous one, of
   * serial `base`, only in the listed declarations: no declaration appeared,
   * disappeared, moved, changed its symbolic id or gained or lost a
   * listener. A consumer that saw that description updates only these.
   */
  readonly changes?: ReactWorldDescriptionChanges;
}

/** The declarations a description changed, by their position in it. */
export interface ReactWorldDescriptionChanges {
  readonly base: number;
  readonly entities: ReadonlyMap<number, ReactEntityDescription>;
  readonly components: ReadonlyMap<number, ReactComponentDescription>;
}

/** Host instances, invalidation and incremental updates relative to the last description. */
export class ReactWorldTree {
  readonly bindings = new ReactFieldBindings();
  children: ReactWorldInstance[] = [];
  /** A commit inserted, removed, hid or revealed an instance. */
  private structural = true;
  /** Instances whose props a commit replaced since the last describe. */
  private readonly touched = new Set<ReactWorldInstance>();
  private nextIdentity = 1;
  private described: DescribedTree | undefined;

  private readonly declarations: WorldDeclarations;
  private readonly builder: TreeDescriptionBuilder;

  constructor(client: ReactWorldClient) {
    this.declarations = new WorldDeclarations(client);
    this.builder = new TreeDescriptionBuilder(this.declarations);
  }

  validate(type: ReactWorldElementType, props: ReactWorldElementProps): void {
    this.declarations.validation.validate(type, props);
  }

  /** Whether a commit changed this tree since its last description. */
  get changed(): boolean {
    return this.structural || this.touched.size > 0;
  }

  /** A commit replaced the props of `instance`. */
  touch(instance: ReactWorldInstance): void {
    this.touched.add(instance);
  }

  /** A commit inserted, removed, hid or revealed instances. */
  restructure(): void {
    this.structural = true;
  }

  instance(
    type: ReactWorldElementType,
    props: ReactWorldElementProps,
  ): ReactWorldInstance {
    if (type !== ATTACHED_WORLD_HOST_TYPE) this.validate(type, props);
    const instance: ReactWorldInstance = {
      identity: this.nextIdentity++,
      type,
      tree: this,
      props,
      children: [],
      hidden: false,
    };
    this.declarations.validation.remember(instance);
    return instance;
  }

  /**
   * Describe a commit. When it only replaced props, only the instances it
   * touched are described again, and the result names the declarations that
   * changed; a commit that inserted, removed, hid or revealed instances, or
   * changed what other declarations depend on, describes the whole tree.
   * Returns the previous description itself when nothing described changed.
   */
  describeCommit(): ReactWorldDescription {
    if (this.structural || !this.described) return this.describe();
    let description: ReactWorldDescription | undefined;
    try {
      description = this.describeTouched(this.described);
    } catch (error) {
      this.touched.clear();
      this.structural = true;
      throw error;
    }
    if (!description) return this.describe();
    if (this.declarations.hasBindings)
      for (const instance of this.touched)
        if (this.described.roles.get(instance)?.kind === "component")
          this.bindings.sync(instance, this.declarations.bindings(instance));
    this.touched.clear();
    return description;
  }

  private describeTouched(
    described: DescribedTree,
  ): ReactWorldDescription | undefined {
    const previous = described.description;
    const entities = new Copied(previous.entities);
    const components = new Copied(previous.components);
    const assets = new Copied(previous.assets);
    const animations = new Copied(previous.animations);
    const attachments = new Copied(previous.attachments ?? []);
    const changedEntities = new Map<number, ReactEntityDescription>();
    const changedComponents = new Map<number, ReactComponentDescription>();
    const touchedAssets = new Set<ReactWorldInstance>();
    let revised = false;
    for (const instance of this.touched) {
      // Font fallback depends on native ancestry. An unchanged font cannot
      // change coverage, even when its own fallback was filtered out.
      if (instance.type === "ipp-gui-font") {
        if (!this.declarations.validation.unchanged(instance)) return undefined;
        continue;
      }
      if (this.builder.isHidden(instance)) return undefined;
      // Hide and reveal are structural commits. An unchanged, visible gate
      // cannot alter retention just because its parent rendered again.
      if (instance.type === "ipp-presentation-gate") {
        if (!this.declarations.validation.unchanged(instance)) return undefined;
        continue;
      }
      const role = described.roles.get(instance);
      // A hidden or removed instance is not described.
      if (!role) continue;
      commitCounters.described++;
      if (role.kind === "data-source") return undefined;
      if (role.kind === "entity") {
        const before = entities.values[role.index]!;
        const next = this.declarations.describeEntity(instance, before.parent);
        if (next === before) continue;
        if (
          next.symbolicId !== before.symbolicId ||
          next.kind !== before.kind ||
          !next.onAction !== !before.onAction ||
          !next.onActionCapture !== !before.onActionCapture
        )
          return undefined;
        entities.set(role.index, next);
        changedEntities.set(role.index, next);
      } else if (role.kind === "component") {
        const before = components.values[role.index]!;
        const cached = this.declarations.cachedComponent(instance);
        const { description, structure } = this.declarations.describeComponent(
          instance,
          before.entity,
        );
        if (description === cached) continue;
        if (!cached || !sameListenerShape(cached, description))
          return undefined;
        for (const id of structure.assetIds)
          if (!described.assetIds.has(id))
            throw new Error(`Unknown asset id: ${id}`);
        const next = structure.entityReferences
          ? {
              ...description,
              fields: resolvedFields(structure, described.reference),
            }
          : description;
        if (!sameComponent(before, next)) revised = true;
        components.set(role.index, next);
        changedComponents.set(role.index, next);
      } else if (role.kind === "asset") touchedAssets.add(instance);
      else if (role.kind === "stage") touchedAssets.add(role.asset);
      else if (role.kind === "animation") {
        this.declarations.validation.validateOnce(instance);
        const next = describeAnimation(
          instance.identity,
          instance.props as unknown as AnimationProps & {
            mailbox: AnimationMailbox;
          },
          role.parent,
          entities.values,
          described.animationAssets,
        );
        this.declarations.validation.checkAnimation(next);
        animations.set(role.index, next);
      } else if (role.kind === "attachment") {
        const before = attachments.values[role.index]!;
        attachments.set(
          role.index,
          this.declarations.describeAttachment(instance, before.suspended),
        );
      } else {
        // Children and EntityLink: a changed placement moves entities.
        if (!this.declarations.validation.unchanged(instance)) return undefined;
      }
    }
    for (const instance of touchedAssets) {
      const role = described.roles.get(instance) as { index: number };
      const before = assets.values[role.index]!;
      const { description } = this.declarations.describeAsset(instance);
      // Other declarations resolve against asset ids and kinds.
      if (description.id !== before.id || description.kind !== before.kind)
        return undefined;
      if (
        description.version === before.version &&
        description.variant === before.variant
      )
        continue;
      // Animations resolve against an animation asset's clip.
      if (instance.type === ANIMATION_ASSET_HOST_TYPE) return undefined;
      assets.set(role.index, description);
    }
    if (
      !entities.copied &&
      !components.copied &&
      !assets.copied &&
      !animations.copied &&
      !attachments.copied
    )
      return previous;
    let resources = described.resources;
    if (assets.copied || animations.copied) {
      resources = resourceSignature(
        assets.values,
        animations.values,
        previous.dataSources ?? [],
      );
      if (resources !== described.resources) revised = true;
    }
    const revision = revised ? described.revision + 1 : described.revision;
    const description: ReactWorldDescription = {
      ...previous,
      assets: assets.values,
      animations: animations.values,
      entities: entities.values,
      components: components.values,
      links: previous.links,
      attachments: attachments.values,
      signature: String(revision),
      serial: previous.serial! + 1,
      changes: {
        base: previous.serial!,
        entities: changedEntities,
        components: changedComponents,
      },
    };
    this.described = { ...described, revision, description, resources };
    return description;
  }

  /**
   * Describe the whole committed host tree. Instances whose props object is
   * unchanged reuse their previous description; the signature changes only
   * when a described declaration, link, asset or animation changes.
   */
  describe(): ReactWorldDescription {
    this.touched.clear();
    this.structural = true;
    this.described = this.builder.describe(this.children, this.described);
    if (this.declarations.hasBindings) {
      this.bindings.clear();
      for (const [instance, role] of this.described.roles)
        if (role.kind === "component" && !this.builder.isHidden(instance))
          this.bindings.sync(instance, this.declarations.bindings(instance));
    }
    this.structural = false;
    return this.described.description;
  }
}
