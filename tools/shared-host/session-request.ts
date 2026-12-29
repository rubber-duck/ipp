/** Loopback client shared by the shell launcher and long-running drivers. */
import { connect } from "node:net";

export interface SessionEndpoint {
  readonly name: string;
  readonly port: number;
}

/** A command sent as a JSON line on the session port. */
export interface SessionRequest {
  readonly command:
    | "capture"
    | "stop"
    | "options"
    | "action"
    | "inspect"
    | "reload";
  readonly args?: readonly string[];
  readonly out?: string;
}

/** Send one request to a session and wait for its reply. */
export function request(
  session: SessionEndpoint,
  body: SessionRequest,
  signal?: AbortSignal,
): Promise<Record<string, unknown>> {
  return new Promise((resolve, reject) => {
    const socket = connect({
      port: session.port,
      host: "127.0.0.1",
      ...(signal ? { signal } : {}),
    });
    let data = "";
    socket.setEncoding("utf8");
    socket.on("connect", () => socket.write(`${JSON.stringify(body)}\n`));
    socket.on("data", (chunk: string) => {
      data += chunk;
    });
    socket.on("error", reject);
    socket.on("end", () => {
      try {
        resolve(JSON.parse(data) as Record<string, unknown>);
      } catch {
        reject(new Error(`Session ${session.name} closed without a reply`));
      }
    });
  });
}
