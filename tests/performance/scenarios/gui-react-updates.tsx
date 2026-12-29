import assert from "node:assert/strict";
import { useLayoutEffect } from "react";
import { Entity, useWorld, type ReactWorldClient } from "@ipp/react";
import { Checkbox, Layout, type GuiToggleListener } from "@ipp/react/gui";
import { DataGrid, type GuiKitTokens } from "@ipp/react/gui-kit";
import { clickSchedule, inputBox } from "../fixtures/gui-input.js";
import type { ClientContext } from "../../../tools/shared-host/client.js";
import {
  isContinuousInput,
  isPacedInput,
  isScheduledInput,
} from "./gui-cases.js";

const columns = ["rate", "cpu", "gpu", "heap", "latency"].map((key) => ({
  key,
  title: key.toUpperCase(),
}));
const rows = 24;
const placement = {
  margin_left: 256,
  margin_top: 128,
  width: 1500,
  align_x: -1,
  align_y: -1,
};
export const boardFontSize = 10;

export function hasGridInput(name: string) {
  return name === "react-input" || isPacedInput(name);
}

export function isReactGrid(name: string) {
  return name === "react-sparse" || name === "react-bulk" || hasGridInput(name);
}

// Keep the checkbox uncontrolled. Only routed physical events may toggle it.
// Observe its field callback before fencing the draw. Only the scheduled
// comparison arms the two edges ahead of their absolute deadlines.
type SendClick = (
  scheduled?: number,
) => Promise<{ down: number; up: number; armedAt: number }>;
function inputProbe(send: SendClick) {
  let report: ((value: boolean) => void) | undefined;
  let checked = false;
  const onToggle: GuiToggleListener = (event) => {
    if (!event.initial) report?.(event.value);
  };
  async function click(scheduled?: number) {
    let timeout: ReturnType<typeof setTimeout> | undefined;
    const observed = new Promise<{ checked: boolean; at: number }>(
      (resolve, reject) => {
        report = (value) => resolve({ checked: value, at: performance.now() });
        timeout = setTimeout(
          () => reject(new Error("Missing checkbox callback")),
          5000,
        );
      },
    );
    try {
      const [routed, effect] = await Promise.all([
        send(scheduled).then((edges) => ({ ...edges, end: performance.now() })),
        observed,
      ]);
      assert.equal(
        effect.checked,
        !checked,
        "Input did not toggle the checkbox",
      );
      checked = effect.checked;
      return {
        ...(scheduled !== undefined && {
          scheduled,
          armedAt: routed.armedAt,
          releaseDispatchDelayMs: routed.up - scheduled - clickSchedule.holdMs,
          scheduledReleaseToCallbackMs:
            effect.at - scheduled - clickSchedule.holdMs,
        }),
        start: routed.down,
        holdMs: routed.up - routed.down,
        checked,
        routedMs: routed.end - routed.down,
        callbackMs: effect.at - routed.down,
      };
    } finally {
      clearTimeout(timeout);
      report = undefined;
    }
  }

  let pending: ReturnType<typeof click> | undefined;
  return {
    onToggle,
    click,
    start(scheduled?: number) {
      assert.ok(!pending);
      pending = click(scheduled);
      // Attach immediately in case routing fails before the batch returns.
      void pending.catch(() => {});
    },
    async result() {
      assert.ok(pending, "No input dispatched alongside a batch");
      const effect = await pending;
      pending = undefined;
      return effect;
    },
  };
}

interface GridSample {
  cycle: number;
  syncRenderMs: number;
  firstBatchMs: number;
  batchRoundTripMs: number;
  batches: number;
  commands: number;
  described: number;
  compared: number;
  textWrites: number;
  statuses: string[];
}

// Rebuild the application data as well as the JSX on each refresh. Keep keys,
// column definitions and provider inputs stable across those new row objects.
export function reactGrid(
  name: string,
  tokens: GuiKitTokens,
  client: ReactWorldClient,
  statistics: ClientContext["reactCommitStatistics"],
  sendClick?: SendClick,
) {
  const input = sendClick && inputProbe(sendClick);
  const bulk = name === "react-bulk" || hasGridInput(name);
  const changed = (row: number, column: number) =>
    bulk || (row === 11 && column === 2);
  const samples: GridSample[] = [];
  let active: GridSample | undefined;
  let settled: (() => void) | undefined;

  function Grid({ cycle }: { cycle: number }) {
    const world = useWorld();
    useLayoutEffect(
      () =>
        world.subscribeCommits(() => {
          const status = world.getCommitStatus().status;
          active?.statuses.push(status);
          if (status !== "pending") settled?.();
        }),
      [world],
    );
    const records = Array.from({ length: rows }, (_, row) => ({
      key: String(row),
      cells: Object.fromEntries(
        columns.map(({ key }, col) => {
          const revision = changed(row, col) ? cycle : 0;
          return [
            key,
            `Node ${row}  ${key}  ${revision ? String(revision).padStart(4, "0") : "----"}`,
          ];
        }),
      ),
    }));
    const grid = (
      <DataGrid
        id="refresh"
        layout={placement}
        columns={columns}
        rows={records}
      />
    );
    if (!input) return grid;
    return (
      <>
        {grid}
        <Entity id="input-target">
          <Layout
            margin_left={inputBox.x}
            margin_top={inputBox.y}
            width={inputBox.width}
            height={inputBox.height}
            align_x={-1}
            align_y={-1}
          />
          <Checkbox checked={false} onToggle={input.onToggle} />
        </Entity>
      </>
    );
  }

  const scale = boardFontSize / tokens.em;
  const rowHeight = (tokens.gridRowHeight ?? tokens.row) * scale;
  const gutter = tokens.selectionGutter * scale;
  const columnWidth = (placement.width - gutter) / columns.length;
  const regions = Array.from({ length: rows }, (_, row) =>
    columns.map(({ key }, column) => ({
      id: row + "/" + key,
      x: Math.ceil(placement.margin_left + gutter + column * columnWidth),
      y: Math.ceil(placement.margin_top + (row + 1) * rowHeight),
      width: Math.floor(columnWidth) - 2,
      height: Math.floor(rowHeight) - 2,
      changed: changed(row, column),
    })),
  ).flat();

  if (input) {
    // Compare the check mark itself, excluding the focus outline.
    regions.push({
      id: "input-target",
      x: inputBox.x + 6,
      y: inputBox.y + 6,
      width: inputBox.width - 12,
      height: inputBox.height - 12,
      changed: true,
    });
  }
  const cells = bulk ? rows * columns.length : 1;
  return {
    render: (cycle: number) => <Grid cycle={cycle} />,
    updates: (draw: (cycle: number) => Promise<void>) => ({
      kind: "react" as const,
      rowCount: bulk ? rows : 1,
      react: { cellsPerUpdate: cells, samples },
      regions,
      input,
      changes(cycle: number) {
        const sample: GridSample = {
          cycle,
          syncRenderMs: 0,
          firstBatchMs: 0,
          batchRoundTripMs: 0,
          batches: 0,
          commands: 0,
          described: 0,
          compared: 0,
          textWrites: 0,
          statuses: [],
        };
        return async () => {
          // Observe the real generated client without encoding a second time.
          const batch = client.batch;
          active = sample;
          client.batch = async (operations) => {
            const sent = performance.now();
            if (sample.batches === 0) sample.firstBatchMs = sent - start;
            sample.batches++;
            const response = batch.call(client, operations);
            if (sample.batches === 1 && !isContinuousInput(name))
              input?.start();
            const result = await response;
            sample.batchRoundTripMs += performance.now() - sent;
            assert.ok(result.ok);
            sample.commands += operations.length;
            sample.textWrites += operations.filter(
              (op) =>
                op.kind === "setField" &&
                op.component === client.components.CanvasText!.id,
            ).length;
            return result;
          };
          const before = statistics();
          const start = performance.now();
          try {
            const acknowledged = draw(cycle);
            sample.syncRenderMs = performance.now() - start;
            await acknowledged;
            const accepted = performance.now();
            const after = statistics();
            sample.described = after.described - before.described;
            sample.compared = after.compared - before.compared;
            assert.equal(
              sample.textWrites,
              cells,
              "Unexpected number of text writes",
            );
            assert.ok(
              sample.statuses.includes("pending"),
              "Missing pending commit event",
            );
            // Input delivery can settle in the same Host turn as the batch.
            // Wait for the subscribed status when its notification is still queued.
            if (sample.statuses.at(-1) === "pending") {
              await new Promise<void>((resolve, reject) => {
                const deadline = setTimeout(
                  () => reject(new Error("Commit still pending")),
                  3000,
                );
                settled = () => {
                  clearTimeout(deadline);
                  resolve();
                };
              });
            }
            assert.equal(sample.statuses.at(-1), "ready");
            if (isScheduledInput(name)) {
              assert.equal(sample.batches, 1);
              assert.equal(sample.commands, cells);
              assert.deepEqual(sample.statuses, ["pending", "ready"]);
            }
            if (cycle > 2) samples.push(sample);
            return accepted;
          } finally {
            client.batch = batch;
            settled = undefined;
            active = undefined;
          }
        };
      },
    }),
  };
}
