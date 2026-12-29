import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import type { PresentedFrame } from "@ipp/client";
import { clickSchedule } from "../fixtures/gui-input.js";

export interface ClickTiming {
  cycle: number;
  start: number;
  checked: boolean;
  holdMs: number;
  routedMs: number;
  callbackMs: number;
  confirmationMs: number;
  confirmationSequence: bigint;
  dispatchDelayMs: number;
  scheduled?: number;
  armedAt?: number;
  releaseDispatchDelayMs?: number;
  scheduledReleaseToCallbackMs?: number;
  scheduledConfirmationMs?: number;
}

// The GLES test Host samples a 16x16 region of this single uncontrolled
// checkbox after successful draws. Match the first observed change, never
// assume the next tick shows an effect or replay a historical frame.
export async function observedClicks(
  path: string,
  initial: PresentedFrame,
  calibration: bigint,
  clicks: ClickTiming[],
) {
  const offset = Number(process.hrtime.bigint()) / 1e6 - performance.now();
  const data = await readFile(path, "utf8");
  const frames = data
    .slice(0, data.lastIndexOf("\n"))
    .split("\n")
    .map((line) => {
      const [selection, sequence, host, revision, submitted, ready, signature] =
        line.split(",");
      assert.ok(
        selection &&
          sequence &&
          host &&
          revision &&
          submitted &&
          ready &&
          signature,
      );
      return {
        selection: BigInt(selection),
        sequence: BigInt(sequence),
        publication: { host: BigInt(host), revision: BigInt(revision) },
        submitted: Number(submitted) / 1e6 - offset,
        ready: Number(ready) / 1e6 - offset,
        signature,
      };
    })
    .filter(
      (frame) =>
        frame.selection === initial.view.selection &&
        frame.sequence >= initial.sequence,
    );
  const reference = frames[0];
  assert.ok(
    reference && reference.sequence === initial.sequence,
    "Missing initial draw",
  );
  assert.deepEqual(reference.publication, initial.publication);
  const checked = frames.find((f) => f.sequence === calibration);
  assert.ok(
    checked && checked.signature !== reference.signature,
    "Checkbox calibration did not change",
  );
  let previous = checked;
  let index = frames.indexOf(checked) + 1;
  return clicks.map((click) => {
    const expected = click.checked ? checked.signature : reference.signature;
    assert.notEqual(expected, previous.signature);
    let first, result;
    for (; index < frames.length; index++) {
      const frame = frames[index]!;
      assert.equal(
        frame.sequence,
        previous.sequence + 1n,
        "Incomplete draw trace",
      );
      if (frame.signature !== previous.signature) {
        assert.ok(frame.submitted >= click.start, "Unrelated checkbox change");
        first ??= frame;
        if (frame.signature === expected) result ??= frame;
      }
      previous = frame;
      if (frame.sequence === click.confirmationSequence) {
        index++;
        break;
      }
    }
    assert.equal(previous.sequence, click.confirmationSequence);
    assert.equal(previous.signature, expected);
    assert.ok(
      first && result && result.submitted >= click.start + click.holdMs,
      "Missing release image",
    );
    const checkedMs = result.ready - click.start;
    const pastCheckMs = click.confirmationMs - checkedMs;
    assert.ok(pastCheckMs >= 0, "Pixel timestamp after confirmation");
    return {
      ...click,
      publication: result.publication,
      firstSequence: first.sequence,
      checkedSequence: result.sequence,
      pressedSeparately: first.sequence !== result.sequence,
      firstFeedbackMs: first.ready - click.start,
      scheduledFeedbackMs: first.ready - click.start + click.dispatchDelayMs,
      releaseToCheckMs: checkedMs - click.holdMs,
      ...(click.scheduled !== undefined && {
        scheduledReleaseToCheckMs:
          result.ready - click.scheduled - clickSchedule.holdMs,
      }),
      checkedMs,
      readbackMs: result.ready - result.submitted,
      pastCheckMs,
      callbackAfterCheckMs: click.callbackMs - checkedMs,
    };
  });
}
