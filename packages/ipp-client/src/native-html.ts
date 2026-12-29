import type { GuiClientInput } from "./gui-types.js";
import type { HtmlSource } from "./html-content.js";

/** Platform input sink for one acknowledged client-managed GUI target. */
export interface HtmlInputSink {
  input(input: GuiClientInput): void;
  /** Release native focus without retiring this target. */
  blur?(): void;
  release(): void;
}

/** A native Host adapter owns source registration and browser event delivery. */
export type NativeHtmlRegistration = (
  page: string,
  fail: (error: Error) => void,
  navigate: (url: string) => void,
) => Promise<HtmlSource>;

const NATIVE_HTML = Symbol.for("ipp.native-html");

interface NativeHtmlAdapter {
  register: NativeHtmlRegistration;
  https: boolean;
}

function adapter(host: object | undefined) {
  return (host as { [NATIVE_HTML]?: NativeHtmlAdapter } | undefined)?.[
    NATIVE_HTML
  ];
}

export function bindNativeHtmlSources(
  host: object,
  register: NativeHtmlRegistration,
  https = false,
): void {
  Object.defineProperty(host, NATIVE_HTML, {
    value: { register, https },
    configurable: true,
  });
}

export function nativeHtmlAvailable(
  host: object | undefined,
  kind: "local" | "https" = "local",
): boolean {
  const sources = adapter(host);
  return !!sources && (kind === "local" || sources.https);
}

/** Opens a bundled page or an HTTPS URL authorized by the native Host. */
export function registerNativeHtml(
  host: object,
  page: string,
  fail: (error: Error) => void,
  navigate: (url: string) => void,
): Promise<HtmlSource> {
  const register = adapter(host)?.register;
  if (!register)
    return Promise.reject(new Error("Native HTML content is unavailable"));
  return register(page, fail, navigate);
}
