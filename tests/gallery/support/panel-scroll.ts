import type { Client } from "@ipp/client";
import { componentFields, successfulBatch } from "../../fixtures/commands.js";

/** Make the real panel scroll even when its controls fit at the default size. */
export async function constrainPanel(
  client: Client,
  panel: number,
  height: number,
) {
  const { entities } = await client.inspect();
  const entity = entities.find(
    (e) => e.metadata.symbolicId === `cockpit-content-${panel}`,
  );
  const layout = client.components.GuiLayout!.id;
  const current = entity?.components.find(
    (c) => c.component === layout,
  )?.fields;
  if (!entity || !current) throw new Error("Missing panel scroll layout");
  const apply = async (values: Record<string, number>) => {
    successfulBatch(
      await client.batch(
        componentFields(client, "GuiLayout", values).map((field) => ({
          kind: "setField",
          entity: { kind: "handle", id: entity.id },
          component: layout,
          field,
        })),
      ),
    );
  };
  await apply({ height, max_height: height, flex: 0 });
  return () =>
    apply({
      height: Number(current.height),
      max_height: Number(current.max_height),
      flex: Number(current.flex),
    });
}
