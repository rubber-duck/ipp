/** Target-independent public support consumed by generated clients and integrations. */
export {
  ClientBase,
  RequestNotSentError,
  RequestRejectedError,
  validateOptions,
} from "./client.js";
export type {
  Client,
  ClientClosure,
  AnimationWorldClient,
  AssetWorldClient,
  CameraWorldClient,
  CanvasWorldClient,
  PickingWorldClient,
  PhysicsWorldClient,
  RenderWorldClient,
  GuiWorldClient,
  ConnectOptions,
  LogLevel,
  SpatialWorldClient,
  WorkerConnectOptions,
  WorldConnectOptions,
  WorkerWorldConnectOptions,
  ResourceUrlMapping,
} from "./client.js";
export {
  BatchIdentities,
  type CommandBatchWriter,
  type CommandPageLimits,
  planCommandPages,
} from "./command-pages.js";
export { FieldKind } from "./types.js";
export {
  canvasOutput,
  outputProducer,
  sameOutputReference,
} from "./references.js";
export type * from "./types.js";
export { PortTransport } from "./transport.js";
export type {
  BatchIdentitySource,
  MessageTransport,
  TransportEvents,
} from "./transport.js";
export { createWorkerHost, workerTransport, openWorkerPort } from "./worker.js";
export type { WorkerHost, WorkerEndpoint } from "./worker.js";
export { browserRuntime } from "./browser.js";
export { textMetrics } from "./font-metrics.js";
export type { FontMetrics, TextMetrics } from "./font-metrics.js";

export {
  HostContractMismatchError,
  acceptHostAnnouncement,
  contractIdentity,
  hostContractRequest,
  hostHello,
  isHostContractReply,
  readHostAnnouncement,
  readHostContract,
  readHostContractDescriptor,
} from "./host-contract.js";
export type { ContractIdentity, HostAnnouncement } from "./host-contract.js";
export { webSocketTransport } from "./transport.js";
export { HostClientBase } from "./host-client.js";
export {
  HOST_MESSAGE_BYTES,
  WorldSelectionRequiredError,
} from "./host-protocol.js";
export { HostPhysicalInput, GuiPhysicalContext } from "./host-input.js";
export type {
  GuiPhysicalInput,
  GuiPickingBlocker,
  GuiPhysicalContextOptions,
  GuiPhysicalKey,
  GuiInputRoutingOutcome,
  GuiInputHit,
  GuiInputCancellation,
  GuiTextFence,
  GuiNativeTextState,
  GuiNativeEdit,
} from "./host-input.js";
export {
  HostPresentation,
  PresentationError,
  CaptureTransferError,
} from "./host-presentation.js";
export type {
  RootBinding,
  PresentationSurface,
  PresentationView,
  PresentedFrame,
  PresentedSource,
  PresentedCapture,
  PresentationViewport,
  PresentationFrameOptions,
  PresentationFailure,
} from "./host-presentation.js";
export type * from "./host-protocol.js";
export {
  WorldPersistenceHostClient,
  WorldGraphLoadError,
} from "./world-persistence-client.js";
export type {
  WorldLoadOptions,
  WorldTransferOptions,
  WorldGraphDescriptor,
  WorldGraphLoadResult,
} from "./world-persistence-client.js";

export * from "./dynamic-properties.js";

export { clientAssetSource } from "./asset-sources.js";

export * from "./surface-mapping.js";
export * from "./surface-config.js";
export * from "./gui-types.js";
export { createGuiAgent } from "./gui-agent.js";
export { guiAgentTools, guiAgentResultSchema } from "./gui-agent-schema.js";
export type * from "./gui-agent-types.js";
export {
  LifecycleWatchStartError,
  isLifecycleWatchRemoveError,
} from "./lifecycle-watches.js";

export { ClientDatasets } from "./datasets.js";
export type {
  DataBindingPage,
  ExpressionResult,
  ExpressionDriverStatus,
  DatasetColumn,
  DatasetContract,
  DatasetDelta,
  DatasetOutcome,
  DatasetPage,
  DatasetProducer,
  DatasetTransfer,
  DatasetValue,
  DatasetValueKind,
} from "./datasets.js";

export {
  BulkReadClient,
  type BulkReadReference,
  type BulkReadDescriptor,
  type BulkReadOptions,
} from "./bulk-reads.js";

export { SharedBufferProducer } from "./buffer-source.js";
export type {
  SharedBufferPublication,
  WorkerBufferSource,
} from "./buffer-source.js";

export { HostAssets } from "./asset-exports.js";
export type {
  AssetReadCapability,
  AssetReadSelection,
  AssetReadRepresentation,
  AssetExportFormat,
  AssetExportRead,
  AuthorizedAssetSource,
} from "./asset-exports.js";

export { htmlCanvasAvailable, registerHtml } from "./html-content.js";
export type { HtmlSource } from "./html-content.js";

export { htmlInputFor } from "./html-input.js";
export type { HtmlInputBinding } from "./html-input.js";

export {
  bindNativeHtmlSources,
  nativeHtmlAvailable,
  registerNativeHtml,
} from "./native-html.js";
export type { HtmlInputSink, NativeHtmlRegistration } from "./native-html.js";
