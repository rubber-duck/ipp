import assert from "node:assert/strict";
import { test } from "node:test";
import { textMetrics } from "../src/font-metrics.js";

/** `ee` and `eea` are ligatures. `AV` kerns by -50 and `ee` with `A` by -100. */
const metrics = textMetrics({
  unitsPerEm: 1000,
  ascent: 800,
  descent: -200,
  lineGap: 200,
  glyphs: {
    "": [500, 0, 0],
    " ": [300, 0, 0],
    A: [600, 1, 2],
    V: [650, 0, 1],
    a: [550, 0, 0],
    e: [550, 0, 0],
    ee: [900, 2, 0],
    eea: [1300, 0, 0],
  },
  kerning: [
    [0, 0, 0],
    [0, -50, 0],
    [0, 0, -100],
  ],
});

function near(actual: number, expected: number) {
  assert.ok(Math.abs(actual - expected) < 1e-9, `${actual}, not ${expected}`);
}

test("widths add advances, kerning and the longest ligatures", () => {
  near(metrics.width(""), 0);
  near(metrics.width("AV"), 1.2);
  near(metrics.width("VA"), 1.25);
  near(metrics.width("eeae"), 1.85);
  near(metrics.width("eee"), 1.45);
  near(metrics.width("eeA"), 1.4);
});

test("lines are measured apart and the widest one counts", () => {
  near(metrics.width("e\ne"), 0.55);
  near(metrics.width("A\r\nAA\rA"), 1.2);
});

test("a character that the font lacks takes the fallback once", () => {
  near(metrics.width("中"), 0.5);
  near(metrics.width("😀"), 0.5);
});

test("fit returns the longest start that is not too wide", () => {
  assert.equal(metrics.fit("AVA", 1.2), 2);
  assert.equal(metrics.fit("AVA", 1.19), 1);
  assert.equal(metrics.fit("AVA", 0.1), 0);
  assert.equal(metrics.fit("AVA", 9), 3);
  assert.equal(metrics.fit("AVA", metrics.width("AVA")), 3);
});

test("fit opens a ligature and keeps characters whole", () => {
  assert.equal(metrics.fit("eea", 1.3), 3);
  assert.equal(metrics.fit("eea", 1.2), 2);
  assert.equal(metrics.fit("eea", 0.6), 1);
  assert.equal(metrics.fit("a😀", 0.6), 1);
  // A base and its combining mark belong together.
  assert.equal(metrics.fit("ae\u0301", 1.2), 1);
});
