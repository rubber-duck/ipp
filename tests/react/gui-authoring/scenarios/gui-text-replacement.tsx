import { createRef } from "react";
import type { Client } from "@ipp/client";
import {
  Animation,
  AnimationAsset,
  Asset,
  Children,
  Entity,
  assetRef,
  type AnimationHandle,
  type ReactWorldRoot,
} from "@ipp/react";
import { Layout, Style, Text } from "@ipp/react/gui";
import { check } from "../../../harness/page/checks.js";

/** Observe every structural publication, including those hidden by awaiting root.render. */
export async function guiTextReplacement(
  root: ReactWorldRoot,
  client: Client,
  font: Uint8Array<ArrayBuffer>,
  capture: (label: string) => Promise<Uint8Array>,
) {
  const playback = createRef<AnimationHandle>();
  const style = client.components.CanvasStyle!;
  const property = { component: style.id, offsets: [style.fields.x!.offset] };
  const scene = (
    face: number,
    label: string,
    hover = false,
    clock: string | null = "clock",
  ) => {
    const text = (
      <Text source={assetRef("retention-font")} text={label} font_size={24} />
    );
    const run = (
      <>
        {text}
        {!!(face & 1) && (
          <Children>
            <Entity id="weight">
              <Style x={1} />
              {text}
            </Entity>
          </Children>
        )}
      </>
    );
    return (
      <>
        <Asset
          id="retention-font"
          kind={17}
          data={font}
          encode={(bytes: Uint8Array<ArrayBuffer>) => bytes}
        />
        <AnimationAsset
          id="clock-clip"
          clip={{
            duration: 2,
            tracks: [
              {
                property,
                keys: [
                  { time: 0, value: { kind: "f32", value: 0 } },
                  { time: 2, value: { kind: "f32", value: 1 } },
                ],
              },
            ],
          }}
        />
        {clock && (
          <Entity id={clock}>
            <Style />
            <Animation
              ref={playback}
              source={assetRef("clock-clip")}
              bindings={[{ track: 0, property }]}
              looping
              autoPlay
            />
          </Entity>
        )}
        <Entity id="row">
          <Layout width={220} height={90} />
          <Style x={hover ? 14 : 10} y={40} />
          {face & 2 ? (
            <Children>
              <Entity id="shear">
                <Style rotation={-0.7} scale_x={1.1} scale_y={0.91} />
                <Children>
                  <Entity id="slope">
                    <Style rotation={0.87} />
                    {run}
                  </Entity>
                </Children>
              </Entity>
            </Children>
          ) : (
            run
          )}
        </Entity>
      </>
    );
  };
  await root.render(scene(1, "MMMMMMMM"));
  const deadline = performance.now() + 10000;
  while (root.getAsset("clock-clip")?.status !== "loaded") {
    check(performance.now() < deadline, "Clock clip did not load");
    await client.waitForFrame();
    await root.flush();
  }
  await root.flush();
  await playback.current!.play();
  const lit = (pixels: Uint8Array) =>
    pixels.reduce(
      (count, value, i) => count + Number(i % 4 === 0 && value > 150),
      0,
    );
  const initial = await capture("text-bold");
  check(lit(initial) > 100, "Missing initial bold text");
  const controller = (await client.inspect()).controllers?.[0];
  check(
    controller?.state === "playing",
    "Expected an unrelated playing controller",
  );
  const batch = client.batch.bind(client);
  const frames: Uint8Array[] = [];
  let publication = 0;
  let retargets = 0;
  let removals = 0;
  client.batch = async (operations) => {
    for (const command of operations) {
      if (command.kind === "updateAnimationController") retargets++;
      if (command.kind === "deleteAnimationController") removals++;
    }
    const result = await batch(operations);
    if (result.ok)
      frames.push(await capture(`text-publication-${publication++}`));
    return result;
  };
  try {
    // Starting at bold (1), visit each ordered pair of plain, bold, italic
    // and bold italic once. Change content even on a reused row of the same style.
    const faces = [0, 0, 1, 1, 2, 0, 2, 1, 3, 0, 3, 2, 2, 3, 3, 1];
    let last = initial;
    for (const [index, face] of faces.entries()) {
      if (index === 8) await playback.current!.stop();
      const label = index === 0 ? "I" : `row ${index}${"x".repeat(index % 4)}`;
      frames.length = 0;
      // Also replace the playing controller's target during a hierarchy
      // change, then remove the controller altogether in the last update.
      const clock = index < 6 ? "clock" : index < 15 ? "next-clock" : null;
      await root.render(scene(face, label, index % 2 === 1, clock));
      const settled = await capture(`text-settled-${index}`);
      check(lit(settled) > 5, "Missing replacement text");
      for (const pixels of frames)
        check(
          pixels.every((value, i) => value === settled[i]),
          `Mixed text publication ${index}: ${lit(pixels)} lit pixels, settled ${lit(settled)}`,
        );
      check(
        frames.length === 1,
        `Expected one visual batch, observed ${frames.length}`,
      );
      const state = await client.inspect();
      const present = (id: string) =>
        state.entities.some((entity) => entity.metadata.symbolicId === id);
      check(
        present("weight") === !!(face & 1) &&
          present("shear") === !!(face & 2) &&
          present("slope") === !!(face & 2),
        "Obsolete text hierarchy",
      );
      if (clock) {
        const current = state.controllers?.[0];
        const target = state.entities.find(
          (entity) => entity.metadata.symbolicId === clock,
        );
        check(
          current?.id === controller.id &&
            current.state === (index < 8 ? "playing" : "stopped") &&
            current.description.drivers[0]?.target === target?.id,
          "Controller lost its state or target during replacement",
        );
      } else {
        check(state.controllers?.length === 0, "Controller survived removal");
      }
      last = settled;
    }
    check(
      retargets === 1 && removals === 1,
      "Unexpected controller mutations during text updates",
    );
    frames.length = 0;
    for (let frame = 0; frame < 30; frame++) await client.waitForFrame();
    const stable = await capture("text-unchanged");
    check(
      !frames.length && stable.every((value, i) => value === last[i]),
      "Unchanged text republished or flickered",
    );
  } finally {
    client.batch = batch;
  }
}
