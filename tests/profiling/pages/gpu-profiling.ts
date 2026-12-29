/** Real Surface fixture with Host-owned profiling controls; rendering entry points are reused. */
import { renderDiagnostics } from "../../../packages/ipp-client/src/diagnostics.js";
import { hostProfiling } from "../../../packages/ipp-client/src/profiling.js";
import { surfaceFixture, clearWorkload } from "../../surfaces/pages/surface.js";
export * from "../../surfaces/pages/surface.js";

let captureId: string | undefined;
export async function profileStart(
  gpu: "off" | "frame" | "passes" | "all",
  glCalls = false,
) {
  const id = await hostProfiling(surfaceFixture.host).start({
    counters: false,
    gpu,
    glCalls,
  });
  captureId = id;
  return id;
}

export function profileStop() {
  return hostProfiling(surfaceFixture.host).stop();
}

export async function profileRelease() {
  if (captureId !== undefined)
    await hostProfiling(surfaceFixture.host).release(captureId);
  captureId = undefined;
}

export async function profileWorldIds() {
  return (await surfaceFixture.host.listWorlds()).map((world) =>
    String(world.id),
  );
}

/** Destroy only this fixture's attached Canvas Worlds after removing their Surfaces. */
export async function profileDestroyWorkloadWorlds() {
  const root = surfaceFixture.client.worldReference!.id;
  const descriptors = await surfaceFixture.host.listWorlds();
  const references = await Promise.all(
    descriptors
      .filter((world) => world.id !== root)
      .map((world) => surfaceFixture.host.resolveWorld(world.id)),
  );
  await clearWorkload();
  for (const reference of references)
    await surfaceFixture.host.destroyWorld(reference);
  return references.map((reference) => String(reference.id));
}

/** Observe ordinary draws before requesting a separate synchronous image readback. */
export async function awaitSurfaceRepaints(count: number) {
  const renderer = renderDiagnostics(surfaceFixture.host)!;
  const deadline = performance.now() + 10000;
  do {
    const { surfaces } = await renderer.statistics();
    if (surfaces.totalSurfaceCacheRepaints >= count) return;
    await new Promise<void>((resolve) =>
      requestAnimationFrame(() => resolve()),
    );
  } while (performance.now() < deadline);
  throw new Error(`Expected at least ${count} Surface cache repaints`);
}
