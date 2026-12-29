/** Persistent gallery commands through the maintained Node session launcher. */
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { readFile } from "node:fs/promises";
import { resolve } from "node:path";
import type { RgbaImage } from "../../../tools/shared-host/images.js";
import { decodePng } from "../../../tools/shared-host/png.js";
import {
  request,
  type SessionEndpoint,
  type SessionRequest,
} from "../../../tools/shared-host/session-request.js";

const execute = promisify(execFile);

export interface NativeGalleryReply {
  readonly files: readonly string[];
  readonly report: Record<string, unknown>;
}

/** Process arrangement is confined to this driver; assertions use its public operations. */
export class NativeGalleryDriver {
  private session: SessionEndpoint | undefined;

  constructor(
    readonly workspace: string,
    readonly hostDirectory: string,
    readonly name: string,
  ) {}

  private async cli(args: readonly string[], signal?: AbortSignal) {
    const result = await execute(
      process.execPath,
      [
        resolve(this.workspace, "tools/shared-host/shared-host.mjs"),
        ...args,
        "--host",
        this.hostDirectory,
        "--json",
      ],
      {
        cwd: this.workspace,
        ...(signal ? { signal } : {}),
        maxBuffer: 16 << 20,
      },
    );
    return result.stdout;
  }

  async start(scene: string, args: readonly string[], signal: AbortSignal) {
    this.session = JSON.parse(
      await this.cli(["gallery", scene, "--name", this.name, ...args], signal),
    ) as SessionEndpoint;
  }

  /** Chart polling and interaction share the CLI's session protocol without
   * launching Node and hashing the bundle's inputs for every observation. */
  async send(
    command: "inspect" | "action",
    args: readonly string[],
    signal: AbortSignal,
  ): Promise<NativeGalleryReply> {
    return this.exchange({ command, args }, signal);
  }

  private async exchange(
    body: SessionRequest,
    signal: AbortSignal,
  ): Promise<NativeGalleryReply> {
    if (!this.session) throw new Error("No running gallery session");
    const reply = await request(this.session, body, signal);
    if (!reply.ok) throw new Error(String(reply.error));
    return reply as unknown as NativeGalleryReply;
  }

  async call(
    command: string,
    args: readonly string[] = [],
    signal?: AbortSignal,
  ): Promise<NativeGalleryReply> {
    return JSON.parse(
      await this.cli(["session", command, this.name, ...args], signal),
    ) as NativeGalleryReply;
  }

  async capture(
    out: string,
    signal: AbortSignal,
    viaCli = false,
  ): Promise<RgbaImage> {
    const reply = viaCli
      ? await this.call("capture", ["--out", out], signal)
      : await this.exchange({ command: "capture", out: resolve(out) }, signal);
    if (!reply.files[0])
      throw new Error("Native gallery did not return a PNG capture");
    return decodePng(await readFile(reply.files[0]));
  }

  async close() {
    await this.cli(["session", "stop", this.name]);
    this.session = undefined;
  }
}
