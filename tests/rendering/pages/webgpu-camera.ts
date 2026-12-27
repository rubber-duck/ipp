import type { Client, HostClientBase } from "@ipp/client";
import { exerciseTransparency } from "../scenarios/transparency.js";

export async function exercise(configuration: {
  generatedModuleUrl: string;
  workerScriptUrl: string;
  wasmUrl: string;
}) {
  const canvas = document.createElement("canvas");
  canvas.width = 96;
  canvas.height = 64;
  document.body.replaceChildren(canvas);
  const contract = await import(configuration.generatedModuleUrl);
  const host: HostClientBase<Client> =
    await contract.IppHostClient.connectWorker(
      configuration.workerScriptUrl,
      configuration.wasmUrl,
      { canvas: canvas.transferControlToOffscreen(), timeoutMs: 20_000 },
    );
  try {
    return await exerciseTransparency(host);
  } finally {
    await host.close();
  }
}
