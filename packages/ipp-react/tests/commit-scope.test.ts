/**
 * A commit describes, compares and writes what it changed. Counts come from
 * the real reconciler: `commitCounters` totals the declarations each describe
 * visited and the components each commit compared, and the client records
 * every batch.
 */
import assert from "node:assert/strict";
import test from "node:test";
import { createElement, Fragment, memo, useState } from "react";
import type { BatchOutcome, Command } from "@ipp/client";
import { Entity, Scalar, Transform, createRoot } from "../src/index.js";
import type { ReactWorldClient } from "../src/index.js";
import { ReactAssetRegistry } from "../src/assets/registry.js";
import { AppliedBatch } from "../src/reconciler/acknowledgement.js";
import { planBatch, planEntities } from "../src/reconciler/batch-plan.js";
import { ComponentWrites } from "../src/reconciler/component-writes.js";
import { DeclarationRecords } from "../src/reconciler/records.js";
import { commitCounters } from "../src/reconciler/statistics.js";
import type { ReactWorldDescription } from "../src/reconciler/tree.js";
import { ReactWorldCommits } from "../src/reconciler/commits.js";
import type { InspectionPage } from "@ipp/client";

const SCALAR = 17;
const TRANSFORM = 3;

/**
 * A World that applies each batch at once, or, while `holding`, when the test
 * releases it; `refuse` rejects the next batch's first command.
 */
class CommitWorld implements ReactWorldClient {
  session = 1n;
  schemaHash = 1n;
  components: ReactWorldClient["components"] = {
    Scalar: { id: SCALAR, fields: { value: { offset: 12, kind: 1 } } },
    Transform: {
      id: TRANSFORM,
      fields: {
        x: { offset: 0, kind: 1 },
        y: { offset: 4, kind: 1 },
        z: { offset: 8, kind: 1 },
      },
    },
  };
  calls: Command[][] = [];
  /** The entity each create made, by symbolic id. */
  entities = new Map<string, bigint>();
  holding = false;
  refuse = false;
  held: (() => void)[] = [];
  private nextEntity = 100n;

  batch(operations: Command[]): Promise<BatchOutcome> {
    this.calls.push(operations);
    const base = {
      batchId: BigInt(this.calls.length),
      tick: BigInt(this.calls.length),
      symbols: [],
      effects: [],
    };
    let outcome: BatchOutcome;
    if (this.refuse) {
      this.refuse = false;
      outcome = {
        ...base,
        aliases: [],
        ok: false,
        error: { scope: "operation", operation: 0, reason: "InvalidValue" },
      };
    } else
      outcome = {
        ...base,
        ok: true,
        aliases: operations.flatMap((operation) => {
          if (operation.kind !== "create") return [];
          const id = this.nextEntity++;
          this.entities.set(operation.metadata.symbolicId!, id);
          return [{ alias: operation.alias, id }];
        }),
      };
    if (!this.holding) return Promise.resolve(outcome);
    return new Promise((resolve) => this.held.push(() => resolve(outcome)));
  }

  release(): void {
    const next = this.held.shift();
    assert.ok(next, "no held batch");
    next();
  }
}

const staticEntities = (count: number, prefix = "static") =>
  Array.from({ length: count }, (_, index) =>
    createElement(
      Entity,
      { key: `${prefix}-${index}`, id: `${prefix}-${index}` },
      createElement(Scalar, { value: index }),
    ),
  );

/** Static declarations React does not render again while their count holds. */
const StaticSubtree = memo(function StaticSubtree({
  count,
}: {
  count: number;
}) {
  return createElement(Fragment, null, staticEntities(count));
});

/** Wait until the World has received `count` batches. */
async function sent(world: CommitWorld, count: number): Promise<void> {
  while (world.calls.length < count)
    await new Promise((done) => setTimeout(done));
}

/** The entity the World created for `symbolicId`. */
function created(world: CommitWorld, symbolicId: string): bigint {
  const entity = world.entities.get(symbolicId);
  assert.ok(entity !== undefined, `${symbolicId} was not created`);
  return entity;
}

const setValue = (entity: bigint, value: number): Command => ({
  kind: "setField",
  entity: { kind: "handle", id: entity },
  component: SCALAR,
  field: { offset: 12, value: { kind: "f32", value } },
});

/** The counters' growth across `work`. */
async function counted(work: () => Promise<void>) {
  const { described, compared } = commitCounters;
  await work();
  return {
    described: commitCounters.described - described,
    compared: commitCounters.compared - compared,
  };
}

test("a one-field change in a large tree describes its declarations and sends one write", async () => {
  const world = new CommitWorld();
  const root = createRoot(world, { onError: (error) => assert.fail(error) });
  const scene = (value: number) =>
    createElement(
      Fragment,
      null,
      createElement(StaticSubtree, { count: 1000 }),
      createElement(Entity, { id: "leaf" }, createElement(Scalar, { value })),
    );
  try {
    const mount = await counted(() => root.render(scene(1)));
    assert.equal(world.calls.length, 1);
    assert.ok(mount.described >= 2002, "mounting describes every declaration");
    // React renders the leaf's Entity and Scalar again, and nothing else; the
    // commit compares the one changed component.
    assert.deepEqual(await counted(() => root.render(scene(2))), {
      described: 2,
      compared: 1,
    });
    assert.equal(world.calls.length, 2);
    assert.deepEqual(world.calls[1], [setValue(created(world, "leaf"), 2)]);
  } finally {
    await root.unmount();
  }
});

test("a state change in one component describes nothing in an unrelated sibling subtree", async () => {
  const world = new CommitWorld();
  const root = createRoot(world, { onError: (error) => assert.fail(error) });
  let setLeaf: ((value: number) => void) | undefined;
  function Leaf() {
    const [value, set] = useState(1);
    setLeaf = set;
    return createElement(
      Entity,
      { id: "leaf" },
      createElement(Scalar, { value }),
    );
  }
  // The siblings are not memoized: React leaves them alone because only the
  // leaf's state changed.
  function Scene({ count }: { count: number }) {
    return createElement(
      Fragment,
      null,
      staticEntities(count),
      createElement(Leaf),
      staticEntities(count, "after"),
    );
  }
  try {
    await root.render(createElement(Scene, { count: 500 }));
    const leaf = created(world, "leaf");
    for (const value of [2, 3]) {
      assert.deepEqual(
        await counted(async () => {
          setLeaf!(value);
          await root.flush();
        }),
        { described: 2, compared: 1 },
      );
      assert.deepEqual(world.calls.at(-1), [setValue(leaf, value)]);
    }
    assert.equal(world.calls.length, 3);
  } finally {
    await root.unmount();
  }
});

test("changed fields of one component stay one combined write; renders that change nothing send nothing", async () => {
  const world = new CommitWorld();
  const root = createRoot(world, { onError: (error) => assert.fail(error) });
  const scene = (x: number, y: number) =>
    createElement(
      Fragment,
      null,
      createElement(StaticSubtree, { count: 100 }),
      createElement(
        Entity,
        { id: "moved" },
        createElement(Transform, { x, y, z: 0 }),
      ),
    );
  try {
    await root.render(scene(0, 0));
    const moved = created(world, "moved");
    await root.render(scene(1, 2));
    assert.deepEqual(world.calls.at(-1), [
      {
        kind: "insertComponent",
        entity: { kind: "handle", id: moved },
        component: TRANSFORM,
        fields: [
          { offset: 0, value: { kind: "f32", value: 1 } },
          { offset: 4, value: { kind: "f32", value: 2 } },
        ],
        adopt: true,
      },
    ]);
    const submitted = world.calls.length;
    // Equal values change no declaration: nothing is compared or written.
    assert.deepEqual(await counted(() => root.render(scene(1, 2))), {
      described: 2,
      compared: 0,
    });
    assert.equal(world.calls.length, submitted);
  } finally {
    await root.unmount();
  }
});

test("changes committed while a batch is outstanding go out together, in tree order", async () => {
  const world = new CommitWorld();
  const root = createRoot(world, { onError: (error) => assert.fail(error) });
  const scene = (values: readonly number[]) =>
    createElement(
      Fragment,
      null,
      values.map((value, index) =>
        createElement(
          Entity,
          { key: index, id: `item-${index}` },
          createElement(Scalar, { value }),
        ),
      ),
    );
  try {
    await root.render(scene([0, 0, 0]));
    const items = [0, 1, 2].map((index) => created(world, `item-${index}`));
    world.holding = true;
    const first = root.render(scene([1, 0, 0]));
    await sent(world, 2);
    // While the first batch is outstanding the next two renders replace each
    // other, and their changes go out in one batch.
    void root.render(scene([1, 0, 2]));
    const last = root.render(scene([1, 1, 2]));
    world.release();
    await first;
    await sent(world, 3);
    world.release();
    await last;
    assert.deepEqual(world.calls.slice(1), [
      [setValue(items[0]!, 1)],
      [setValue(items[1]!, 1), setValue(items[2]!, 2)],
    ]);
  } finally {
    world.holding = false;
    await root.unmount();
  }
});

test("after a refused write the next commit compares the whole tree and writes what is still unwritten", async () => {
  const world = new CommitWorld();
  const errors: Error[] = [];
  const root = createRoot(world, { onError: (error) => errors.push(error) });
  const scene = (first: number, second: number) =>
    createElement(
      Fragment,
      null,
      createElement(
        Entity,
        { id: "first" },
        createElement(Scalar, { value: first }),
      ),
      createElement(
        Entity,
        { id: "second" },
        createElement(Scalar, { value: second }),
      ),
    );
  try {
    await root.render(scene(0, 0));
    const [first, second] = [created(world, "first"), created(world, "second")];
    world.refuse = true;
    await assert.rejects(root.render(scene(1, 0)), /rejected/);
    await root.render(scene(1, 2));
    assert.deepEqual(world.calls.at(-1), [
      setValue(first, 1),
      setValue(second, 2),
    ]);
  } finally {
    await root.unmount();
  }
});

test("adding and removing a declaration after changes-only commits creates and deletes only it", async () => {
  const world = new CommitWorld();
  const root = createRoot(world, { onError: (error) => assert.fail(error) });
  const scene = (value: number, extra: boolean) =>
    createElement(
      Fragment,
      null,
      createElement(StaticSubtree, { count: 10 }),
      createElement(Entity, { id: "leaf" }, createElement(Scalar, { value })),
      extra
        ? createElement(
            Entity,
            { id: "extra" },
            createElement(Scalar, { value: 7 }),
          )
        : null,
    );
  try {
    await root.render(scene(0, false));
    await root.render(scene(1, false));
    await root.render(scene(1, true));
    assert.deepEqual(
      world.calls.at(-1)!.map((command) => command.kind),
      ["create", "insertComponent"],
    );
    const extra = created(world, "extra");
    await root.render(scene(2, true));
    assert.deepEqual(world.calls.at(-1), [setValue(created(world, "leaf"), 2)]);
    await root.render(scene(2, false));
    assert.deepEqual(world.calls.at(-1), [
      { kind: "delete", entity: { kind: "handle", id: extra } },
    ]);
  } finally {
    await root.unmount();
  }
});

test("deletion acknowledgements retire only applied orphans without scanning live declarations", async (t) => {
  const world = new CommitWorld();
  const records = new DeclarationRecords();
  const assets = new ReactAssetRegistry(
    world,
    () => {},
    () => assert.fail(),
  );
  t.after(() => assets.close());
  const writes = new ComponentWrites(world, assets, records);
  const plan = (ids: number[]) => {
    const scene: ReactWorldDescription = {
      signature: ids.join(","),
      assets: [],
      animations: [],
      entities: ids.map((identity) => ({
        identity,
        symbolicId: `row-${identity}`,
        parent: undefined,
        kind: identity <= 3 ? "declared" : "bound",
      })),
      components: ids.map((entity) => ({
        identity: entity + 10,
        entity,
        component: SCALAR,
        fields: new Map(),
      })),
      links: ids
        .filter((id) => id <= 3)
        .map((entity) => ({
          identity: entity + 20,
          entity,
          parent: null,
          before: entity < 3 ? { entity: entity + 1 } : null,
        })),
    };
    return planBatch(records, writes, scene, planEntities(records, scene));
  };
  const mount = plan([1, 2, 3, 4, 5]);
  const batch = new AppliedBatch(
    await world.batch(mount.plan.map((p) => p.command)),
  );
  mount.plan.forEach((p, index) => p.applied?.(batch, index));
  mount.placed(batch);

  const { plan: removals, deletions } = plan([3]);
  assert.deepEqual(
    removals.map((p) => p.command.kind),
    ["removeComponent", "removeComponent"],
  );
  assert.equal(deletions.length, 2);
  const pending = () =>
    [...records.orphans]
      .map((r) => r.description.identity)
      .sort((a, b) => a - b);
  const scans = t.mock.method(records.components, "values");
  removals[0]!.applied!(batch, 0);
  records.pruneOrphans();
  assert.equal(scans.mock.callCount(), 1);
  assert.deepEqual(pending(), [1, 2, 5]);
  removals[1]!.applied!(batch, 1);
  records.pruneOrphans();
  assert.deepEqual([...records.entities.keys()], [3]);
  assert.deepEqual([...records.components.keys()], [13]);
  assert.deepEqual([...records.links.keys()], [23]);

  // The planner has already detached rows 1 and 2. A rejected second
  // deletion leaves just that row to retry, without visiting row 3.
  const iterators = [
    t.mock.method(records.entities, Symbol.iterator),
    t.mock.method(records.components, Symbol.iterator),
    t.mock.method(records.links, Symbol.iterator),
  ];
  deletions[0]!.applied!(batch, 2);
  assert.deepEqual(pending(), [2]);
  for (const iterator of iterators) assert.equal(iterator.mock.callCount(), 0);
  const retry = plan([3]);
  assert.deepEqual(retry.plan, []);
  assert.deepEqual(
    retry.deletions.map((p) => p.command),
    [deletions[1]!.command],
  );
});

test("structural sibling insertion preserves global validation without diffing unchanged plain fields", async () => {
  for (const count of [100, 1000]) {
    const world = new CommitWorld();
    const root = createRoot(world, { onError: (error) => assert.fail(error) });
    const scene = (extra: boolean) =>
      createElement(
        Fragment,
        null,
        createElement(StaticSubtree, { count }),
        extra
          ? createElement(
              Entity,
              { id: "inserted" },
              createElement(Scalar, { value: 7 }),
            )
          : null,
      );
    try {
      await root.render(scene(false));
      const inserted = await counted(() => root.render(scene(true)));
      assert.equal(
        inserted.compared,
        0,
        `${count} stable components were needlessly field-diffed`,
      );
      assert.ok(
        inserted.described >= count * 2,
        "global structural validation must remain visible in work evidence",
      );
      assert.deepEqual(
        world.calls.at(-1)!.map((operation) => operation.kind),
        ["create", "insertComponent"],
      );
      const removed = await counted(() => root.render(scene(false)));
      assert.equal(removed.compared, 0);
      assert.deepEqual(
        world.calls.at(-1)!.map((operation) => operation.kind),
        ["delete"],
      );
    } finally {
      await root.unmount();
    }
  }
});

for (const structural of [false, true]) {
  test(`a checkpointed snapshot cannot consume a newer ${structural ? "structural" : "field"} capture's changes`, async () => {
    const world = new CommitWorld();
    const commits = new ReactWorldCommits(world, {
      onError: (error) => assert.fail(error),
    });
    const scene = (serial: number): ReactWorldDescription => {
      const scalar = {
        identity: 2,
        entity: 1,
        component: SCALAR,
        fields: new Map([[12, { kind: "f32" as const, value: serial }]]),
      };
      return {
        signature: String(serial),
        serial,
        assets: [],
        animations: [],
        links: [],
        entities: [
          {
            identity: 1,
            symbolicId: "leaf",
            kind: "declared",
            parent: undefined,
          },
        ],
        components: [
          scalar,
          ...(structural && serial >= 3
            ? [
                {
                  identity: 3,
                  entity: 1,
                  component: TRANSFORM,
                  fields: new Map(),
                },
              ]
            : []),
        ],
        ...(serial > 1 && !(structural && serial === 3)
          ? {
              changes: {
                base: serial - 1,
                entities: new Map(),
                components: new Map([[0, scalar]]),
              },
            }
          : {}),
      };
    };
    try {
      await commits.capture(scene(1));
      const leaf = created(world, "leaf");
      const older = commits.capture(scene(2));
      commits.checkpoint();
      // Both snapshots are queued before either starts applying. The
      // checkpoint prevents replacing the older render slot.
      const newer = commits.capture(scene(3));
      await Promise.all([older, newer]);
      assert.deepEqual(world.calls[1], [setValue(leaf, 2)]);
      assert.deepEqual(world.calls[2], [
        setValue(leaf, 3),
        ...(structural
          ? [
              {
                kind: "insertComponent",
                entity: { kind: "handle", id: leaf },
                component: TRANSFORM,
                fields: [],
                adopt: true,
              },
            ]
          : []),
      ]);
      // A following field-only render must resume incremental commits.
      await commits.capture(scene(4));
      assert.deepEqual(world.calls[3], [setValue(leaf, 4)]);
    } finally {
      await commits.dispose();
    }
  });
}

for (const refuseGate of [false, true]) {
  test(`a structural capture during ${refuseGate ? "rejected" : "accepted"} gate validation keeps its complete commit`, async () => {
    let release!: (page: InspectionPage) => void;
    let began!: () => void;
    const waiting = new Promise<void>((resolve) => {
      began = resolve;
    });
    const page = new Promise<InspectionPage>((resolve) => {
      release = resolve;
    });
    const world = Object.assign(new CommitWorld(), {
      inspectPage: async () => {
        began();
        return page;
      },
    });
    const gate = 91;
    world.components = {
      ...world.components,
      PresentationGate: { id: gate, fields: { open: { offset: 0, kind: 7 } } },
    };
    const errors: Error[] = [];
    const commits = new ReactWorldCommits(world, {
      onError: (error) => errors.push(error),
    });
    const scene = (serial: number, extra: boolean): ReactWorldDescription => ({
      signature: String(serial),
      serial,
      assets: [],
      animations: [],
      links: [],
      entities: [
        {
          identity: 1,
          symbolicId: "leaf",
          kind: "declared",
          parent: undefined,
        },
      ],
      components: [
        {
          identity: 2,
          entity: 1,
          component: SCALAR,
          fields: new Map([[12, { kind: "f32", value: 1 }]]),
        },
        ...(!refuseGate || !extra
          ? [
              {
                identity: 3,
                entity: 1,
                component: gate,
                managedGate: true as const,
                fields: new Map(),
              },
            ]
          : []),
        ...(extra
          ? [
              {
                identity: 4,
                entity: 1,
                component: TRANSFORM,
                fields: new Map(),
              },
            ]
          : []),
      ],
    });
    try {
      const older = commits.capture(scene(1, false)).then(
        () => undefined,
        (error: unknown) => error,
      );
      await waiting;
      const newer = commits.capture(scene(2, true));
      release({
        tick: 1n,
        time: 0,
        next: 0n,
        entities: refuseGate
          ? [
              {
                id: 777n,
                metadata: { symbolicId: "leaf", classes: [] },
                link: { parent: null, order: 0n },
                components: [{ component: gate, fields: { open: true } }],
              },
            ]
          : [],
        resources: [],
        renderDiagnostics: [],
      });
      const [failure] = await Promise.all([older, newer]);
      assert.equal(failure instanceof Error, refuseGate);
      assert.equal(errors.length, refuseGate ? 1 : 0);
      assert.ok(
        world.calls
          .flat()
          .some(
            (command) =>
              command.kind === "insertComponent" &&
              command.component === TRANSFORM,
          ),
        "new structural component must survive the older validation continuation",
      );
    } finally {
      await commits.dispose();
    }
  });
}
