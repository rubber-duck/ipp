import type { GuiKitContract, GuiKitRow } from "../gui-kit/kit.js";
import { samePlainData } from "../plain-data.js";

type PartsCodec = GuiKitContract["GuiTheme"];

interface EncodedParts {
  readonly encode: PartsCodec["encodeParts"];
  readonly rows: readonly GuiKitRow[];
  readonly bytes: Uint8Array<ArrayBuffer>;
}

// Theme and motion codecs own separate row layouts. Weak keys limit each
// entry to the shared lifetime of its target codec and source rows.
const encoded = new WeakMap<
  PartsCodec,
  WeakMap<readonly GuiKitRow[], EncodedParts>
>();

/** Reuse the last encoding across selections, even if the provider remounted. */
export function themeParts(codec: PartsCodec, rows: readonly GuiKitRow[]) {
  let tables = encoded.get(codec);
  if (!tables) {
    tables = new WeakMap();
    encoded.set(codec, tables);
  }

  // Reselection can follow in-place edits to a vector or asset reference.
  // Compare a detached snapshot and give every consumer its own bytes.
  const previous = tables.get(rows);
  if (
    previous?.encode === codec.encodeParts &&
    samePlainData(previous.rows, rows)
  )
    return previous.bytes.slice();

  const bytes = codec.encodeParts({
    nextSlot: rows.length,
    rows: new Map(rows.map((row, i) => [i, row])),
  });
  let snapshot;
  try {
    snapshot = structuredClone(rows);
  } catch (error) {
    // Reactive proxies can be valid row inputs but cannot be snapshotted.
    if (error instanceof DOMException && error.name === "DataCloneError")
      return bytes;
    throw error;
  }
  tables.set(rows, {
    encode: codec.encodeParts,
    rows: snapshot,
    bytes: bytes.slice(),
  });
  return bytes;
}
