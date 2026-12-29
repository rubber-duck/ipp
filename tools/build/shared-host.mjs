/** Reuse the same source aliases and React singleton in development and performance clients. */
import { resolve } from "node:path";
import { build } from "esbuild";
import { workspace } from "./helpers.mjs";

export function bundleSharedHost(entryPoint, outfile, environment) {
  return build({
    absWorkingDir: workspace,
    entryPoints: [entryPoint],
    outfile,
    bundle: true,
    metafile: true,
    format: "esm",
    platform: "node",
    target: "node22",
    jsx: "automatic",
    conditions: ["development"],
    // Linked worktrees can share node_modules; resolve the authoring source here.
    alias: {
      "@ipp/react": resolve(workspace, "packages/ipp-react/src/index.ts"),
      "@ipp/react/canvas": resolve(
        workspace,
        "packages/ipp-react/src/canvas.ts",
      ),
      "@ipp/react/gui": resolve(workspace, "packages/ipp-react/src/gui.ts"),
      "@ipp/react/gui-kit": resolve(
        workspace,
        "packages/ipp-react/src/gui-kit.ts",
      ),
      "@ipp/react/gui-cartoon": resolve(
        workspace,
        "packages/ipp-react/src/gui-cartoon.ts",
      ),
      "@ipp/react/gui-cybertron": resolve(
        workspace,
        "packages/ipp-react/src/gui-cybertron.ts",
      ),
      "@ipp/react/gui-glass": resolve(
        workspace,
        "packages/ipp-react/src/gui-glass.ts",
      ),
      "@ipp/client": resolve(workspace, "packages/ipp-client/src/index.ts"),
    },
    sourcemap: "inline",
    // esbuild locates its native binary at run time.
    external: ["esbuild"],
    define: { "process.env.NODE_ENV": JSON.stringify(environment) },
    banner: {
      js: "import { createRequire as __sharedHostRequire } from 'node:module'; const require = __sharedHostRequire(import.meta.url);",
    },
    logLevel: "warning",
  });
}
