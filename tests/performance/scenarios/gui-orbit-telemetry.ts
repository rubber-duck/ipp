import assert from "node:assert/strict";
import type { Client, Command } from "@ipp/client";
import { successfulBatch } from "../../fixtures/commands.js";
import type { Panel } from "./gui-orbit-layout.js";

// The same strings in the same order feed both the JSX and the bound writes.
// The header rate changes on every panel, including those without a table.
export function readings(panel: Panel, tick: number) {
  const values = [
    "RX  " +
      String(1200 + ((tick * 7 + panel.index * 19) % 800)) +
      " kb/s     " +
      String(10 + ((tick + panel.index) % 23)) +
      " ms",
  ];
  for (let i = 1; i < panel.rows; i++) {
    const sample = tick + i * 19 + panel.index * 31;
    values.push(
      160 + (sample % 78) + " Hz",
      ((sample % 21) / 10).toFixed(1) + " ms",
      String(sample % 13),
      "-" + (30 + (sample % 45)) + " dB",
      12 + (sample % 18) + " ms",
    );
  }
  return values;
}

export const readingId = (i: number) => "reading-" + i;

// Inspect only outside the timed windows. Resolve from this World incarnation
// after the mount has settled and check every value again after the lap.
export async function inspectReadings(
  client: Client,
  panel: Panel,
  tick: number,
) {
  const entities = new Map(
    (await client.inspect()).entities
      .filter((e) => e.metadata.symbolicId?.startsWith("reading-"))
      .map((e) => [e.metadata.symbolicId, e]),
  );
  const values = readings(panel, tick);
  assert.equal(entities.size, values.length);
  return values.map((value, i) => {
    const e = entities.get(readingId(i));
    assert.ok(e, panel.name + " missing " + readingId(i));
    const text = e.components.find(
      (c) => c.component === client.components.CanvasText!.id,
    );
    assert.equal(text?.fields.text, value, panel.name + " " + readingId(i));
    return e.id;
  });
}

// POC for a fixed set of mounted, non-editable telemetry labels. After mount
// this is the only writer of these fields. Never reuse IDs across sessions.
export async function bindReadings(client: Client, panel: Panel) {
  const ids = await inspectReadings(client, panel, 0);
  const component = client.components.CanvasText!;
  const offset = component.fields.text!.offset;
  return async (tick: number) => {
    const values = readings(panel, tick);
    const commands = ids.map(
      (id, i): Command => ({
        kind: "setField",
        entity: { kind: "handle", id },
        component: component.id,
        field: { offset, value: { kind: "string", value: values[i]! } },
      }),
    );
    successfulBatch(await client.batch(commands));
  };
}
