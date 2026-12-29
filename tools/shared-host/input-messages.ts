import type {
  GuiInputCancellation,
  GuiInputRoutingOutcome,
  GuiNativeEdit,
  GuiNativeTextState,
  GuiPhysicalContextOptions,
  GuiPhysicalInput,
  GuiTextFence,
  PresentationView,
  PresentationViewport,
} from "@ipp/client";

export interface InputEndpoint {
  url: string;
  client: string;
  clock: number;
  windowUrl?: string;
}

export interface DispatchedInput {
  armedAt: number;
  dispatchedAt: number;
  acknowledgedAt: number;
  outcome: GuiInputRoutingOutcome;
}

export type InputRequest =
  | { kind: "ready" | "release" | "close" }
  | { kind: "bind"; view: PresentationView; options: GuiPhysicalContextOptions }
  | { kind: "send"; input: GuiPhysicalInput; scheduled?: number }
  | { kind: "edit"; fence: GuiTextFence; edit: GuiNativeEdit }
  | { kind: "test"; event: number; x: number; y: number }
  | {
      kind: "nativeHtml";
      operation: number;
      source: number;
      payload: Uint8Array;
    };

export type ToInput =
  | { kind: "request"; id: number; request: InputRequest }
  | { kind: "observed"; id: number };

export type InputNotification =
  | {
      kind: "text";
      state: GuiNativeTextState | null;
      origin: "terminal" | "notification";
    }
  | { kind: "cancel"; event: GuiInputCancellation }
  | { kind: "resize"; viewport: PresentationViewport }
  | { kind: "input"; input: GuiPhysicalInput; outcome: GuiInputRoutingOutcome };

export type FromInput =
  | { kind: "result"; id: number; value: unknown }
  | { kind: "error"; id: number; error: Error }
  | { kind: "lost"; error: Error }
  | { kind: "revoked"; error: Error }
  | { kind: "event"; id: number; binding: number; event: InputNotification };
