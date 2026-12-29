import { StrictMode, Suspense } from "react";
import type { Client, Command } from "@ipp/client";
import { signal, createRoot, Entity, PresentationGate } from "@ipp/react";
import { Style, Text } from "@ipp/react/gui";
import { check, until } from "../../../harness/page/checks.js";
import { deferred, entity } from "../pages/gui-authoring.js";

/** Verify authoring through an independent reader, including session turnover. */
export async function reactiveFields(
  open: () => Promise<Client>,
  peer: Client,
) {
  const client = await open();
  const batches: Command[][] = [];
  const writer = new Proxy(client, {
    get(target, key) {
      if (key === "batch")
        return (commands: Command[]) => {
          batches.push(commands);
          return target.batch(commands);
        };
      const value = Reflect.get(target, key, target);
      return typeof value === "function" ? value.bind(target) : value;
    },
  });
  const errors: Error[] = [];
  const onError = (error: Error) => errors.push(error);
  const root = createRoot(writer, { onError });
  const label = signal("initial");
  const opacity = signal(1);
  const clipped = signal(false);
  const names = ["bound-a", "bound-b"];
  const pending = deferred<void>();
  function Labels({ text, hidden }: { text: typeof label; hidden: boolean }) {
    if (hidden) throw pending.promise;
    return names.map((name) => (
      <Entity key={name} id={name}>
        <PresentationGate open />
        <Style opacity={opacity} clipped={clipped} />
        <Text text={text} />
      </Entity>
    ));
  }
  const scene = (text: typeof label, hidden = false) => (
    <StrictMode>
      <Suspense fallback={null}>
        <Labels text={text} hidden={hidden} />
      </Suspense>
    </StrictMode>
  );
  const component = peer.components.CanvasText!;
  const read = async (name: string) => {
    const row = await entity(peer, name);
    return {
      id: row.id,
      text: row.components.find((c) => c.component === component.id)?.fields
        .text,
      style: row.components.find(
        (c) => c.component === peer.components.CanvasStyle!.id,
      )?.fields,
    };
  };
  const first = () => read(names[0]!);
  const replacement = signal("latest");
  try {
    label.value = "before mount";
    await root.render(scene(label));
    const initial = await first();
    check(initial.text === "before mount", "Binding did not sample on mount");
    const count = batches.length;
    label.value = "intermediate";
    opacity.value = 0.5;
    clipped.value = true;
    label.value = "latest";
    // No flush or render may be needed to start delivery.
    await until(
      async () => batches.length,
      (n) => n > count,
      "Automatic field batch",
      { intervalMs: 1 },
    );
    await root.flushBindings();
    check(
      batches.length === count + 1 && batches[count]?.length === 4,
      "Expected one batch for changed components",
    );
    for (const name of names) {
      const row = await read(name);
      check(
        row.text === "latest" &&
          row.style?.opacity === 0.5 &&
          row.style.clipped === true,
        "Missing bound field values",
      );
    }
    await root.render(scene(replacement));
    label.value = "stale";
    await root.flushBindings();
    check(
      batches.length === count + 1,
      "Equal-value source replacement wrote fields",
    );
    const edit = await peer.batch([
      {
        kind: "setField",
        entity: { kind: "handle", id: initial.id },
        component: component.id,
        field: {
          offset: component.fields.text!.offset,
          value: { kind: "string", value: "peer" },
        },
      },
    ]);
    check(edit.ok, "Peer write failed");
    await root.render(scene(replacement));
    check(
      (await first()).text === "peer",
      "Unchanged binding overwrote the peer",
    );
    replacement.value = "acknowledged";
    await root.flushBindings();
    const updated = await first();
    check(
      updated.id === initial.id && updated.text === "acknowledged",
      "Lost the original entity",
    );
    await root.render(scene(replacement, true));
    const hiddenCount = batches.length;
    replacement.value = "while hidden";
    await root.flushBindings();
    check(
      batches.length === hiddenCount && (await first()).text === "acknowledged",
      "A suspended signal wrote while hidden",
    );
    pending.resolve();
    await root.render(scene(replacement));
    const visible = await first();
    check(
      visible.id === initial.id && visible.text === "while hidden",
      "Reveal lost the retained entity or missed the latest signal",
    );
    replacement.value = "visible";
    await root.flushBindings();
    check(
      (await first()).text === "visible",
      "Reveal did not restore the binding",
    );
    await client.close();
    await client.closed;
    const before = batches.length;
    replacement.value = "reconnected";
    await Promise.resolve();
    check(
      batches.length === before && (await first()).text === "visible",
      "Closed session kept authoring",
    );
    const adopted = createRoot(await open(), { onError });
    try {
      await adopted.render(scene(replacement));
      const row = await first();
      check(
        row.id === initial.id && row.text === "reconnected",
        "Remount did not adopt with current fields",
      );
    } finally {
      await adopted.unmount();
    }
    replacement.value = "after unmount";
    await Promise.resolve();
    check(
      (await first()).text === "reconnected",
      "Unmount leaked a field subscription",
    );
    const cleanup = createRoot(await open(), { onError });
    try {
      await cleanup.render(scene(replacement));
      await cleanup.clear();
      replacement.value = "after removal";
      await cleanup.flushBindings();
      check(
        !(await peer.inspect()).entities.some((row) =>
          names.includes(row.metadata.symbolicId ?? ""),
        ),
        "Clear left bound labels",
      );
    } finally {
      await cleanup.unmount();
    }
    check(!errors.length, errors.map((error) => error.message).join(", "));
  } finally {
    await root.unmount();
  }
}
