/** Widths of text from the table that the font conversion writes beside a font. */

/**
 * The width table of one font, `<font>.metrics.json`. It comes from the same
 * conversion as the font's IPPF file and holds numbers in font units.
 */
export interface FontMetrics {
  readonly unitsPerEm: number;
  readonly ascent: number;
  readonly descent: number;
  readonly lineGap: number;
  /**
   * Advance, kerning row and kerning column of every character, and of every
   * run of characters that the font joins to a ligature. The empty run stands
   * for every other character, in the font or not.
   */
  readonly glyphs: Readonly<Record<string, GlyphMetrics>>;
  /** Adjustment between the row of a glyph and the column of the next one. */
  readonly kerning: readonly (readonly number[])[];
}

type GlyphMetrics = readonly [advance: number, row: number, column: number];

/** Text widths in ems; multiply them by the font size. */
export interface TextMetrics {
  /** Width of unwrapped text: that of its widest line. */
  width(text: string): number;
  /**
   * How much of one line fits in `width`, as a length for `text.slice(0, …)`.
   * It never splits what a reader sees as one character.
   */
  fit(text: string, width: number): number;
}

/** Latin letters and their punctuation, where each code unit stands alone. */
const plain = /^[\u0020-\u02ff\u2010-\u2027\u2030-\u205e]*$/;
let segmenter: Intl.Segmenter | undefined;

/** Start and end of what a reader sees as one character. */
function characterAt(text: string, index: number): [number, number] {
  // Only a neighbor can join this character, so a long text stays cheap.
  if (plain.test(text.slice(Math.max(0, index - 1), index + 2)))
    return [index, index + 1];
  segmenter ??= new Intl.Segmenter(undefined, { granularity: "grapheme" });
  const found = segmenter.segment(text).containing(index);
  return found
    ? [found.index, found.index + found.segment.length]
    : [index, index + 1];
}

/**
 * Measure text at once, without a World. Characters, ligatures and kerning
 * follow the rules of the runtime's own text layout.
 */
export function textMetrics(font: FontMetrics): TextMetrics {
  const single = new Map<string, GlyphMetrics>();
  const joined = new Map<string, [run: string, glyph: GlyphMetrics][]>();
  for (const [run, glyph] of Object.entries(font.glyphs)) {
    const [first = ""] = run;
    if (run === first) single.set(run, glyph);
    else joined.set(first, [...(joined.get(first) ?? []), [run, glyph]]);
  }
  for (const runs of joined.values())
    runs.sort(([a], [b]) => [...b].length - [...a].length);
  const missing = single.get("") ?? [0, 0, 0];

  /** Report the end and the pen of each glyph until `step` returns false. */
  function walk(line: string, step: (end: number, pen: number) => boolean) {
    let pen = 0;
    let row = 0;
    for (let at = 0; at < line.length; ) {
      const [character = ""] = line.slice(at, at + 2);
      const ligature = joined
        .get(character)
        ?.find(([run]) => line.startsWith(run, at));
      const [advance, next, column] =
        ligature?.[1] ?? single.get(character) ?? missing;
      pen += (font.kerning[row]?.[column] ?? 0) + advance;
      row = next;
      at += (ligature?.[0] ?? character).length;
      if (!step(at, pen / font.unitsPerEm)) return;
    }
  }

  function lineWidth(line: string): number {
    let width = 0;
    walk(line, (_, pen) => {
      width = pen;
      return true;
    });
    return width;
  }

  return {
    width: (text) => Math.max(...text.split(/\r\n|\r|\n/).map(lineWidth)),
    fit(text, width) {
      let end = 0;
      walk(text, (at, pen) => {
        if (pen <= width) end = at;
        return pen <= width;
      });
      if (end === text.length) return end;
      [end] = characterAt(text, end);
      // The first letters of a ligature can still fit by themselves.
      for (;;) {
        const [, after] = characterAt(text, end);
        if (lineWidth(text.slice(0, after)) > width) return end;
        end = after;
      }
    },
  };
}
