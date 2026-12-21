import type {
  Client,
  GuiTarget,
  GuiWorldClient,
  InspectionPage,
} from "@ipp/client";
import { check } from "../../harness/page/checks.js";

/** A control's value as its value fields hold it. */
export type GuiControlValue =
  | { kind: "none" }
  | { kind: "bool"; value: boolean }
  | { kind: "scalar"; value: number }
  | { kind: "text"; value: string }
  | {
      kind: "scroll";
      offset: readonly [number, number];
      anchorIndex: number;
      anchorOffset: number;
    };

/** The exact target of `component` on `entity`, from a lifecycle baseline. */
export async function controlTarget(
  client: GuiWorldClient,
  entity: bigint,
  component: number,
): Promise<GuiTarget | undefined> {
  const watch = await client.watchLifecycle(
    [{ target: { kind: "component", entity, component }, kinds: 8 }],
    () => {},
  );
  try {
    const lifetime = watch.baselines[0]?.lifetime;
    if (lifetime?.kind !== "component" || lifetime.incarnation === null)
      return undefined;
    check(client.worldReference, "GUI client has no exact World");
    return {
      world: client.worldReference,
      entity,
      component,
      incarnation: lifetime.incarnation,
    };
  } finally {
    await watch.remove();
  }
}

/** Decode the component value without requesting a lifecycle watch. */
export function controlValue(
  component: string,
  fields: Readonly<Record<string, unknown>>,
): GuiControlValue {
  const number = (field: string) => Number(fields[field] ?? 0);
  return component === "GuiCheckbox"
    ? { kind: "bool", value: fields.checked === true }
    : component === "GuiSlider" ||
        (component === "GuiTextInput" && fields.numeric === true)
      ? { kind: "scalar", value: number("value") }
      : component === "GuiTextInput"
        ? { kind: "text", value: String(fields.text ?? "") }
        : component === "GuiScrollView" || component === "GuiVirtualList"
          ? {
              kind: "scroll",
              offset: [number("offset_x"), number("offset_y")],
              anchorIndex: number("anchor_index"),
              anchorOffset: number("anchor_offset"),
            }
          : { kind: "none" };
}

/** A control as the public reads report it, read in one round trip. */
export interface ControlRead {
  readonly component: string;
  readonly fields: Readonly<Record<string, unknown>>;
  readonly value: GuiControlValue;
  /** The evaluated logical box in its panel's canvas. */
  readonly bounds: readonly [number, number, number, number];
  readonly focused: boolean;
  readonly interaction: {
    hovered: boolean;
    pressed: boolean;
    captured: boolean;
  };
}

const CONTROL_COMPONENTS = [
  "GuiButton",
  "GuiCheckbox",
  "GuiSlider",
  "GuiTextInput",
  "GuiScrollView",
  "GuiVirtualList",
  "GuiColor",
] as const;

/** One component's fields of an entity snapshot, by component name. */
export function componentFields(
  client: Client,
  page: InspectionPage,
  entity: bigint,
  component: string,
): Readonly<Record<string, unknown>> | undefined {
  const id = client.components[component]?.id;
  return page.entities
    .find((item) => item.id === entity)
    ?.components.find((item) => item.component === id)?.fields;
}

/**
 * The control on `entity`: its component's fields, value and evaluated box
 * with its focus and pointer feedback, from three inspections answered
 * together; undefined when it holds no control.
 */
export async function readControl(
  client: Client,
  entity: bigint,
): Promise<ControlRead | undefined> {
  const [page, focus, pointers] = await Promise.all([
    client.inspectPage({ collection: "entities", target: entity, limit: 1 }),
    client.inspectPage({ collection: "guiFocus", target: entity }),
    client.inspectPage({ collection: "guiPointers", target: entity }),
  ]);
  const component = CONTROL_COMPONENTS.find(
    (name) => componentFields(client, page, entity, name) !== undefined,
  );
  if (!component) return undefined;
  const fields = componentFields(client, page, entity, component)!;
  const bounds = componentFields(client, page, entity, "CanvasBounds") ?? {};
  const number = (field: string, from = fields) => Number(from[field] ?? 0);
  const value = controlValue(component, fields);
  const componentId = client.components[component]!.id;
  const mine = (target: { entity: bigint; component: number }) =>
    target.entity === entity && target.component === componentId;
  const interaction = { hovered: false, pressed: false, captured: false };
  for (const record of pointers.guiPointers ?? [])
    if (mine(record.target)) {
      interaction.hovered ||= record.state.hovered;
      interaction.pressed ||= record.state.pressed;
      interaction.captured ||= record.state.captured;
    }
  return {
    component,
    fields,
    value,
    bounds: [
      number("x", bounds),
      number("y", bounds),
      number("width", bounds),
      number("height", bounds),
    ],
    focused: (focus.guiFocus ?? []).some((record) => mine(record.target)),
    interaction,
  };
}

/** Entities of a World by symbolic id, from its entity pages alone. */
export async function symbols(client: Client): Promise<Map<string, bigint>> {
  const found = new Map<string, bigint>();
  let after = 0n;
  do {
    const page = await client.inspectPage({
      collection: "entities",
      after,
      limit: 64,
    });
    for (const entity of page.entities)
      if (entity.metadata.symbolicId)
        found.set(entity.metadata.symbolicId, entity.id);
    check(page.next === 0n || page.next > after, "Inspection did not advance");
    after = page.next;
  } while (after !== 0n);
  return found;
}

/** Whether `entity` has a GuiBehavior whose `visible` holds: an open overlay. */
export async function overlayVisible(client: Client, entity: bigint) {
  const page = await client.inspectPage({
    collection: "entities",
    target: entity,
    limit: 1,
  });
  return componentFields(client, page, entity, "GuiBehavior")?.visible === true;
}
