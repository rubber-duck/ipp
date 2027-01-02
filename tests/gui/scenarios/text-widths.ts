/** Text widths from the font conversion's table against the runtime's layout. */
import {
  textMetrics,
  type FontMetrics,
} from "../../../packages/ipp-client/src/font-metrics.js";
import {
  aliasId,
  createEntity,
  insertComponent,
  successfulBatch,
} from "../../fixtures/commands.js";
import { CANVAS, selectSystems } from "../../fixtures/system-selections.js";
import { check } from "../../harness/page/checks.js";
import { componentFields } from "../support/control-inspection.js";
import { alias, loadedFont, openGui, type GuiHost } from "./gui-lifecycle.js";

const FONT_SIZE = 20;

/** Kerning, ligatures, accents, digits, lines and letters that fonts lack. */
const TEXTS = [
  "AVATAR To Ty P, L’été",
  "office affluent fjord, fi ff fl ffi ffl",
  "fi\nffi\r\nf\ri",
  "čaj ćevap đak Žižek šuma",
  "0123456789 1.11 7.7",
  "  two  spaces  ",
  "“Aflame” – if (fi !== fl) { x -> y }",
  "中 😀 e\u0301",
  "All the widths of this longer sentence add up by the same rules.",
];

export interface MeasuredFont {
  readonly name: string;
  readonly bytes: ArrayBuffer;
  readonly metrics: FontMetrics;
}

/** The largest relative difference between both widths, per font. */
export async function exerciseTextWidths(
  host: GuiHost,
  fonts: readonly MeasuredFont[],
): Promise<Record<string, number>> {
  const world = await host.createWorld({
    selectedSystems: selectSystems(CANVAS),
    symbolicId: "text-widths",
    canvas: { extent: [40, 30], unitsPerMetre: 1 },
  });
  const client = await openGui(host, world.reference);
  try {
    const result: Record<string, number> = {};
    for (const font of fonts) {
      const asset = await client.createAsset(17, font.bytes);
      const outcome = successfulBatch(
        await client.batch(
          TEXTS.flatMap((text, index) => [
            createEntity(index + 1, `${font.name}-${index}`),
            insertComponent(client, "CanvasText", alias(index + 1), {
              text,
              source: asset.source,
              font_size: FONT_SIZE,
            }),
          ]),
        ),
      );
      await loadedFont(client);
      await client.waitForFrame();
      const metrics = textMetrics(font.metrics);
      let largest = 0;
      for (const [index, text] of TEXTS.entries()) {
        const entity = aliasId(outcome, index + 1);
        const page = await client.inspectPage({
          collection: "entities",
          target: entity,
          limit: 1,
        });
        const actual = Number(
          componentFields(client, page, entity, "CanvasBounds")?.local_width,
        );
        const expected = metrics.width(text) * FONT_SIZE;
        const difference = Math.abs(actual - expected) / expected;
        check(
          difference < 1e-5,
          `${font.name} measured ${JSON.stringify(text)} as ${expected}, not ${actual}`,
        );
        largest = Math.max(largest, difference);
      }
      result[font.name] = largest;
    }
    return result;
  } finally {
    await client.close();
    await host.destroyWorld(world.reference);
  }
}
