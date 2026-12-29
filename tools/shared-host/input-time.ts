import { setTimeout as delay } from "node:timers/promises";

/** Node timers round down. Never deliver a scripted physical edge early. */
export async function waitUntil(deadline: number, signal?: AbortSignal) {
  while (performance.now() < deadline)
    await delay(deadline - performance.now(), undefined, { signal });
}
