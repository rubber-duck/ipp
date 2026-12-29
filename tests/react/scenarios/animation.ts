import * as React from "react";
import { createRoot, Entity, Scalar } from "@ipp/react";
import {
  type ReactRuntimeConfiguration,
  connect,
  findEntity,
  rejectedMessage,
} from "../support/react-runtime.js";

export async function animationComponents(
  configuration: ReactRuntimeConfiguration,
) {
  const { client } = await connect(configuration);
  const { Animation, AnimationAsset, Asset, assetRef } = await import(
    "@ipp/react"
  );
  const { ResourceNotificationGate } = await import(
    "../support/resource-notification-gate.js"
  );
  const gate = new ResourceNotificationGate();
  const errors: string[] = [];
  const root = createRoot(gate.wrap(client), {
    onError: (error) => errors.push(error.message),
  });
  const ref = React.createRef<import("@ipp/react").AnimationHandle>();
  const peer = React.createRef<import("@ipp/react").AnimationHandle>();
  const scalar = client.components.Scalar!;
  const property = {
    component: scalar.id,
    offsets: [scalar.fields.value!.offset],
  };
  // A clip adds its change from its first key: here `change` per second.
  const clip = (change: number) => ({
    duration: 1,
    tracks: [
      {
        property,
        keys: [
          { time: 0, value: { kind: "f32" as const, value: 0 } },
          { time: 1, value: { kind: "f32" as const, value: change } },
        ],
      },
    ],
  });
  const checks: string[] = [];
  const check = (ok: boolean, message: string) => {
    if (!ok) throw new Error(message);
    checks.push(message);
  };
  const scene = (
    start: number,
    show = true,
    failed = false,
    playing?: boolean,
    destination = "anim-target",
    target: string | bigint = destination,
    retained?: string,
  ) =>
    React.createElement(
      React.StrictMode,
      null,
      show &&
        React.createElement(Animation, {
          key: "forward",
          source: assetRef("clip"),
          target,
          bindings: [{ track: 0, property }],
          ref,
          speed: 0,
          ...(playing === undefined ? {} : { playing }),
        }),
      React.createElement(
        Entity,
        { key: "target", id: destination },
        React.createElement(Scalar, { value: 10 }),
      ),
      React.createElement(
        Entity,
        { key: "peer", id: "anim-peer" },
        React.createElement(Scalar, { value: 20 }),
        show &&
          React.createElement(Animation, {
            source: assetRef("clip"),
            bindings: [{ track: 0, property }],
            ref: peer,
            speed: 0,
          }),
      ),
      retained &&
        React.createElement(Entity, { key: "retained", id: retained }),
      failed
        ? React.createElement(Asset, {
            key: "asset",
            id: "clip",
            kind: 10,
            data: start,
            encode: () => new Uint8Array([1, 2, 3]),
          })
        : React.createElement(AnimationAsset, {
            key: "asset",
            id: "clip",
            clip: clip(start),
          }),
    );
  const wait = async (status = "loaded") => {
    for (let i = 0; i < 100; i++) {
      await client.waitForFrame();
      await root.flush();
      if (root.getAsset("clip")?.status === status) return;
    }
    throw new Error(`Animation asset did not reach ${status}`);
  };
  const snapshot = async () => {
    const state = await client.inspect();
    const value = (id: string) =>
      findEntity(state, id)!.components.find(
        (component) => component.component === scalar.id,
      )!.fields.value;
    return {
      controllers: state.controllers ?? [],
      value: value("anim-target"),
      peer: value("anim-peer"),
    };
  };
  try {
    gate.hold(
      (resource) => resource.kind === 10 && resource.status === "loaded",
    );
    await root.render(scene(2));
    await gate.wait(client);
    const handle = ref.current!;
    await handle.play();
    await handle.pause();
    await handle.seek(0.5);
    await peer.current!.play();
    await peer.current!.pause();
    await peer.current!.seek(0.25);
    check(
      (await snapshot()).controllers.length === 0,
      "refs accept playback intent before assets load without creating unready controllers",
    );
    gate.release();
    await wait();
    const first = await snapshot();
    check(
      first.controllers.length === 2 &&
        first.value === 11 &&
        first.peer === 20.5,
      "forward and enclosing targets share a clip with independent playback under StrictMode",
    );
    const ids = first.controllers.map((controller) => controller.id);
    gate.hold(
      (resource) => resource.kind === 10 && resource.status === "loaded",
    );
    await root.render(scene(10));
    await gate.wait(client);
    check(
      (await snapshot()).value === 11,
      "pending replacement keeps the previous animated value",
    );
    gate.hold(() => false);
    await root.render(scene(20));
    await wait();
    gate.release();
    await root.flush();
    const replacement = await snapshot();
    check(
      replacement.value === 20 &&
        replacement.peer === 25 &&
        replacement.controllers.every(
          (controller, index) =>
            controller.id === ids[index] &&
            controller.state === "paused" &&
            controller.time === first.controllers[index]!.time,
        ),
      "ready replacement preserves controller identity time and paused state and ignores superseded completion",
    );
    await root.render(scene(30, true, true));
    await wait("failed");
    check(
      (await snapshot()).value === 20 &&
        errors.some((message) => message.includes("failed")),
      "failed replacement preserves the previous controller binding",
    );
    await root.render(scene(20));
    await wait();
    await handle.stop();
    check(
      (await snapshot()).value === 10,
      "stop subtracts the contribution from the component value",
    );
    await handle.restart();
    await handle.pause();
    await handle.seek(0.75);
    check(
      (await snapshot()).value === 25,
      "restart pause and seek control real Host playback",
    );
    await root.render(scene(20, true, false, true));
    check(
      (await snapshot()).controllers[0]?.state === "playing",
      "live playing prop resumes the existing native controller",
    );
    await root.render(scene(20, true, false, false));
    const controlled = await snapshot();
    check(
      controlled.controllers[0]?.state === "paused" &&
        controlled.controllers[0]?.id === ids[0],
      "live playing prop pauses without replacing controller identity",
    );
    const old = findEntity(await client.inspect(), "anim-target")!;
    await root.render(scene(20, true, false, true, "anim-target", old.id));
    await root.render(scene(20, true, false, true, "replacement"));
    const retargeted = await client.inspect();
    const moved = retargeted.controllers?.[0];
    const destination = findEntity(retargeted, "replacement")!;
    check(
      moved?.id === ids[0] &&
        moved?.state === "playing" &&
        moved.time === 0.75 &&
        moved.description.drivers[0]!.target === destination.id &&
        !retargeted.entities.some((entity) => entity.id === old.id) &&
        destination.components.find((c) => c.component === scalar.id)!.fields
          .value === 25,
      "raw target retargets to a fresh entity without losing playback, time or its contribution",
    );
    await handle.pause();
    gate.hold(
      (resource) => resource.kind === 10 && resource.status === "loaded",
    );
    // The old entity stays, but the Scalar it owned is removed. Delay
    // notification of the new clip until after the replacement is visible.
    await root.render(
      scene(
        40,
        true,
        false,
        false,
        "anim-target",
        "anim-target",
        "replacement",
      ),
    );
    await gate.wait(client);
    const retained = findEntity(await client.inspect(), "replacement")!;
    const returned = await snapshot();
    check(
      retained.id === destination.id &&
        !retained.components.some((c) => c.component === scalar.id) &&
        returned.controllers[0]?.id === ids[0] &&
        returned.controllers[0]?.time === 0.75 &&
        returned.controllers[0]?.state === "paused" &&
        returned.value === 25,
      "component retirement rebinds the acknowledged track while the new clip is pending",
    );
    gate.release();
    await wait();
    const ready = await snapshot();
    check(
      ready.controllers[0]?.id === ids[0] &&
        ready.controllers[0]?.state === "paused" &&
        ready.controllers[0]?.time === 0.75 &&
        ready.value === 40,
      "the ready clip takes over at the preserved time on the new target",
    );
    await root.render(scene(40, false));
    check(
      (await snapshot()).controllers.length === 0 &&
        (await snapshot()).peer === 20,
      "removing Animation deletes controllers and subtracts their contributions",
    );
    check(
      (await rejectedMessage(handle.play())).includes("unmounted"),
      "retained refs cannot control an unmounted declaration",
    );
    gate.hold(
      (resource) => resource.kind === 10 && resource.status === "loaded",
    );
    await root.render(scene(50));
    await gate.wait(client);
    await ref.current!.play();
    await root.unmount();
    gate.release();
    check(
      (await client.inspect()).controllers?.length === 0,
      "pending unmount cancels playback and late loading cannot recreate controllers",
    );
    return checks;
  } finally {
    gate.release();
    await root.unmount();
    await client.close();
  }
}
