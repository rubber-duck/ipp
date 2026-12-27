import { resolve } from "node:path";
import { runBrowserEnvironment } from "../../harness/browser.js";
import { presentingBuild, withPresentingHost } from "../../harness/hosts.js";
import { writeDataUrl } from "../../harness/evidence.js";

export async function renderPhysicsFrame(
  mode: "webgl" | "gles",
  directory: string,
  signal: AbortSignal,
) {
  const native = mode === "gles";
  const build = presentingBuild(native, { directory });
  await withPresentingHost(
    "physics-" + mode,
    build,
    signal,
    { native, operationTimeoutMs: 60000 },
    (endpoint) =>
      runBrowserEnvironment(
        "physics-render-" + mode,
        {
          workspace: process.cwd(),
          build,
          rendering: !native,
          operationTimeoutMs: 30000,
        },
        signal,
        async (env) => {
          await env.page.exposeFunction(
            "savePhysicsFrame",
            (label: string, url: string) =>
              writeDataUrl(
                resolve(env.evidence.directory, label + ".png"),
                url,
              ),
          );
          const report = await env.execute("fall and settle", {}, () =>
            env.page.evaluate(
              async ({ urls, endpoint }) => {
                const fixture = await import(
                  urls.origin + "/target/react-build/fixture-production.js"
                );
                const { selectedSystems } = fixture.sceneWorldOptions({
                  physics: true,
                });
                const contract = await import(urls.generated);
                const canvas = document.createElement("canvas");
                canvas.width = 128;
                canvas.height = 128;
                const client = endpoint
                  ? await contract.IppClient.connectTransport(
                      fixture.nativePresentationTransport(
                        endpoint.url,
                        endpoint.presentationUrl,
                      ),
                      { selectedSystems },
                    )
                  : await contract.IppClient.connectWorker(
                      urls.workerScript,
                      urls.wasm,
                      {
                        selectedSystems,
                        canvas: canvas.transferControlToOffscreen(),
                      },
                    );
                try {
                  return await fixture.renderPhysics(
                    client,
                    contract,
                    (
                      globalThis as unknown as {
                        savePhysicsFrame: (
                          label: string,
                          url: string,
                        ) => Promise<void>;
                      }
                    ).savePhysicsFrame,
                  );
                } finally {
                  await client.close();
                }
              },
              {
                urls: env.urls,
                endpoint,
              },
            ),
          );
          await env.evidence.record("physics capture", report);
        },
      ),
  );
}
