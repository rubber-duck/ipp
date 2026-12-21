import type { DeclarationFieldValue } from "./field-values.js";
import type { BatchOutcome, Command } from "@ipp/client";
import type { DeclarationRecords } from "./records.js";

export class ReactWorldBatchRejectedError extends Error {
  constructor(readonly outcome: Extract<BatchOutcome, { ok: false }>) {
    super(
      `React commit rejected at ${outcome.error.scope}${outcome.error.operation === null ? "" : ` ${outcome.error.operation}`}: ${outcome.error.reason}`,
    );
    this.name = "ReactWorldBatchRejectedError";
  }
}

/** One command and the acknowledged state it establishes once applied. */
export interface PlannedCommand {
  readonly command: Command;
  readonly applied?: (batch: AppliedBatch, operation: number) => void;
}

/** What one batch outcome reported about aliases and symbols. */
export class AppliedBatch {
  private readonly aliases = new Map<number, bigint>();
  readonly symbols = new Map<string, bigint>();

  constructor(outcome: BatchOutcome) {
    for (const { alias, id } of outcome.aliases) this.aliases.set(alias, id);
    for (const { symbol, id } of outcome.symbols) this.symbols.set(symbol, id);
  }

  /** The entity a same-batch alias named. */
  entity(alias: number): bigint {
    const entity = this.aliases.get(alias);
    if (entity === undefined)
      throw new Error(`Missing entity of alias ${alias}`);
    return entity;
  }
}

/**
 * How many leading commands of `count` an outcome applied, or `undefined`
 * when the outcome does not say. Batches apply in order and stop at the
 * failing operation; a commit failure follows every operation, except a
 * faulted World, which applies nothing.
 */
export function appliedCommands(
  outcome: BatchOutcome,
  count: number,
): number | undefined {
  if (outcome.ok) return count;
  const { scope, operation, reason } = outcome.error;
  if (scope === "operation")
    return operation !== null &&
      Number.isInteger(operation) &&
      operation >= 0 &&
      operation < count
      ? operation
      : undefined;
  return reason === "NonConvergentCommit" ? undefined : count;
}

/** Rejections of a removal whose target is already gone. */
const alreadyRemoved = new Set([
  "InvalidEntity",
  "MissingComponent",
  "MissingSymbolicId",
]);

/** Whether a failed removal only found its target already gone. */
export function removedAlready(
  command: Command,
  outcome: BatchOutcome,
): boolean {
  return (
    !outcome.ok &&
    outcome.error.scope === "operation" &&
    (command.kind === "delete" || command.kind === "removeComponent") &&
    alreadyRemoved.has(outcome.error.reason)
  );
}

/** A value with a same-batch entity alias replaced by the entity it named. */
export function acknowledgedValue(
  value: DeclarationFieldValue,
  batch: AppliedBatch,
): DeclarationFieldValue {
  return value.kind === "entity" && value.value.kind === "alias"
    ? {
        kind: "entity",
        value: { kind: "handle", id: batch.entity(value.value.alias) },
      }
    : value;
}

/** Acknowledge only the applied prefix. A missing removal target counts as
 * removed and requests a fresh plan for the remaining declarations. */
export function acknowledgeBatch(
  records: DeclarationRecords,
  outcome: BatchOutcome,
  commands: readonly Command[],
  plan: readonly PlannedCommand[],
  on: {
    completed: ((batch: AppliedBatch) => void) | undefined;
    interrupted: ((applied: readonly Command[]) => void) | undefined;
    uncertain: () => void;
    fatal: (error: Error) => void;
  },
): boolean {
  const batch = new AppliedBatch(outcome);
  records.learnSymbols(batch);
  const count = appliedCommands(outcome, commands.length);
  const rejected = outcome.ok
    ? undefined
    : new ReactWorldBatchRejectedError(outcome);
  if (count === undefined) {
    on.uncertain();
    throw rejected;
  }
  try {
    for (let index = 0; index < count; index++)
      plan[index]!.applied?.(batch, index);
  } catch (error) {
    if (rejected) {
      on.uncertain();
      throw rejected;
    }
    const fatal = error instanceof Error ? error : new Error(String(error));
    on.fatal(fatal);
    throw fatal;
  }
  if (count === commands.length) on.completed?.(batch);
  else on.interrupted?.(commands.slice(0, count));
  if (rejected && removedAlready(commands[count]!, outcome)) {
    plan[count]!.applied?.(batch, count);
    return true;
  }
  if (rejected) throw rejected;
  return false;
}
