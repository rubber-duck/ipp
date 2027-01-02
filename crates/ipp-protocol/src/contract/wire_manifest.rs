//! Canonical, machine-readable wire contract for codecs and SDK generation.

use ipp_core::components::schema::{ContractSink, write_string};

pub(crate) const HOST_REQUEST_MAGIC_HEX: &str = "4950504802000000";
pub(crate) const HOST_RESPONSE_MAGIC_HEX: &str = "4950504102000000";

pub(crate) const fn host_magic(hex: &str) -> [u8; 8] {
    const fn digit(value: u8) -> u8 {
        match value {
            b'0'..=b'9' => value - b'0',
            b'a'..=b'f' => value - b'a' + 10,
            _ => panic!("invalid declared magic"),
        }
    }

    let bytes = hex.as_bytes();
    assert!(bytes.len() == 16);
    let mut output = [0; 8];
    let mut i = 0;
    while i < 8 {
        output[i] = digit(bytes[i * 2]) * 16 + digit(bytes[i * 2 + 1]);
        i += 1;
    }
    output
}

macro_rules! tag_spaces {
    ($($space:ident = $id:literal => $name:literal,)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u8)]
        pub(crate) enum TagSpace {
            $($space = $id,)+
        }

        pub(crate) const fn tag_space_name(space: TagSpace) -> &'static str {
            match space {
                $(TagSpace::$space => $name,)+
            }
        }
    };
}

tag_spaces! {
    Value = 1 => "value",
    Request = 2 => "request",
    Command = 3 => "command",
    Reference = 4 => "reference",
    Response = 5 => "response",
    Outcome = 6 => "outcome",
    Option = 8 => "option",
    // Tag spaces 9-12 are retired; retired tag spaces are never reused.
    AssetResourceStatus = 13 => "resource-status",
    SnapshotValue = 15 => "snapshot-value",
    SnapshotReference = 16 => "snapshot-reference",
    GeometryPickOutcome = 18 => "geometry-pick-outcome",
    LifecycleObservation = 19 => "lifecycle-observation",
    BatchErrorScope = 20 => "batch-error-scope",
    RuntimeFailureScope = 21 => "runtime-failure-scope",
    InspectionCollection = 22 => "inspection-collection",
    HostRequest = 23 => "host-request",
    HostResponse = 24 => "host-response",
    WorldSelector = 25 => "world-selector",
    AnimationTarget = 26 => "animation-target",
    PlaybackControl = 27 => "playback-control",
    PlaybackState = 28 => "playback-state",
    PlaybackEvent = 29 => "playback-event-kind",
    AnimationTransitionEasing = 30 => "animation-transition-easing",
    AnimationTransitionStartTime = 31 => "animation-transition-start-time",
    OutputKind = 32 => "output-kind",
    ViewTarget = 33 => "view-target",
    OperationEffect = 34 => "operation-effect",
    AttachmentReceiptState = 35 => "attachment-receipt-state",
    PresentationRequest = 36 => "presentation-request",
    PresentationResponse = 37 => "presentation-response",
    PresentationError = 38 => "presentation-error",
    LifecycleWatchChange = 39 => "lifecycle-watch-change",
    LifecycleWatchRecord = 41 => "lifecycle-watch-record",
    LifecycleMembershipResult = 42 => "lifecycle-membership-result",
    LifecycleTargetLifetime = 43 => "lifecycle-target-lifetime",
    LifecycleMembershipRejection = 44 => "lifecycle-membership-rejection",
    GuiPhysicalRequest = 46 => "gui-physical-request",
    GuiPhysicalEvent = 47 => "gui-physical-event",
    GuiPhysicalResponse = 48 => "gui-physical-response",
    GuiPhysicalButton = 49 => "gui-physical-button",
    GuiPhysicalKey = 50 => "gui-physical-key",
    GuiNativeEdit = 51 => "gui-native-edit",
    GuiPhysicalDisposition = 52 => "gui-physical-disposition",
    GuiAction = 53 => "gui-action",
    OutputTarget = 54 => "output-target",
    DatasetRequest = 55 => "dataset-request",
    DatasetResponse = 56 => "dataset-response",
    DatasetDelta = 57 => "dataset-delta",
    DatasetKind = 58 => "dataset-kind",
    DatasetValue = 59 => "dataset-value",
    ProfileRequest = 60 => "profile-request",
    ProfileStatus = 61 => "profile-status",
    ProfileGpuSampling = 62 => "profile-gpu-sampling",
    AssetExportRequest = 63 => "asset-export-request",
    AssetExportResponse = 64 => "asset-export-response",
    AssetRepresentation = 65 => "asset-representation",
    AssetExportFormat = 66 => "asset-export-format",
    GuiClientInput = 67 => "gui-client-input",
    AnimationMotionMode = 68 => "animation-motion-mode",
    PhysicsCallbackPhase = 69 => "physics-callback-phase",
    PresentationCapture = 70 => "presentation-capture",
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum FieldEncoding {
    U8 = 1,
    U16 = 2,
    U32 = 3,
    U64 = 4,
    FiniteF32 = 5,
    NonnegativeFiniteF64 = 6,
    Utf8 = 7,
    Bytes = 8,
    Named = 9,
    List = 10,
    Option = 11,
    Variant = 12,
    Union = 13,
    Bool = 14,
    Masked = 15,
    U8CountedList = 16,
    FiniteF64 = 17,
}

/// Byte fields bounded only by the complete message budget, declared once from
/// [`crate::MAX_MESSAGE_BYTES`] so manifests, encoders and generated codecs agree.
pub(crate) const MESSAGE_BYTES: u32 = crate::MAX_MESSAGE_BYTES as u32;
pub(crate) const MAX_ANIMATION_ENTITY_BINDINGS: u32 = MESSAGE_BYTES / 8;
/// Ordinary text and byte fields, declared once from [`crate::MAX_FIELD_BYTES`].
pub(crate) const FIELD_BYTES: u32 = crate::MAX_FIELD_BYTES as u32;
/// Inspection and entity-tree page records, from [`crate::INSPECTION_PAGE_RECORDS`].
const PAGE_RECORDS: u32 = crate::INSPECTION_PAGE_RECORDS as u32;
const _: () = assert!(crate::MAX_MESSAGE_BYTES == MESSAGE_BYTES as usize);

#[derive(Clone, Copy, Debug)]
pub(crate) struct WireField {
    pub(crate) name: &'static str,
    pub(crate) encoding: FieldEncoding,
    /// Maximum byte/count value for bounded encodings; zero means not applicable.
    pub(crate) limit: u32,
    /// Referenced layout or tag-space name for composite encodings.
    pub(crate) target: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct WireLayout {
    pub(crate) name: &'static str,
    pub(crate) fields: &'static [WireField],
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct WireTag {
    pub(crate) name: &'static str,
    pub(crate) space: TagSpace,
    pub(crate) value: u8,
    pub(crate) layout: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct AssetFormat {
    pub(crate) name: &'static str,
    pub(crate) type_id: u16,
    pub(crate) format: &'static str,
}

macro_rules! field {
    ($name:expr, $encoding:ident $(, $limit:expr)? $(=> $target:expr)?) => {
        WireField {
            name: $name,
            encoding: FieldEncoding::$encoding,
            limit: field!(@default 0 $(, $limit)?),
            target: field!(@default "" $(, $target)?),
        }
    };
    (@default $default:expr) => { $default };
    (@default $default:expr, $value:expr) => { $value };
}

// An inline variant declares only its payload. The envelope and discriminator
// belong to its tag space. Named records below spell out nonstandard framing.
macro_rules! fields {
    (HostRequest $payload:tt) => { fields!(@host HostRequest $payload) };
    (HostResponse $payload:tt) => { fields!(@host HostResponse $payload) };
    (@host $space:ident $payload:tt) => {
        fields!(@tag $space [field!("magic", U64), field!("connection", U64), field!("request_id", U64)] $payload)
    };
    (Request $payload:tt) => {
        fields!(@tag Request [field!("session", U64), field!("request_id", U64)] $payload)
    };
    (Response $payload:tt) => {
        fields!(@tag Response [field!("session", U64), field!("request_id", U64), field!("tick", U64)] $payload)
    };
    (Outcome $payload:tt) => {
        fields!(@tag Outcome [field!("batch_id", U64), field!("tick", U64)] $payload)
    };
    ($space:ident $payload:tt) => { fields!(@tag $space [] $payload) };
    (@tag $space:ident [$($header:expr),*] $payload:tt) => {
        fields!(@record [$($header,)* field!("tag", Variant => tag_space_name(TagSpace::$space))] $payload)
    };
    (@record [$($prefix:expr),*] [$($name:ident: $encoding:ident $(($limit:expr))? $(=> $target:literal)?),* $(,)?]) => {
        &[
            $($prefix,)*
            $(field!(stringify!($name), $encoding $(, $limit)? $(=> $target)?),)*
        ]
    };
}

// Layouts and tags are separate ordered sections of the hashed contract.
// Tags follow declaration order. @N is the layout's existing export slot,
// independent of its tag value. Check slots at compile time, including gaps.
const fn ordered_layouts<const N: usize>(entries: [(usize, WireLayout); N]) -> [WireLayout; N] {
    let mut layouts = [WireLayout {
        name: "",
        fields: &[],
    }; N];
    let mut i = 0;

    while i < N {
        let (slot, layout) = entries[i];
        assert!(!layout.name.is_empty() && layouts[slot].name.is_empty());
        layouts[slot] = layout;
        i += 1;
    }

    layouts
}

macro_rules! manifest {
    (
        records { $(@ $index:literal $record:literal $fields:tt;)+ }
        tags { $($space:ident $tag:ident = $value:expr => $name:literal $(@ $slot:literal $payload:tt)?;)+ }
    ) => {
        $(
            #[allow(dead_code)]
            pub(crate) const $tag: u8 = $value;
        )+

        pub(crate) const LAYOUTS: &[WireLayout] = &ordered_layouts([
            $(($index, WireLayout { name: $record, fields: fields!(@record [] $fields) }),)+
            $($(($slot, WireLayout { name: $name, fields: fields!($space $payload) }),)?)+
        ]);

        pub(crate) const TAGS: &[WireTag] = &[
            $(
                WireTag {
                    name: stringify!($tag),
                    space: TagSpace::$space,
                    value: $tag,
                    layout: $name,
                },
            )+
        ];
    };
}

manifest! {
    records {
        @15 "asset-export-format-value" [value: Variant => "asset-export-format"];
        @16 "asset-read-capability" [connection: U64, grant: U64];
        @17 "asset-export-source" [kind: U16, uri: Utf8(FIELD_BYTES), variant: U32];
        @29 "dataset-value-integer" [tag: Variant => "dataset-value", bits: U32];
        @38 "dataset-update" [deltas: List(crate::dataset::DELTAS as u32) => "dataset-delta"];
        @39 "dataset-delta" [tag: Variant => "dataset-delta"];
        @40 "dataset-request" [magic: U32, connection: U64, request_id: U64, tag: Variant => "dataset-request"];
        @43 "dataset-observation" [
            tag: Variant => "dataset-response", body: Bytes(crate::dataset::PAGE_BYTES as u32 - 25),
        ];
        @44 "dataset-create" [
            magic: U32, connection: U64, request_id: U64, tag: Variant => "dataset-request",
            name: Utf8(crate::dataset::NAME_BYTES as u32), kind: Union => "dataset-kind",
            schema: List(crate::dataset::COLUMNS as u32) => "dataset-column",
        ];
        @45 "dataset-column" [
            name: Utf8(crate::dataset::NAME_BYTES as u32), kind: Variant => "dataset-value",
            text_max_bytes: Option => "u64",
        ];
        @46 "dataset-begin" [
            magic: U32, connection: U64, request_id: U64, tag: Variant => "dataset-request",
            producer: U64, length: U64,
        ];
        @47 "dataset-chunk" [
            magic: U32, connection: U64, request_id: U64, tag: Variant => "dataset-request",
            transfer: U64, offset: U64, bytes: Bytes(crate::dataset::CHUNK_BYTES as u32),
        ];
        @48 "dataset-transfer" [
            magic: U32, connection: U64, request_id: U64, tag: Variant => "dataset-request",
            transfer: U64,
        ];
        @49 "dataset-created" [
            magic: U32, connection: U64, request_id: U64, tag: Variant => "dataset-response",
            producer: U64,
        ];
        @50 "dataset-producer" [
            magic: U32, connection: U64, request_id: U64, tag: Variant => "dataset-request",
            producer: U64,
        ];
        @51 "dataset-read" [
            magic: U32, connection: U64, request_id: U64, tag: Variant => "dataset-request",
            name: Utf8(crate::dataset::NAME_BYTES as u32), incarnation: U64, offset: U64, limit: U32,
        ];
        @52 "dataset-page" [
            magic: U32, connection: U64, request_id: U64, tag: Variant => "dataset-response",
            name: Utf8(crate::dataset::NAME_BYTES as u32), incarnation: U64,
            kind: Union => "dataset-kind",
            schema: List(crate::dataset::COLUMNS as u32) => "dataset-column", retained_rows: U64,
            retained_bytes: U64, allocated_bytes: U64, schema_bytes: U64, has_next: Bool,
            next_offset: U64, rows: List(crate::dataset::PAGE_ROWS as u32) => "dataset-row",
        ];
        @53 "dataset-row" [id: U64, values: List(crate::dataset::COLUMNS as u32) => "dataset-value"];
        @54 "dataset-value" [tag: Variant => "dataset-value"];
        @56 "dataset-values" [values: List(crate::dataset::COLUMNS as u32) => "dataset-value"];
        @60 "dataset-outcome" [
            magic: U32, connection: U64, request_id: U64, tag: Variant => "dataset-response",
            failed: Bool, committed_deltas: U64, assigned_rows: U64, last_assigned_row: U64,
        ];
        @61 "dataset-error" [
            magic: U32, connection: U64, request_id: U64, tag: Variant => "dataset-response",
            reason: Utf8(4096),
        ];
        @62 "gui-target" [world: Named => "world-reference", entity: U64, component: U16, incarnation: U64];
        // GUI System query records, read through inspection collections 6, 7 and 9.
        @63 "gui-focus" [target: Named => "gui-target", visible: Bool, part: U32];
        @64 "gui-pointer" [
            target: Named => "gui-target", pointer: U64, hovered: Bool, pressed: Bool, captured: Bool,
        ];
        @65 "gui-active-item" [group: U64, target: Named => "gui-target"];
        @73 "presentation-identity" [host: U64, serial: U64];
        @74 "root-binding" [
            output: Named => "output-reference", width: U32, height: U32,
            device_pixel_ratio: NonnegativeFiniteF64, generation: Named => "presentation-identity",
        ];
        @75 "presentation-surface" [id: U64, context: U64, max_width: U32, max_height: U32];
        @76 "presentation-view" [
            surface: Named => "presentation-surface", selection: U64, binding: Named => "root-binding",
        ];
        @77 "presented-source" [
            output: Named => "output-reference", minimum_tick: U64,
            publication: Named => "presentation-identity", tick: U64,
        ];
        @78 "presented-frame" [
            view: Named => "presentation-view", sequence: U64,
            publication: Named => "presentation-identity", draw_calls: U32, triangles: U32,
            failed_draw_calls: U32,
            sources: List(crate::host::presentation::MAX_PRESENTATION_SOURCES as u32) => "presented-source",
        ];
        @118 "gui-input-hit" [
            target: Named => "gui-target",
            path: List(crate::world::view_queries::MAX_CAMERA_PATH_DEPTH as u32) => "camera-attachment-reference",
        ];
        @155 "gui-native-caret-bounds" [x: FiniteF32, y: FiniteF32, width: FiniteF32, height: FiniteF32];
        @161 "gui-input-vector" [x: FiniteF32, y: FiniteF32];
        @162 "gui-picking-blocker" [world: Named => "world-reference", entity: U64, incarnation: U64];
        @163 "gui-physical-target" [
            world: Named => "world-reference", entity: U64, component: U16, incarnation: U64,
        ];
        @164 "gui-native-buffer" [byte_length: U32, state: Named => "gui-native-state"];
        @165 "gui-native-composition" [text: Utf8(FIELD_BYTES), selection_start: U32, selection_end: U32];
        @166 "gui-native-state" [
            target: Named => "gui-physical-target", generation: U64, text: Utf8(FIELD_BYTES),
            selection_start: U32, selection_end: U32, masked: Bool, client_input: Bool,
            composition: Option => "gui-native-composition", multiline: Bool, read_only: Bool,
            purpose: U8, caret_bounds: Option => "gui-native-caret-bounds",
        ];
        @191 "graph-node-name" [id: U32, symbolic_id: Utf8(FIELD_BYTES)];
        @192 "graph-node-metadata" [
            id: U32, symbolic_id: Utf8(FIELD_BYTES), persistent_id_low: U64, persistent_id_high: U64,
        ];
        @193 "graph-node-binding" [id: U32, world: Named => "world-reference"];
        @203 "bulk-read-reference" [connection: U64, read: U64];
        @205 "host-world" [
            id: U64, symbolic_id: Utf8(FIELD_BYTES), persistent_id_low: U64, persistent_id_high: U64,
        ];
        @206 "host-system-selection" [systems: List(1024) => "utf8-65536"];
        @207 "world-manifest" [
            systems: List(1024) => "utf8-65536", components: List(1024) => "u16",
            operations: List(32) => "u8",
        ];
        @214 "lifecycle-entity" [tag: Variant => "lifecycle-observation", entity: U64];
        @215 "lifecycle-component" [
            tag: Variant => "lifecycle-observation", entity: U64, component: U16,
            previous_incarnation: U64, incarnation: U64,
        ];
        @218 "render-state-patch" [
            mask: U16, showAllDebugGeometries: Masked(1) => "bool",
            debugGeometryColor: Masked(2) => "linear-rgb", ambientLight: Masked(4) => "linear-rgb",
        ];
        @219 "linear-rgb" [r: FiniteF32, g: FiniteF32, b: FiniteF32];
        @222 "physics-impact-time" [seconds: FiniteF32];
        @230 "physics-callback" [
            substep: U8, owner: U64, other: U64, phase: Variant => "physics-callback-phase",
            value: FiniteF32,
        ];
        @231 "physics-contact-force" [
            substep: U8, a: U64, b: U64, total_force: Named => "world-point", total_magnitude: FiniteF32,
            strongest_direction: Named => "world-point", strongest_magnitude: FiniteF32,
        ];
        @232 "physics-topology-event" [
            substep: U8, remeshed: Bool, body: U64, piece: U32, revision: U32, piece_count: U32,
            particles: U32, faces: U32, torn_edges: U32, torn_cells: U32,
        ];
        @235 "physics-query-result" [hits: List(crate::MAX_PHYSICS_QUERY_HITS as u32) => "physics-query-hit"];
        @236 "physics-query-hit" [
            collider: U64, feature: U8, feature_index: U32, distance: FiniteF32,
            time: Option => "physics-impact-time", point: Option => "world-point",
            normal: Option => "world-point",
        ];
        @238 "physics-collision" [substep: U8, a: U64, b: U64, flags: U8];
        @242 "world-point" [x: FiniteF32, y: FiniteF32, z: FiniteF32];
        @247 "camera-attachment-reference" [
            parent: Named => "world-reference", anchor: U64, incarnation: U64, revision: U64,
        ];
        @251 "view-viewport" [width: U32, height: U32, device_pixel_ratio: NonnegativeFiniteF64];
        @252 "publication-reference" [host: U64, revision: U64];
        @253 "view-descriptor" [
            output: Named => "output-reference", publication: Named => "publication-reference",
            viewport: Named => "view-viewport",
        ];
        @254 "view-path-entry" [world: Named => "world-reference", anchor: U64];
        @257 "plot-row-hit" [series: U32, row_id: U64];
        @258 "pick-view-plane" [
            point_x: FiniteF32, point_y: FiniteF32, point_z: FiniteF32, normal_x: FiniteF32,
            normal_y: FiniteF32, normal_z: FiniteF32,
        ];
        @260 "metadata" [
            symbolic_id: Option => "utf8-65536",
            classes: List(crate::MAX_METADATA_CLASSES as u32) => "utf8-65536",
        ];
        @261 "field" [offset: U32, value: Union => "value"];
        @262 "component" [type_id: U16, fields: List(crate::MAX_INSPECTED_FIELDS as u32) => "snapshot-field"];
        @263 "snapshot-field" [offset: U32, value: Union => "snapshot-value"];
        @264 "entity" [
            id: U64, metadata: Named => "metadata", parent: U64, order_low: U64, order_high: U64,
            components: List(crate::MAX_INSPECTED_COMPONENTS as u32) => "component",
        ];
        @265 "alias-handle" [alias: U32, handle: U64];
        @266 "symbol-handle" [symbol: Utf8(FIELD_BYTES), handle: U64];
        @399 "lifecycle-watch-target" [
            entity: U64, component: U16, lifetime: Bool,
            fields: List(crate::world::lifecycle_watch::MAX_LIFECYCLE_VALUE_FIELDS as u32) => "u32",
        ];
        @274 "lifecycle-watch-cut" [sequence: U64, tick: U64];
        @278 "lifecycle-watch-baseline" [
            generation: U64, target: Named => "lifecycle-watch-target",
            lifetime: Union => "lifecycle-target-lifetime",
        ];
        // Snapshot-encoded field values in the target's field order.
        @281 "lifecycle-watch-values" [
            fields: List(crate::world::lifecycle_watch::MAX_LIFECYCLE_VALUE_FIELDS as u32) => "snapshot-field",
        ];
        @284 "resource" [
            id: U64, kind: U16, source: Utf8(FIELD_BYTES), variant: U32,
            status: Union => "resource-status", representation: Named => "asset-representation",
        ];
        @285 "asset-representation" [
            decoded: Bool, graphics_ready: Option => "bool", source_bytes: U64, resident_bytes: U64,
            graphics_bytes: Option => "u64",
        ];
        @286 "render-diagnostic" [entity: U64, reason: Utf8(FIELD_BYTES)];
        // A whole schema rows table in the component's row layout.
        @299 "world-reference" [id: U64, incarnation: U64];
        @300 "output-reference" [world: Named => "world-reference", target: Union => "output-target"];
        @305 "canvas-extent" [width: FiniteF32, height: FiniteF32];
        @306 "canvas-density" [units_per_metre: FiniteF32];
        @307 "canvas-state" [extent: Named => "canvas-extent", density: Named => "canvas-density"];
        @308 "canvas-state-update" [
            mask: U16, extent: Masked(1) => "canvas-extent", density: Masked(2) => "canvas-density",
        ];
        @310 "gui-preferences-update" [mask: U16, reducedMotion: Masked(1) => "bool"];
        // Canvas System query record, read through inspection collection 8.
        @312 "canvas-evaluated-extent" [extent: Named => "canvas-extent", tick: U64];
        @313 "canvas-state-record" [
            state: Named => "canvas-state", evaluated: Option => "canvas-evaluated-extent",
        ];
        @326 "entity-placement" [parent: Option => "reference-value", before: Option => "reference-value"];
        @327 "reference-value" [value: Union => "reference"];
        // One applied effect at its zero-based operation index, in core order.
        @352 "applied-operation-effect" [operation: U32, effect: Union => "operation-effect"];
        @353 "attachment-effect" [
            tag: Variant => "operation-effect", receipt: U64, parent: Named => "world-reference",
            anchor: U64, incarnation: U64, revision: U64, child: Option => "world-reference",
        ];
        // GUI System query record, read through inspection collection 10.
        @361 "gui-preferences" [reduced_motion: Bool];
        @363 "entity-tree-node" [id: U64, parent: U64, order_low: U64, order_high: U64, depth: U16];
        @364 "animation-controller" [
            state: Named => "controller-state", description: Named => "controller-description",
            motion: Option => "animation-motion-state",
            transition: Option => "controller-transition-state",
        ];
        @365 "animation-motion-number" [value: FiniteF64];
        @369 "animation-motion-state" [
            mode: Union => "animation-motion-mode", min: NonnegativeFiniteF64, max: NonnegativeFiniteF64,
            velocity: FiniteF64,
        ];
        @370 "animation-motion-control" [
            mode: Union => "animation-motion-mode", min: NonnegativeFiniteF64, max: NonnegativeFiniteF64,
            position: Option => "animation-motion-number", velocity: Option => "animation-motion-number",
        ];
        @371 "controller-transition-state" [
            duration: NonnegativeFiniteF64, elapsed: NonnegativeFiniteF64, easing: U32, pending: Bool,
        ];
        @372 "controller-description" [
            speed: FiniteF32, looping: Bool, drivers: List(u32::MAX) => "animation-driver",
        ];
        @373 "animation-driver" [
            source: Utf8(FIELD_BYTES), variant: U32, track: U32, target: U64,
            property: Named => "animation-property",
            entity_bindings: List(MAX_ANIMATION_ENTITY_BINDINGS) => "u64", weight: FiniteF32,
            additive: Bool, reference_time: FiniteF32, repeat: Bool,
        ];
        @403 "batch-animation-driver" [
            source: Utf8(FIELD_BYTES), variant: U32, track: U32, target: Union => "reference",
            property: Named => "animation-property",
            entity_bindings: List(MAX_ANIMATION_ENTITY_BINDINGS) => "reference-value", weight: FiniteF32,
            additive: Bool, reference_time: FiniteF32, repeat: Bool,
        ];
        @374 "animation-property" [target: Union => "animation-target"];
        @375 "animation-target-entity-link" [kind: Variant => "animation-target"];
        @376 "animation-target-property" [
            kind: Variant => "animation-target", component: U16,
            indices: List(crate::MAX_ANIMATION_TARGET_INDICES as u32) => "animation-index",
        ];
        @377 "animation-target-dynamic" [
            kind: Variant => "animation-target", component: U16, name: Utf8(FIELD_BYTES),
        ];
        @378 "animation-target-joints" [
            kind: Variant => "animation-target",
            indices: List(crate::MAX_ANIMATION_TARGET_INDICES as u32) => "animation-index",
        ];
        @379 "animation-index" [value: U32];
        @386 "controller-state" [id: U64, state: U32, time: NonnegativeFiniteF64];
        @387 "playback-event" [controller: Named => "controller-state", kind: U32, reason: Utf8(FIELD_BYTES)];
    }

    tags {
        GuiClientInput GUI_CLIENT_INPUT_KEY = 0 => "gui-client-key" @104 [
            key: Utf8(64), code: Utf8(64), modifiers: U8, repeat: Bool, pressed: Bool,
        ];
        GuiClientInput GUI_CLIENT_INPUT_TEXT = 1 => "gui-client-text" @105 [
            text: Utf8(65536), paste: Bool, structured: Option => "utf8-65536",
        ];
        GuiClientInput GUI_CLIENT_INPUT_POINTER = 2 => "gui-client-pointer" @106 [
            pointer: U64, phase: U8, button: U8, point: Named => "gui-input-vector",
        ];
        GuiClientInput GUI_CLIENT_INPUT_WHEEL = 3 => "gui-client-wheel" @107 [
            point: Named => "gui-input-vector", delta: Named => "gui-input-vector",
        ];

        DatasetRequest DATASET_REQUEST_CREATE = 0 => "dataset-create";
        DatasetRequest DATASET_REQUEST_BEGIN = 1 => "dataset-begin";
        DatasetRequest DATASET_REQUEST_CHUNK = 2 => "dataset-chunk";
        DatasetRequest DATASET_REQUEST_FINISH = 3 => "dataset-transfer";
        DatasetRequest DATASET_REQUEST_CANCEL = 4 => "dataset-transfer";
        DatasetRequest DATASET_REQUEST_RELEASE = 5 => "dataset-producer";
        DatasetRequest DATASET_REQUEST_DESTROY = 6 => "dataset-producer";
        DatasetRequest DATASET_REQUEST_READ = 7 => "dataset-read";
        DatasetRequest DATASET_REQUEST_BINDING_VIEW = 8 => "dataset-binding-view" @41 [
            session: U64, entity: U64, offset: U64, limit: U32,
        ];
        DatasetRequest DATASET_REQUEST_DRIVER_STATUS = 9 => "dataset-driver-status" @42 [
            session: U64, entity: U64,
        ];

        DatasetResponse DATASET_RESPONSE_BINDING_VIEW = 7 => "dataset-observation";
        DatasetResponse DATASET_RESPONSE_DRIVER_STATUS = 8 => "dataset-observation";
        DatasetResponse DATASET_RESPONSE_CREDIT = 0 => "empty";
        DatasetResponse DATASET_RESPONSE_CREATED = 1 => "dataset-created";
        DatasetResponse DATASET_RESPONSE_OUTCOME = 2 => "dataset-outcome";
        DatasetResponse DATASET_RESPONSE_COMPLETE = 3 => "empty";
        DatasetResponse DATASET_RESPONSE_PAGE = 4 => "dataset-page";
        DatasetResponse DATASET_RESPONSE_ERROR = 5 => "dataset-error";
        DatasetResponse DATASET_RESPONSE_REFUSED = 6 => "dataset-error";

        DatasetDelta DATASET_DELTA_APPEND = 0 => "dataset-append" @55 [
            rows: List((crate::dataset::UPDATE_BYTES / 4) as u32) => "dataset-values",
        ];
        DatasetDelta DATASET_DELTA_INSERT = 1 => "dataset-insert" @57 [
            index: U64, rows: List((crate::dataset::UPDATE_BYTES / 4) as u32) => "dataset-values",
        ];
        DatasetDelta DATASET_DELTA_EDIT = 2 => "dataset-edit" @58 [
            row: U64, values: List(crate::dataset::COLUMNS as u32) => "dataset-value",
        ];
        DatasetDelta DATASET_DELTA_REMOVE = 3 => "dataset-remove" @59 [row: U64];

        DatasetKind DATASET_KIND_BUFFER = 0 => "empty";
        DatasetKind DATASET_KIND_STREAMING = 1 => "empty";

        DatasetValue DATASET_VALUE_F32 = ipp_core::components::DynamicPropertyKind::F32 as u8 => "dataset-value-f32" @28 [
            value_bits: U32,
        ];
        DatasetValue DATASET_VALUE_I32 = ipp_core::components::DynamicPropertyKind::I32 as u8 => "dataset-value-integer";
        DatasetValue DATASET_VALUE_U32 = ipp_core::components::DynamicPropertyKind::U32 as u8 => "dataset-value-integer";
        DatasetValue DATASET_VALUE_BOOL = ipp_core::components::DynamicPropertyKind::Bool as u8 => "dataset-value-bool" @30 [
            value: Bool,
        ];
        DatasetValue DATASET_VALUE_VEC2 = ipp_core::components::DynamicPropertyKind::Vec2 as u8 => "dataset-value-vec2" @32 [
            lane0_bits: U32, lane1_bits: U32,
        ];
        DatasetValue DATASET_VALUE_VEC3 = ipp_core::components::DynamicPropertyKind::Vec3 as u8 => "dataset-value-vec3" @33 [
            lane0_bits: U32, lane1_bits: U32, lane2_bits: U32,
        ];
        DatasetValue DATASET_VALUE_VEC4 = ipp_core::components::DynamicPropertyKind::Vec4 as u8 => "dataset-value-vec4" @34 [
            lane0_bits: U32, lane1_bits: U32, lane2_bits: U32, lane3_bits: U32,
        ];
        DatasetValue DATASET_VALUE_MAT2 = ipp_core::components::DynamicPropertyKind::Mat2 as u8 => "dataset-value-mat2" @35 [
            lane0_bits: U32, lane1_bits: U32, lane2_bits: U32, lane3_bits: U32,
        ];
        DatasetValue DATASET_VALUE_MAT3 = ipp_core::components::DynamicPropertyKind::Mat3 as u8 => "dataset-value-mat3" @36 [
            lane0_bits: U32, lane1_bits: U32, lane2_bits: U32, lane3_bits: U32, lane4_bits: U32,
            lane5_bits: U32, lane6_bits: U32, lane7_bits: U32, lane8_bits: U32,
        ];
        DatasetValue DATASET_VALUE_MAT4 = ipp_core::components::DynamicPropertyKind::Mat4 as u8 => "dataset-value-mat4" @37 [
            lane0_bits: U32, lane1_bits: U32, lane2_bits: U32, lane3_bits: U32, lane4_bits: U32,
            lane5_bits: U32, lane6_bits: U32, lane7_bits: U32, lane8_bits: U32, lane9_bits: U32,
            lane10_bits: U32, lane11_bits: U32, lane12_bits: U32, lane13_bits: U32, lane14_bits: U32,
            lane15_bits: U32,
        ];
        DatasetValue DATASET_VALUE_TEXT = ipp_core::components::DynamicPropertyKind::Text as u8 => "dataset-value-text" @31 [
            value: Utf8(crate::dataset::UPDATE_BYTES as u32),
        ];

        GuiPhysicalRequest GUI_PHYSICAL_REQUEST_OPEN = 0 => "gui-physical-open" @100 [
            view: Named => "presentation-view",
            presented_pointer_edges: Bool,
            blockers: List(MESSAGE_BYTES / 32) => "gui-picking-blocker",
        ];
        GuiPhysicalRequest GUI_PHYSICAL_REQUEST_CLOSE = 1 => "gui-physical-close" @101 [context: U64];
        GuiPhysicalRequest GUI_PHYSICAL_REQUEST_EVENT = 2 => "gui-physical-event" @102 [
            context: U64, input: Union => "gui-physical-event",
        ];
        GuiPhysicalRequest GUI_PHYSICAL_REQUEST_TEXT = 3 => "gui-physical-text" @108 [
            context: U64, target: Named => "gui-physical-target", generation: U64,
            edit: Union => "gui-native-edit",
        ];
        GuiPhysicalRequest GUI_PHYSICAL_REQUEST_CLIENT = 4 => "gui-physical-client" @103 [
            context: U64, target: Named => "gui-physical-target", generation: U64,
            event: Union => "gui-client-input",
        ];

        GuiPhysicalEvent GUI_PHYSICAL_EVENT_POINTER_DOWN = 0 => "gui-physical-pointer-down" @109 [
            pointer: U64, point: Named => "gui-input-vector", button: Variant => "gui-physical-button",
        ];
        GuiPhysicalEvent GUI_PHYSICAL_EVENT_POINTER_MOVE = 1 => "gui-physical-pointer-move" @110 [
            pointer: U64, point: Named => "gui-input-vector",
        ];
        GuiPhysicalEvent GUI_PHYSICAL_EVENT_POINTER_UP = 2 => "gui-physical-pointer-up" @111 [
            pointer: U64, point: Named => "gui-input-vector", button: Variant => "gui-physical-button",
        ];
        GuiPhysicalEvent GUI_PHYSICAL_EVENT_POINTER_CANCEL = 3 => "gui-physical-pointer-cancel" @112 [
            pointer: U64,
        ];
        GuiPhysicalEvent GUI_PHYSICAL_EVENT_WHEEL = 4 => "gui-physical-wheel" @113 [
            point: Named => "gui-input-vector", delta: Named => "gui-input-vector", shift: Bool,
        ];
        GuiPhysicalEvent GUI_PHYSICAL_EVENT_KEY = 5 => "gui-physical-key" @114 [
            key: Union => "gui-physical-key", shift: Bool,
        ];
        GuiPhysicalEvent GUI_PHYSICAL_EVENT_BLUR = 6 => "gui-physical-blur" @115 [];

        GuiPhysicalResponse GUI_PHYSICAL_RESPONSE_OPENED = 0 => "gui-physical-opened" @116 [context: U64];
        GuiPhysicalResponse GUI_PHYSICAL_RESPONSE_CLOSED = 1 => "gui-physical-closed" @117 [];
        GuiPhysicalResponse GUI_PHYSICAL_RESPONSE_ROUTED = 2 => "gui-physical-routed" @119 [
            disposition: Variant => "gui-physical-disposition", applied: U32, rejected: U32,
            cancelled: U32, error: Option => "utf8-65536", remaining: Option => "gui-input-vector",
            native: Option => "gui-native-buffer", hit: Option => "gui-input-hit",
        ];
        GuiPhysicalResponse GUI_PHYSICAL_RESPONSE_REJECTED = 3 => "gui-physical-rejected" @120 [
            reason: Utf8(FIELD_BYTES),
        ];
        GuiPhysicalResponse GUI_PHYSICAL_RESPONSE_REVOKED = 4 => "gui-physical-revoked" @121 [context: U64];
        GuiPhysicalResponse GUI_PHYSICAL_RESPONSE_CANCELLED = 5 => "gui-physical-cancelled" @122 [
            context: U64,
            pointers: U8CountedList(ipp_core::services::gui_input::GUI_INPUT_MAX_POINTERS as u32) => "u64",
            focus: Bool,
        ];
        GuiPhysicalResponse GUI_PHYSICAL_RESPONSE_NATIVE = 6 => "gui-physical-native" @123 [
            context: U64, state: Option => "gui-native-buffer",
        ];

        GuiPhysicalButton GUI_PHYSICAL_BUTTON_PRIMARY = 0 => "gui-physical-button-primary" @124 [];
        GuiPhysicalButton GUI_PHYSICAL_BUTTON_SECONDARY = 1 => "gui-physical-button-secondary" @125 [];
        GuiPhysicalButton GUI_PHYSICAL_BUTTON_AUXILIARY = 2 => "gui-physical-button-auxiliary" @126 [];

        GuiPhysicalKey GUI_PHYSICAL_KEY_TAB = 0 => "gui-physical-key-tab" @127 [];
        GuiPhysicalKey GUI_PHYSICAL_KEY_BACK_TAB = 1 => "gui-physical-key-back-tab" @128 [];
        GuiPhysicalKey GUI_PHYSICAL_KEY_ENTER = 2 => "gui-physical-key-enter" @129 [];
        GuiPhysicalKey GUI_PHYSICAL_KEY_SPACE = 3 => "gui-physical-key-space" @130 [];
        GuiPhysicalKey GUI_PHYSICAL_KEY_ESCAPE = 4 => "gui-physical-key-escape" @131 [];
        GuiPhysicalKey GUI_PHYSICAL_KEY_LEFT = 5 => "gui-physical-key-left" @132 [];
        GuiPhysicalKey GUI_PHYSICAL_KEY_RIGHT = 6 => "gui-physical-key-right" @133 [];
        GuiPhysicalKey GUI_PHYSICAL_KEY_UP = 7 => "gui-physical-key-up" @134 [];
        GuiPhysicalKey GUI_PHYSICAL_KEY_DOWN = 8 => "gui-physical-key-down" @135 [];
        GuiPhysicalKey GUI_PHYSICAL_KEY_HOME = 9 => "gui-physical-key-home" @136 [];
        GuiPhysicalKey GUI_PHYSICAL_KEY_END = 10 => "gui-physical-key-end" @137 [];
        GuiPhysicalKey GUI_PHYSICAL_KEY_CONTEXT_MENU = 11 => "gui-physical-key-context-menu" @138 [];
        GuiPhysicalKey GUI_PHYSICAL_KEY_F10 = 12 => "gui-physical-key-f10" @139 [];
        GuiPhysicalKey GUI_PHYSICAL_KEY_CHARACTER = 13 => "gui-physical-key-character" @140 [character: U32];

        GuiNativeEdit GUI_NATIVE_EDIT_INSERT = 0 => "gui-native-insert" @141 [text: Utf8(FIELD_BYTES)];
        GuiNativeEdit GUI_NATIVE_EDIT_SELECTION = 1 => "gui-native-selection" @142 [start: U32, end: U32];
        GuiNativeEdit GUI_NATIVE_EDIT_COMPOSE = 2 => "gui-native-compose" @143 [
            composition: Named => "gui-native-composition",
        ];
        GuiNativeEdit GUI_NATIVE_EDIT_COMMIT_COMPOSITION = 3 => "gui-native-commit-composition" @144 [];
        GuiNativeEdit GUI_NATIVE_EDIT_CANCEL_COMPOSITION = 4 => "gui-native-cancel-composition" @145 [];
        GuiNativeEdit GUI_NATIVE_EDIT_BACKSPACE = 5 => "gui-native-backspace" @146 [];
        GuiNativeEdit GUI_NATIVE_EDIT_DELETE = 6 => "gui-native-delete" @147 [];
        GuiNativeEdit GUI_NATIVE_EDIT_LEFT = 7 => "gui-native-left" @148 [];
        GuiNativeEdit GUI_NATIVE_EDIT_RIGHT = 8 => "gui-native-right" @149 [];
        GuiNativeEdit GUI_NATIVE_EDIT_HOME = 9 => "gui-native-home" @150 [];
        GuiNativeEdit GUI_NATIVE_EDIT_END = 10 => "gui-native-end" @151 [];
        GuiNativeEdit GUI_NATIVE_EDIT_SELECT_ALL = 11 => "gui-native-select-all" @152 [];
        GuiNativeEdit GUI_NATIVE_EDIT_SUBMIT = 12 => "gui-native-submit" @156 [];
        GuiNativeEdit GUI_NATIVE_EDIT_NAVIGATE = 14 => "gui-native-visual-line-navigation" @154 [
            direction: U8, extend: Bool,
        ];
        GuiNativeEdit GUI_NATIVE_EDIT_REPLACE_RANGE = 13 => "gui-native-replace-range" @153 [
            start: U32, end: U32, text: Utf8(FIELD_BYTES),
        ];

        GuiPhysicalDisposition GUI_PHYSICAL_DISPOSITION_ROUTED = 0 => "gui-physical-disposition-routed" @157 [];
        GuiPhysicalDisposition GUI_PHYSICAL_DISPOSITION_MISS = 1 => "gui-physical-disposition-miss" @158 [];
        GuiPhysicalDisposition GUI_PHYSICAL_DISPOSITION_BLOCKED = 2 => "gui-physical-disposition-blocked" @159 [];
        GuiPhysicalDisposition GUI_PHYSICAL_DISPOSITION_UNHANDLED = 3 => "gui-physical-disposition-unhandled" @160 [];

        Request REQUEST_LIFECYCLE_WATCH = 35 => "request-lifecycle-watch" @267 [
            world: Named => "world-reference", change: Union => "lifecycle-watch-change",
        ];

        Response RESPONSE_LIFECYCLE_WATCH = 37 => "response-lifecycle-watch" @272 [
            world: Named => "world-reference", output: U64, record: Union => "lifecycle-watch-record",
        ];

        // Every build declares, decodes and answers the lifecycle statistics exchange.
        Request REQUEST_LIFECYCLE_DIAGNOSTICS = 36 => "request-lifecycle-diagnostics" @270 [
            world: Named => "world-reference", output: U64,
        ];

        Response RESPONSE_LIFECYCLE_DIAGNOSTICS = 38 => "response-lifecycle-diagnostics" @271 [
            world: Named => "world-reference", output: U64, lookups: U64, recipient_visits: U64,
            work_saturated: Bool, queued_events: U64, queued_bytes: U64, traffic_saturated: Bool,
        ];

        LifecycleWatchChange LIFECYCLE_WATCH_ADD = 0 => "lifecycle-watch-add" @268 [
            members: List(crate::world::lifecycle_watch::MAX_LIFECYCLE_MEMBERS as u32) => "lifecycle-watch-target",
        ];
        LifecycleWatchChange LIFECYCLE_WATCH_REMOVE = 1 => "lifecycle-watch-remove" @269 [
            output: U64,
            generations: List(crate::world::lifecycle_watch::MAX_LIFECYCLE_MEMBERS as u32) => "u64",
        ];


        LifecycleWatchRecord LIFECYCLE_WATCH_ACK = 0 => "lifecycle-watch-ack" @273 [
            action: Variant => "lifecycle-watch-change", cut: Option => "lifecycle-watch-cut",
            result: Union => "lifecycle-membership-result",
        ];
        LifecycleWatchRecord LIFECYCLE_WATCH_EVENT = 1 => "lifecycle-watch-event" @279 [
            generation: U64, sequence: U64, tick: U64, observation: Union => "lifecycle-observation",
        ];
        // Current values of a value member at the end of an evaluated frame; absent
        // while its entity or component is absent.
        LifecycleWatchRecord LIFECYCLE_WATCH_VALUE_RECORD = 3 => "lifecycle-watch-value-record" @280 [
            generation: U64, tick: U64, values: Option => "lifecycle-watch-values",
        ];

        LifecycleMembershipResult LIFECYCLE_MEMBERSHIP_APPLIED = 0 => "lifecycle-watch-applied" @275 [
            baselines: List(crate::world::lifecycle_watch::MAX_LIFECYCLE_MEMBERS as u32) => "lifecycle-watch-baseline",
        ];
        LifecycleMembershipResult LIFECYCLE_MEMBERSHIP_REJECTED = 1 => "lifecycle-watch-rejected" @276 [
            reason: Variant => "lifecycle-membership-rejection",
        ];
        LifecycleMembershipResult LIFECYCLE_MEMBERSHIP_CANCELLED = 2 => "lifecycle-watch-cancelled" @277 [];

        LifecycleTargetLifetime LIFECYCLE_LIFETIME_COMPONENT = 1 => "lifecycle-lifetime-component" @282 [
            entity_live: Bool, incarnation: U64,
        ];
        LifecycleTargetLifetime LIFECYCLE_LIFETIME_REMOVED = 2 => "lifecycle-lifetime-removed" @283 [];

        LifecycleMembershipRejection LIFECYCLE_MEMBERSHIP_STALE_WORLD = 0 => "empty";
        LifecycleMembershipRejection LIFECYCLE_MEMBERSHIP_STALE_SESSION = 1 => "empty";
        LifecycleMembershipRejection LIFECYCLE_MEMBERSHIP_STALE_MEMBER = 2 => "empty";
        LifecycleMembershipRejection LIFECYCLE_MEMBERSHIP_ALREADY_ACTIVE = 3 => "empty";
        LifecycleMembershipRejection LIFECYCLE_MEMBERSHIP_TRACKING_ENDED = 4 => "empty";
        LifecycleMembershipRejection LIFECYCLE_MEMBERSHIP_CAPACITY = 5 => "empty";

        // Request and response tag 26 carried Surface item edits; requests 31 and
        // 32 (GUI action, now a command) and responses 28 (GUI terminal) and 33 are
        // also retired. Retired tags are never reused.

        Request REQUEST_GUI_OBSERVATION = 34 => "request-gui-observation" @66 [control: Bytes(64)];

        Response RESPONSE_GUI_OBSERVATION = 36 => "response-gui-observation" @67 [record: Bytes(MESSAGE_BYTES)];

        HostRequest HOST_REQUEST_RESOLVE_WORLD = 14 => "host-request-resolve-world" @68 [
            world: Union => "world-selector",
        ];

        PresentationCapture PRESENTATION_CAPTURE_NONE = 0 => "presentation-capture-none" @400 [];
        PresentationCapture PRESENTATION_CAPTURE_DISPLAY = 1 => "presentation-capture-display" @401 [];
        PresentationCapture PRESENTATION_CAPTURE_PROTECTED = 2 => "presentation-capture-protected" @402 [];

        PresentationRequest PRESENTATION_REQUEST_SURFACE = 1 => "presentation-request-surface" @79 [];
        PresentationRequest PRESENTATION_REQUEST_SELECT = 2 => "presentation-request-select" @80 [
            surface: Named => "presentation-surface", binding: Named => "root-binding",
        ];
        PresentationRequest PRESENTATION_REQUEST_CLEAR = 3 => "presentation-request-clear" @82 [
            view: Named => "presentation-view",
        ];
        PresentationRequest PRESENTATION_REQUEST_FRAME = 4 => "presentation-request-frame" @83 [
            view: Named => "presentation-view", after_sequence: Option => "u64",
            publication: Option => "presentation-identity", capture: Union => "presentation-capture",
            after_outputs: List(crate::host::presentation::MAX_PRESENTATION_SOURCES as u32) => "output-reference",
        ];
        PresentationRequest PRESENTATION_REQUEST_CANCEL_FRAME = 7 => "presentation-request-cancel-frame" @84 [
            request: U64,
        ];
        PresentationRequest PRESENTATION_REQUEST_RESIZE = 8 => "presentation-request-resize" @81 [
            view: Named => "presentation-view", width: U32, height: U32,
            device_pixel_ratio: NonnegativeFiniteF64,
        ];

        PresentationResponse PRESENTATION_RESPONSE_SURFACE = 1 => "presentation-response-surface" @85 [
            surface: Named => "presentation-surface",
        ];
        PresentationResponse PRESENTATION_RESPONSE_VIEW = 2 => "presentation-response-view" @86 [
            view: Named => "presentation-view",
        ];
        PresentationResponse PRESENTATION_RESPONSE_FRAME = 3 => "presentation-response-frame" @87 [
            frame: Named => "presented-frame",
        ];
        PresentationResponse PRESENTATION_RESPONSE_CAPTURE = 4 => "presentation-response-capture" @88 [
            frame: Named => "presented-frame", read: Named => "bulk-read-reference", bytes: U64,
        ];
        PresentationResponse PRESENTATION_RESPONSE_COMPLETE = 6 => "presentation-response-complete" @89 [];
        PresentationResponse PRESENTATION_RESPONSE_ERROR = 7 => "presentation-response-error" @90 [
            error: Union => "presentation-error",
        ];

        PresentationError PRESENTATION_ERROR_UNSUPPORTED = 1 => "presentation-error-unsupported" @91 [];
        PresentationError PRESENTATION_ERROR_UNAVAILABLE = 2 => "presentation-error-unavailable" @92 [];
        PresentationError PRESENTATION_ERROR_STALE_VIEW = 3 => "presentation-error-stale-view" @93 [];
        PresentationError PRESENTATION_ERROR_INVALID_VIEWPORT = 4 => "presentation-error-invalid-viewport" @94 [];
        PresentationError PRESENTATION_ERROR_OBSOLETE_PUBLICATION = 5 => "presentation-error-obsolete-publication" @95 [];
        PresentationError PRESENTATION_ERROR_CAPACITY = 6 => "presentation-error-capacity" @96 [];
        PresentationError PRESENTATION_ERROR_TIMEOUT = 7 => "presentation-error-timeout" @97 [];
        PresentationError PRESENTATION_ERROR_DRAW_FAILED = 8 => "presentation-error-draw-failed" @98 [];

        HostRequest HOST_REQUEST_PRESENTATION = 23 => "host-request-presentation" @99 [
            body: Union => "presentation-request",
        ];
        HostRequest HOST_REQUEST_GET_ROOT_OUTPUT_BINDING = 24 => "host-request-get-root-output-binding" @169 [
            world: Named => "world-reference",
        ];

        ProfileGpuSampling PROFILE_GPU_OFF = 0 => "profile-gpu-off" @0 [];
        ProfileGpuSampling PROFILE_GPU_FRAME = 1 => "profile-gpu-frame" @1 [];
        ProfileGpuSampling PROFILE_GPU_PASSES = 2 => "profile-gpu-passes" @2 [];
        ProfileGpuSampling PROFILE_GPU_ALL = 3 => "profile-gpu-all" @3 [];

        ProfileRequest PROFILE_REQUEST_STATUS = 0 => "profile-request-status" @4 [];
        ProfileRequest PROFILE_REQUEST_START = 1 => "profile-request-start" @5 [
            counters: Bool, max_events: U64, max_artifact_bytes: U64, gl_calls: Bool,
            gpu: Variant => "profile-gpu-sampling",
        ];
        ProfileRequest PROFILE_REQUEST_STOP = 2 => "profile-request-stop" @6 [capture: U64];
        ProfileRequest PROFILE_REQUEST_READ = 3 => "profile-request-read" @7 [capture: U64, offset: U64];
        ProfileRequest PROFILE_REQUEST_RELEASE = 4 => "profile-request-release" @8 [capture: U64];

        ProfileStatus PROFILE_STATUS_AVAILABLE = 0 => "profile-status-available" @9 [];
        ProfileStatus PROFILE_STATUS_UNAVAILABLE = 1 => "profile-status-unavailable" @10 [];
        ProfileStatus PROFILE_STATUS_BUSY = 2 => "profile-status-busy" @11 [];
        ProfileStatus PROFILE_STATUS_INVALID_CAPTURE = 3 => "profile-status-invalid-capture" @12 [];
        ProfileStatus PROFILE_STATUS_INCOMPLETE = 4 => "profile-status-incomplete" @14 [];
        ProfileStatus PROFILE_STATUS_CAPACITY = 5 => "profile-status-capacity" @13 [];

        HostRequest HOST_REQUEST_ASSET_EXPORT = 27 => "host-request-asset-export" @24 [
            body: Union => "asset-export-request",
        ];

        HostResponse HOST_RESPONSE_ASSET_EXPORT = 21 => "host-response-asset-export" @25 [
            body: Union => "asset-export-response",
        ];

        AssetExportRequest ASSET_EXPORT_FIND = 1 => "asset-export-find" @18 [
            source: Named => "asset-export-source",
        ];
        AssetExportRequest ASSET_EXPORT_READ = 2 => "asset-export-read" @19 [
            capability: Named => "asset-read-capability",
            representation: Variant => "asset-representation",
            format: Option => "asset-export-format-value",
        ];
        AssetExportRequest ASSET_EXPORT_REVOKE = 3 => "asset-export-revoke" @20 [
            capability: Named => "asset-read-capability",
        ];

        AssetExportResponse ASSET_EXPORT_CAPABILITY = 1 => "asset-export-capability" @21 [
            capability: Named => "asset-read-capability", source: Named => "asset-export-source",
            original: Bool, cpu: List(10) => "asset-export-format",
            gpu: List(10) => "asset-export-format",
        ];
        AssetExportResponse ASSET_EXPORT_OPENED = 2 => "asset-export-opened" @22 [
            reference: Named => "bulk-read-reference", length: Option => "u64",
            representation: Variant => "asset-representation",
            format: Option => "asset-export-format-value",
        ];
        AssetExportResponse ASSET_EXPORT_REVOKED = 3 => "asset-export-revoked" @23 [];

        AssetRepresentation ASSET_REPRESENTATION_ORIGINAL = 0 => "empty";
        AssetRepresentation ASSET_REPRESENTATION_CPU = 1 => "empty";
        AssetRepresentation ASSET_REPRESENTATION_GPU = 2 => "empty";

        AssetExportFormat ASSET_FORMAT_MESH_V3 = 1 => "empty";
        AssetExportFormat ASSET_FORMAT_TEXTURE_V3 = 2 => "empty";
        AssetExportFormat ASSET_FORMAT_SKELETON_V1 = 3 => "empty";
        AssetExportFormat ASSET_FORMAT_POSE_V1 = 4 => "empty";
        AssetExportFormat ASSET_FORMAT_SKIN_V1 = 5 => "empty";
        AssetExportFormat ASSET_FORMAT_SHADER_V3 = 6 => "empty";
        AssetExportFormat ASSET_FORMAT_ANIMATION_V4 = 7 => "empty";
        AssetExportFormat ASSET_FORMAT_GEOMETRY_V1 = 8 => "empty";
        AssetExportFormat ASSET_FORMAT_PARTICLE_CACHE_V1 = 9 => "empty";
        AssetExportFormat ASSET_FORMAT_EXPRESSION_V1 = 10 => "empty";

        HostRequest HOST_REQUEST_PROFILE = 26 => "host-request-profile" @26 [body: Union => "profile-request"];

        HostResponse HOST_RESPONSE_PROFILE = 20 => "host-response-profile" @27 [
            status: Variant => "profile-status", capture: U64, total_bytes: U64, offset: U64,
            bytes: Bytes(FIELD_BYTES),
        ];

        HostRequest HOST_REQUEST_GUI_INPUT = 25 => "host-request-gui-input" @167 [
            body_bytes: U32, body: Union => "gui-physical-request",
        ];

        HostResponse HOST_RESPONSE_GUI_INPUT = 19 => "host-response-gui-input" @168 [
            body_bytes: U32, body: Union => "gui-physical-response",
        ];
        HostResponse HOST_RESPONSE_PRESENTATION = 17 => "host-response-presentation" @170 [
            body: Union => "presentation-response",
        ];
        HostResponse HOST_RESPONSE_ROOT_BINDING = 18 => "host-response-root-binding" @171 [
            binding: Option => "root-binding",
        ];

        HostRequest HOST_REQUEST_BIND_OUTPUT = 15 => "host-request-bind-output" @69 [
            world: Named => "world-reference", entity: U64, kind: Union => "output-kind",
        ];
        HostRequest HOST_REQUEST_RESOLVE_OUTPUT = 16 => "host-request-resolve-output" @70 [
            output: Named => "output-reference",
        ];
        HostRequest HOST_REQUEST_SET_ROOT_OUTPUT = 17 => "host-request-set-root-output" @71 [
            output: Named => "output-reference", width: U32, height: U32,
            device_pixel_ratio: NonnegativeFiniteF64,
        ];
        HostRequest HOST_REQUEST_CLEAR_ROOT_OUTPUT = 18 => "host-request-clear-root-output" @72 [
            binding: Named => "root-binding",
        ];

        HostResponse HOST_RESPONSE_CREATED = 12 => "host-response-created" @196 [
            world: Named => "host-world", reference: Named => "world-reference",
        ];
        HostResponse HOST_RESPONSE_WORLD_REFERENCE = 10 => "host-response-world-reference" @172 [
            reference: Named => "world-reference",
        ];
        HostResponse HOST_RESPONSE_OUTPUT_REFERENCE = 11 => "host-response-output-reference" @173 [
            reference: Named => "output-reference",
        ];

        HostRequest HOST_REQUEST_LIST_WORLDS = 1 => "host-request-list-worlds" @174 [after: U64];
        HostRequest HOST_REQUEST_CREATE_WORLD = 2 => "host-request-create-world" @175 [
            symbolic_id: Utf8(FIELD_BYTES),
            selected_systems: Option => "host-system-selection", canvas: Option => "canvas-state",
            temporary: Bool,
        ];
        HostRequest HOST_REQUEST_OPEN_WORLD = 3 => "host-request-open-world" @176 [
            world: Named => "world-reference",
        ];
        HostRequest HOST_REQUEST_RENAME_WORLD = 4 => "host-request-rename-world" @177 [
            world: Union => "world-selector", symbolic_id: Utf8(FIELD_BYTES),
        ];
        HostRequest HOST_REQUEST_DESTROY_WORLD = 5 => "host-request-destroy-world" @178 [
            world: Named => "world-reference",
        ];
        HostRequest HOST_REQUEST_DETACH_WORLD = 6 => "host-request-detach-world" @179 [session: U64];
        HostRequest HOST_REQUEST_SAVE_WORLD = 8 => "host-request-save-world" @180 [session: U64];
        HostRequest HOST_REQUEST_BEGIN_WORLD_LOAD = 10 => "host-request-begin-world-load" @181 [bytes: U64];
        HostRequest HOST_REQUEST_WRITE_WORLD_LOAD = 11 => "host-request-write-world-load" @182 [
            job: U64, offset: U64, bytes: Bytes(FIELD_BYTES),
        ];
        HostRequest HOST_REQUEST_FINISH_WORLD_LOAD = 12 => "host-request-finish-world-load" @183 [
            job: U64, symbolic_id: Option => "utf8-65536",
        ];
        HostRequest HOST_REQUEST_CANCEL_WORLD_TRANSFER = 13 => "host-request-cancel-world-transfer" @194 [
            job: U64,
        ];
        HostRequest HOST_REQUEST_INSPECT_WORLD_LOAD = 19 => "host-request-inspect-world-load" @184 [
            job: U64, offset: U32,
        ];
        HostRequest HOST_REQUEST_SET_WORLD_LOAD_NAMES = 20 => "host-request-set-world-load-names" @185 [
            job: U64, names: List(crate::host::MAX_GRAPH_METADATA_PAGE as u32) => "graph-node-name",
        ];
        HostRequest HOST_REQUEST_READ_WORLD_LOAD_BINDINGS = 21 => "host-request-read-world-load-bindings" @186 [
            job: U64, offset: U32,
        ];
        HostRequest HOST_REQUEST_ACKNOWLEDGE_WORLD_LOAD = 22 => "host-request-acknowledge-world-load" @187 [
            job: U64,
        ];

        HostResponse HOST_RESPONSE_WORLD_GRAPH_PAGE = 14 => "host-response-world-graph-page" @188 [
            job: U64, root: U32, total: U32, offset: U32,
            nodes: List(crate::host::MAX_GRAPH_METADATA_PAGE as u32) => "graph-node-metadata",
        ];
        HostResponse HOST_RESPONSE_WORLD_GRAPH_LOADED = 15 => "host-response-world-graph-loaded" @189 [
            job: U64, root: Named => "world-reference", total: U32,
        ];
        HostResponse HOST_RESPONSE_WORLD_GRAPH_BINDINGS = 16 => "host-response-world-graph-bindings" @190 [
            job: U64, offset: U32,
            bindings: List(crate::host::MAX_GRAPH_BINDING_PAGE as u32) => "graph-node-binding",
        ];
        HostResponse HOST_RESPONSE_WORLDS = 1 => "host-response-worlds" @195 [
            worlds: List(32) => "host-world", next: U64,
        ];
        HostResponse HOST_RESPONSE_ATTACHED = 2 => "host-response-attached" @197 [
            world: Named => "host-world", session: U64, manifest: Named => "world-manifest",
            reference: Named => "world-reference",
        ];
        HostResponse HOST_RESPONSE_WORLD = 3 => "host-response-world" @198 [world: Named => "host-world"];
        HostResponse HOST_RESPONSE_COMPLETE = 4 => "host-response-complete" @199 [];
        HostResponse HOST_RESPONSE_ERROR = 5 => "host-response-error" @200 [message: Utf8(FIELD_BYTES)];
        HostResponse HOST_RESPONSE_DETACHED = 6 => "host-response-detached" @201 [
            session: U64, reason: Utf8(FIELD_BYTES),
        ];
        HostResponse HOST_RESPONSE_TRANSFER = 7 => "host-response-transfer" @202 [job: U64];
        HostResponse HOST_RESPONSE_READ = 9 => "host-response-read" @204 [
            reference: Named => "bulk-read-reference", length: Option => "u64",
        ];

        WorldSelector WORLD_SELECTOR_ID = 0 => "world-selector-id" @208 [value: U64];
        WorldSelector WORLD_SELECTOR_SYMBOL = 1 => "world-selector-symbol" @209 [value: Utf8(FIELD_BYTES)];

        AnimationTarget ANIMATION_TARGET_PROPERTY = 0 => "animation-target-property";
        AnimationTarget ANIMATION_TARGET_JOINTS = 1 => "animation-target-joints";
        AnimationTarget ANIMATION_TARGET_DYNAMIC = 2 => "animation-target-dynamic";
        AnimationTarget ANIMATION_TARGET_ENTITY_LINK = 3 => "animation-target-entity-link";

        PlaybackControl PLAYBACK_CONTROL_PLAY = 0 => "empty";
        PlaybackControl PLAYBACK_CONTROL_PAUSE = 1 => "empty";
        PlaybackControl PLAYBACK_CONTROL_STOP = 2 => "empty";
        PlaybackControl PLAYBACK_CONTROL_SEEK = 3 => "empty";
        PlaybackControl PLAYBACK_CONTROL_RESTART = 4 => "empty";

        PlaybackState PLAYBACK_STATE_STOPPED = ipp_core::systems::animation::AnimationPlaybackStatus::Stopped as u8 => "empty";
        PlaybackState PLAYBACK_STATE_PLAYING = ipp_core::systems::animation::AnimationPlaybackStatus::Playing as u8 => "empty";
        PlaybackState PLAYBACK_STATE_PAUSED = ipp_core::systems::animation::AnimationPlaybackStatus::Paused as u8 => "empty";
        PlaybackState PLAYBACK_STATE_COMPLETED = ipp_core::systems::animation::AnimationPlaybackStatus::Completed as u8 => "empty";

        PlaybackEvent PLAYBACK_EVENT_STARTED = ipp_core::systems::animation::AnimationPlaybackEventKind::Started as u8 => "empty";
        PlaybackEvent PLAYBACK_EVENT_PAUSED = ipp_core::systems::animation::AnimationPlaybackEventKind::Paused as u8 => "empty";
        PlaybackEvent PLAYBACK_EVENT_STOPPED = ipp_core::systems::animation::AnimationPlaybackEventKind::Stopped as u8 => "empty";
        PlaybackEvent PLAYBACK_EVENT_COMPLETED = ipp_core::systems::animation::AnimationPlaybackEventKind::Completed as u8 => "empty";
        PlaybackEvent PLAYBACK_EVENT_INVALIDATED = ipp_core::systems::animation::AnimationPlaybackEventKind::Invalidated as u8 => "empty";
        PlaybackEvent PLAYBACK_EVENT_FAILED = ipp_core::systems::animation::AnimationPlaybackEventKind::Failed as u8 => "empty";

        InspectionCollection INSPECT_SUMMARY = 0 => "empty";
        InspectionCollection INSPECT_ENTITIES = 1 => "empty";
        InspectionCollection INSPECT_RESOURCES = 2 => "empty";
        InspectionCollection INSPECT_CONTROLLERS = 3 => "empty";
        InspectionCollection INSPECT_RENDER_DIAGNOSTICS = 4 => "empty";
        InspectionCollection INSPECT_ENTITY_TREE = 5 => "empty";
        InspectionCollection INSPECT_GUI_FOCUS = 6 => "empty";
        InspectionCollection INSPECT_GUI_POINTERS = 7 => "empty";
        InspectionCollection INSPECT_CANVAS = 8 => "empty";
        InspectionCollection INSPECT_GUI_ACTIVE_ITEMS = 9 => "empty";
        InspectionCollection INSPECT_GUI_PREFERENCES = 10 => "empty";

        LifecycleObservation LIFECYCLE_ENTITY_DELETED = 3 => "lifecycle-entity";
        LifecycleObservation LIFECYCLE_COMPONENT_INSERTED = 4 => "lifecycle-component";
        LifecycleObservation LIFECYCLE_COMPONENT_REPLACED = 6 => "lifecycle-component";
        LifecycleObservation LIFECYCLE_COMPONENT_REMOVED = 7 => "lifecycle-component";

        Value VALUE_BOOL = ipp_core::components::schema::FieldKind::Bool as u8 => "value-bool" @216 [value: Bool];

        SnapshotValue SNAPSHOT_VALUE_BOOL = ipp_core::components::schema::FieldKind::Bool as u8 => "snapshot-value-bool" @217 [
            value: Bool,
        ];

        Request REQUEST_RENDER_STATE_UPDATE = 10 => "request-render-state-update" @220 [
            changes: Named => "render-state-patch",
        ];
        Request REQUEST_CANVAS_STATE_UPDATE = 41 => "request-canvas-state-update" @309 [
            update: Named => "canvas-state-update",
        ];
        Request REQUEST_GUI_PREFERENCES_UPDATE = 42 => "request-gui-preferences-update" @311 [
            update: Named => "gui-preferences-update",
        ];

        Response RESPONSE_RENDER_STATE_UPDATED = 12 => "response-render-state-updated" @221 [
            changes: Named => "render-state-patch",
        ];

        Value VALUE_F32 = ipp_core::components::schema::FieldKind::F32 as u8 => "value-f32" @287 [
            value: FiniteF32,
        ];
        Value VALUE_ENTITY = ipp_core::components::schema::FieldKind::Entity as u8 => "value-entity" @288 [
            value: Union => "reference",
        ];
        Value VALUE_U32 = ipp_core::components::schema::FieldKind::U32 as u8 => "value-u32" @289 [value: U32];
        Value VALUE_U64 = ipp_core::components::schema::FieldKind::U64 as u8 => "value-u64" @290 [value: U64];
        Value VALUE_STRING = ipp_core::components::schema::FieldKind::String as u8 => "value-string" @291 [
            value: Utf8(FIELD_BYTES),
        ];
        Value VALUE_DYNAMIC = ipp_core::components::schema::FieldKind::Dynamic as u8 => "value-dynamic" @210 [
            value: Bytes(FIELD_BYTES),
        ];

        SnapshotValue SNAPSHOT_VALUE_DYNAMIC = ipp_core::components::schema::FieldKind::Dynamic as u8 => "snapshot-value-dynamic" @211 [
            value: Bytes(FIELD_BYTES),
        ];

        Value VALUE_BYTES = ipp_core::components::schema::FieldKind::Bytes as u8 => "value-bytes" @292 [
            value: Bytes(FIELD_BYTES),
        ];

        SnapshotValue SNAPSHOT_VALUE_F32 = ipp_core::components::schema::FieldKind::F32 as u8 => "snapshot-value-f32" @293 [
            value: FiniteF32,
        ];
        SnapshotValue SNAPSHOT_VALUE_ENTITY = ipp_core::components::schema::FieldKind::Entity as u8 => "snapshot-value-entity" @294 [
            reference_tag: Variant => "snapshot-reference", value: U64,
        ];
        SnapshotValue SNAPSHOT_VALUE_U32 = ipp_core::components::schema::FieldKind::U32 as u8 => "snapshot-value-u32" @295 [
            value: U32,
        ];
        SnapshotValue SNAPSHOT_VALUE_U64 = ipp_core::components::schema::FieldKind::U64 as u8 => "snapshot-value-u64" @296 [
            value: U64,
        ];
        SnapshotValue SNAPSHOT_VALUE_STRING = ipp_core::components::schema::FieldKind::String as u8 => "snapshot-value-string" @297 [
            value: Utf8(FIELD_BYTES),
        ];
        SnapshotValue SNAPSHOT_VALUE_BYTES = ipp_core::components::schema::FieldKind::Bytes as u8 => "snapshot-value-bytes" @298 [
            value: Bytes(MESSAGE_BYTES),
        ];
        // Snapshot value tag 14 referred to a base descriptor table; retired tags are never reused.

        Value VALUE_ROWS = ipp_core::components::schema::FieldKind::Rows as u8 => "value-rows" @318 [
            value: Bytes(MESSAGE_BYTES),
        ];
        Value VALUE_WORLD = ipp_core::components::schema::FieldKind::World as u8 => "value-world" @314 [
            value: Option => "world-reference",
        ];

        OutputKind OUTPUT_CANVAS = 0 => "output-canvas" @301 [];
        OutputKind OUTPUT_CAMERA = 1 => "output-camera" @302 [];

        // The World-level canvas; its lifetime is the World's.
        OutputTarget OUTPUT_TARGET_CANVAS = 0 => "output-target-canvas" @303 [];
        OutputTarget OUTPUT_TARGET_CAMERA = 1 => "output-target-camera" @304 [entity: U64, incarnation: U64];

        Value VALUE_OUTPUT = ipp_core::components::schema::FieldKind::Output as u8 => "value-output" @315 [
            value: Option => "output-reference",
        ];

        SnapshotValue SNAPSHOT_VALUE_WORLD = ipp_core::components::schema::FieldKind::World as u8 => "snapshot-value-world" @316 [
            value: Option => "world-reference",
        ];
        SnapshotValue SNAPSHOT_VALUE_OUTPUT = ipp_core::components::schema::FieldKind::Output as u8 => "snapshot-value-output" @317 [
            value: Option => "output-reference",
        ];
        SnapshotValue SNAPSHOT_VALUE_ROWS = ipp_core::components::schema::FieldKind::Rows as u8 => "snapshot-value-rows" @319 [
            value: Bytes(MESSAGE_BYTES),
        ];

        // Absence of an optional schema row property.
        Value VALUE_UNSET = ipp_core::components::schema::FieldKind::Unset as u8 => "value-unset" @320 [];

        SnapshotValue SNAPSHOT_VALUE_UNSET = ipp_core::components::schema::FieldKind::Unset as u8 => "snapshot-value-unset" @321 [];

        SnapshotReference SNAPSHOT_REF_HANDLE = REF_HANDLE => "empty";

        Request REQUEST_CONTROLLER_CREATE = 15 => "request-controller-create" @380 [
            description: Named => "controller-description",
        ];
        Request REQUEST_CONTROLLER_UPDATE = 16 => "request-controller-update" @381 [
            id: U64, description: Named => "controller-description",
        ];
        Request REQUEST_CONTROLLER_DELETE = 17 => "request-controller-delete" @382 [id: U64];
        Request REQUEST_CONTROLLER_CONTROL = 18 => "request-controller-control" @383 [
            id: U64, control: U32, time: NonnegativeFiniteF64, speed: FiniteF32,
            motion: Option => "animation-motion-control",
        ];
        Request REQUEST_CONTROLLER_TRANSITION = 27 => "request-controller-transition" @384 [
            id: U64, description: Named => "controller-description", duration: NonnegativeFiniteF64,
            easing: U32, start_time: U32, seek_time: NonnegativeFiniteF64,
        ];

        Response RESPONSE_CONTROLLER = 15 => "response-controller" @385 [id: U64];

        Request REQUEST_PLAYBACK = 13 => "request-playback" @388 [
            controller: U64, control: U32, time: NonnegativeFiniteF64, speed: FiniteF32,
            motion: Option => "animation-motion-control",
        ];

        Response RESPONSE_PLAYBACK = 14 => "response-playback" @389 [
            events: List(crate::MAX_PLAYBACK_EVENTS as u32) => "playback-event",
        ];

        AnimationTransitionEasing ANIMATION_TRANSITION_LINEAR = 0 => "empty";
        AnimationTransitionEasing ANIMATION_TRANSITION_SMOOTHSTEP = 1 => "empty";

        AnimationTransitionStartTime ANIMATION_TRANSITION_RESTART = 0 => "empty";
        AnimationTransitionStartTime ANIMATION_TRANSITION_PRESERVE = 1 => "empty";
        AnimationTransitionStartTime ANIMATION_TRANSITION_MATCH_PHASE = 2 => "empty";
        AnimationTransitionStartTime ANIMATION_TRANSITION_SEEK = 3 => "empty";

        PlaybackControl PLAYBACK_CONTROL_PLAY_AT_SPEED = 5 => "empty";
        PlaybackControl PLAYBACK_CONTROL_MOTION = 6 => "empty";

        AnimationMotionMode ANIMATION_MOTION_HOLD = 0 => "animation-motion-hold" @366 [];
        AnimationMotionMode ANIMATION_MOTION_SPRING = 1 => "animation-motion-spring" @367 [
            target: NonnegativeFiniteF64, frequency: NonnegativeFiniteF64, damping: NonnegativeFiniteF64,
        ];
        AnimationMotionMode ANIMATION_MOTION_DECAY = 2 => "animation-motion-decay" @368 [
            friction: NonnegativeFiniteF64,
        ];

        Response RESPONSE_BATCH_ABORTED = 24 => "response-batch-aborted" @350 [
            batch_id: U64, message: Utf8(crate::MAX_FAILURE_MESSAGE_BYTES as u32),
        ];

        Request REQUEST_SUBMIT_BATCH = 1 => "request-submit-batch" @322 [
            batch_id: U32, last: Bool, operations: List(crate::COMMAND_PAGE_COMMANDS as u32) => "command",
        ];
        Request REQUEST_INSPECT = 3 => "request-inspect" @323 [
            collection: Variant => "inspection-collection", after: U64, target: U64, limit: U16,
            max_depth: U16,
        ];
        Request REQUEST_ATTACHMENT_RECEIPT = 33 => "request-attachment-receipt" @356 [receipt: U64, release: Bool];

        Response RESPONSE_ATTACHMENT_RECEIPT = 35 => "response-attachment-receipt" @357 [
            receipt: U64, state: Variant => "attachment-receipt-state",
        ];

        OperationEffect ATTACHMENT_WRITTEN = 0 => "attachment-effect";
        OperationEffect ATTACHMENT_DETACHED = 1 => "attachment-effect";
        OperationEffect ATTACHMENT_SUPERSEDED = 2 => "attachment-effect";
        // An adopting create or insert found its entity or component already present.
        OperationEffect OPERATION_ADOPTED = 3 => "operation-effect-adopted" @354 [];

        AttachmentReceiptState RECEIPT_PENDING = 0 => "empty";
        AttachmentReceiptState RECEIPT_RETIRED = 1 => "empty";
        AttachmentReceiptState RECEIPT_RELEASED = 2 => "empty";

        Request REQUEST_PHYSICS_READ = 45 => "request-physics-read" @223 [description: Utf8(FIELD_BYTES)];

        Response RESPONSE_PHYSICS_READ = 49 => "response-physics-read" @224 [result: Utf8(FIELD_BYTES)];

        Request REQUEST_PHYSICS_ACTION = 44 => "request-physics-action" @225 [
            body: U64, description: Utf8(FIELD_BYTES),
        ];

        Response RESPONSE_PHYSICS_ACTION = 45 => "response-physics-action" @226 [revision: U32, pieces: U32];
        Response RESPONSE_PHYSICS_CALLBACKS = 48 => "response-physics-callbacks" @228 [
            events: List(crate::MAX_PHYSICS_COLLISIONS as u32) => "physics-callback",
        ];

        PhysicsCallbackPhase PHYSICS_CALLBACK_BEFORE_STEP = 0 => "empty";
        PhysicsCallbackPhase PHYSICS_CALLBACK_CONTACT = 1 => "empty";
        PhysicsCallbackPhase PHYSICS_CALLBACK_INTERSECTION = 2 => "empty";
        PhysicsCallbackPhase PHYSICS_CALLBACK_MODIFY = 3 => "empty";
        PhysicsCallbackPhase PHYSICS_CALLBACK_AFTER_STEP = 4 => "empty";

        Response RESPONSE_PHYSICS_CONTACT_FORCES = 46 => "response-physics-contact-forces" @227 [
            events: List(crate::MAX_PHYSICS_COLLISIONS as u32) => "physics-contact-force",
        ];
        Response RESPONSE_PHYSICS_TOPOLOGY = 47 => "response-physics-topology" @229 [
            events: List(crate::MAX_PHYSICS_COLLISIONS as u32) => "physics-topology-event",
        ];

        Request REQUEST_PHYSICS_QUERY = 43 => "request-physics-query" @233 [description: Utf8(FIELD_BYTES)];

        Response RESPONSE_PHYSICS_QUERY = 43 => "response-physics-query" @234 [
            results: List(crate::MAX_PHYSICS_QUERIES as u32) => "physics-query-result",
        ];
        Response RESPONSE_PHYSICS_COLLISIONS = 44 => "response-physics-collisions" @237 [
            events: List(crate::MAX_PHYSICS_COLLISIONS as u32) => "physics-collision",
        ];

        Request REQUEST_GEOMETRY_PICK = 9 => "request-geometry-pick" @239 [
            view: Union => "view-target", x: FiniteF32, y: FiniteF32, include_view_plane: Bool,
        ];
        Request REQUEST_CAMERA_PROJECT = 12 => "request-camera-project" @240 [
            view: Union => "view-target", x: FiniteF32, y: FiniteF32, plane: Named => "pick-view-plane",
        ];
        Request REQUEST_CAMERA_NAVIGATE = 40 => "request-camera-navigate" @249 [
            binding: Named => "root-binding", publication: Option => "publication-reference",
            path: List(crate::world::view_queries::MAX_CAMERA_PATH_DEPTH as u32) => "camera-attachment-reference",
            kind: U32, first: FiniteF32, second: FiniteF32,
        ];

        Response RESPONSE_CAMERA_NAVIGATED = 40 => "response-camera-navigated" @250 [];

        Command COMMAND_CREATE = 1 => "command-create" @324 [
            alias: U32, metadata: Named => "metadata", adopt: Bool,
        ];
        Command COMMAND_DELETE = 2 => "command-delete" @325 [entity: Union => "reference"];
        Command COMMAND_PLACE_ENTITY = 17 => "command-place-entity" @328 [
            entity: Union => "reference", placement: Named => "entity-placement",
        ];
        Command COMMAND_DELETE_SUBTREE = 18 => "command-delete-subtree" @329 [root: Union => "reference"];
        Command COMMAND_DETACH_ATTACHMENT_RECEIPT = 22 => "command-detach-attachment-receipt" @355 [receipt: U64];
        Command COMMAND_METADATA = 3 => "command-metadata" @330 [
            entity: Union => "reference", metadata: Named => "metadata",
        ];
        Command COMMAND_INSERT = 4 => "command-insert" @331 [
            entity: Union => "reference", component: U16,
            fields: List(crate::MAX_INSERT_FIELDS as u32) => "field", adopt: Bool,
        ];
        Command COMMAND_SET = 5 => "command-set" @332 [
            entity: Union => "reference", component: U16, field: Named => "field",
        ];
        // Compare-and-set: `expected` has the field's own type at the field's offset.
        Command COMMAND_SET_FIELD_IF = 23 => "command-set-field-if" @333 [
            entity: Union => "reference", component: U16, field: Named => "field",
            expected: Union => "value",
        ];
        Command COMMAND_SET_DYNAMIC_PROPERTY = 14 => "command-set-dynamic-property" @212 [
            entity: Union => "reference", component: U16, name: Utf8(FIELD_BYTES),
            value: Bytes(FIELD_BYTES),
        ];
        Command COMMAND_REMOVE_DYNAMIC_PROPERTY = 15 => "command-remove-dynamic-property" @213 [
            entity: Union => "reference", component: U16, name: Utf8(FIELD_BYTES),
        ];
        Command COMMAND_REMOVE = 6 => "command-remove" @346 [entity: Union => "reference", component: U16];
        // One semantic action on the control component at its exact incarnation.
        Command COMMAND_GUI_ACTION = 24 => "command-gui-action" @334 [
            entity: Union => "reference", component: U16, incarnation: U64, action: Union => "gui-action",
        ];
        Command COMMAND_UPDATE_ANIMATION_CONTROLLER = 25 => "command-update-animation-controller" @404 [
            id: U64, speed: FiniteF32, looping: Bool, drivers: List(u32::MAX) => "batch-animation-driver",
        ];
        Command COMMAND_DELETE_ANIMATION_CONTROLLER = 26 => "command-delete-animation-controller" @405 [id: U64];
        // Command tags 7-13, 16 and 19-21 are retired; retired tags are never reused.
        // GUI action 5 (explicit value replacement) is retired and never reused.

        GuiAction GUI_ACTION_PRESS = 0 => "gui-action-press" @335 [];
        GuiAction GUI_ACTION_TOGGLE = 1 => "gui-action-toggle" @336 [];
        GuiAction GUI_ACTION_SET_SCALAR = 2 => "gui-action-set-scalar" @337 [value: FiniteF32];
        GuiAction GUI_ACTION_SET_TEXT = 3 => "gui-action-set-text" @338 [text: Utf8(FIELD_BYTES)];
        GuiAction GUI_ACTION_FOCUS = 4 => "gui-action-focus" @339 [part: U32];
        GuiAction GUI_ACTION_BLUR = 6 => "gui-action-blur" @340 [];
        GuiAction GUI_ACTION_SUBMIT = 7 => "gui-action-submit" @341 [];
        GuiAction GUI_ACTION_SCROLL_TO = 8 => "gui-action-scroll-to" @342 [offset: Named => "gui-input-vector"];
        GuiAction GUI_ACTION_SCROLL_BY = 9 => "gui-action-scroll-by" @343 [delta: Named => "gui-input-vector"];
        GuiAction GUI_ACTION_SCROLL_TO_INDEX = 10 => "gui-action-scroll-to-index" @344 [
            index: U32, offset: FiniteF32,
        ];
        GuiAction GUI_ACTION_SET_COLOR = 11 => "gui-action-set-color" @345 [
            hue: FiniteF32, saturation: FiniteF32, value: FiniteF32, alpha: FiniteF32,
        ];

        Reference REF_HANDLE = 0 => "reference-handle" @347 [handle: U64];
        Reference REF_ALIAS = 1 => "reference-alias" @348 [alias: U32];
        // Reference tag 2 is retired; retired tags are never reused.
        // A live entity named by its symbolic identifier, resolved at the command's boundary.
        Reference REF_SYMBOL = 3 => "reference-symbol" @349 [symbol: Utf8(FIELD_BYTES)];

        Response RESPONSE_BATCH = 1 => "response-batch" @351 [
            outcome: Union => "outcome",
            effects: List(crate::BATCH_OUTCOME_EFFECTS as u32) => "applied-operation-effect",
        ];
        Response RESPONSE_INSPECT = 3 => "response-inspect" @360 [
            time: NonnegativeFiniteF64, next: U64, entities: List(PAGE_RECORDS) => "entity",
            resources: List(PAGE_RECORDS) => "resource",
            render_diagnostics: List(PAGE_RECORDS) => "render-diagnostic",
            controllers: List(PAGE_RECORDS) => "animation-controller",
            gui_focus: List(PAGE_RECORDS) => "gui-focus",
            gui_pointers: List(PAGE_RECORDS) => "gui-pointer",
            gui_active_items: List(PAGE_RECORDS) => "gui-active-item",
            canvas: Option => "canvas-state-record", gui_preferences: Option => "gui-preferences",
        ];
        Response RESPONSE_ENTITY_TREE = 34 => "response-entity-tree" @362 [
            time: NonnegativeFiniteF64, next: U64, nodes: List(PAGE_RECORDS) => "entity-tree-node",
        ];
        Response RESPONSE_FRAME = 4 => "response-frame" @359 [time: NonnegativeFiniteF64];
        // Response tag 5 is retired; retired tags are never reused.
        Response RESPONSE_RESOURCES = 9 => "response-resources" @390 [
            resources: List(crate::MAX_RESOURCE_EVENT_RECORDS as u32) => "resource",
        ];
        Response RESPONSE_GEOMETRY_PICK = 11 => "response-geometry-pick" @243 [
            result: Union => "geometry-pick-outcome",
        ];
        Response RESPONSE_CAMERA_PROJECT = 13 => "response-camera-project" @241 [
            view: Option => "view-descriptor", ok: Bool, position: Option => "world-point",
            error: Option => "utf8-65536",
        ];
        Response RESPONSE_RUNTIME_FAILURE = 22 => "response-runtime-failure" @358 [
            scope: Variant => "runtime-failure-scope", faulted: Bool,
            message: Utf8(crate::MAX_FAILURE_MESSAGE_BYTES as u32),
        ];

        RuntimeFailureScope FAILURE_DRAW = crate::world::RuntimeFailureScope::Draw as u8 => "empty";
        RuntimeFailureScope FAILURE_RESOURCE = crate::world::RuntimeFailureScope::Resource as u8 => "empty";
        RuntimeFailureScope FAILURE_CONTEXT = crate::world::RuntimeFailureScope::Context as u8 => "empty";
        RuntimeFailureScope FAILURE_WORLD = crate::world::RuntimeFailureScope::World as u8 => "empty";

        Response RESPONSE_ERROR = 255 => "response-error" @391 [code: U16, message: Utf8(FIELD_BYTES)];

        GeometryPickOutcome PICK_OUTCOME_MISS = 0 => "pick-result-miss" @255 [view: Named => "view-descriptor"];
        GeometryPickOutcome PICK_OUTCOME_HIT = 1 => "pick-result-hit" @256 [
            view: Named => "view-descriptor", world: Named => "world-reference",
            publication: Named => "publication-reference", entity: U64, incarnation: U64, component: U16,
            plot_row: Option => "plot-row-hit", position_x: FiniteF32, position_y: FiniteF32,
            position_z: FiniteF32, distance: NonnegativeFiniteF64, part: U32,
            path: List((crate::MAX_MESSAGE_BYTES / 24) as u32) => "view-path-entry",
            view_plane: Option => "pick-view-plane",
        ];
        GeometryPickOutcome PICK_OUTCOME_FAILURE = 3 => "pick-result-failure" @259 [reason: Utf8(FIELD_BYTES)];

        ViewTarget VIEW_ROOT = 0 => "view-root" @244 [
            output: Named => "output-reference", expected_viewport: Named => "view-viewport",
        ];
        ViewTarget VIEW_PUBLICATION = 1 => "view-publication" @245 [
            output: Named => "output-reference", publication: Named => "publication-reference",
            viewport: Named => "view-viewport",
        ];
        ViewTarget VIEW_BOUND = 2 => "view-bound" @246 [
            binding: Named => "root-binding", publication: Option => "publication-reference",
        ];
        ViewTarget VIEW_CAMERA = 3 => "view-camera" @248 [
            root: Union => "view-target",
            path: List(crate::world::view_queries::MAX_CAMERA_PATH_DEPTH as u32) => "camera-attachment-reference",
        ];

        Outcome OUTCOME_SUCCESS = 0 => "outcome-success" @392 [
            aliases: List(crate::BATCH_OUTCOME_ALIASES as u32) => "alias-handle",
            symbols: List(crate::BATCH_OUTCOME_ALIASES as u32) => "symbol-handle",
        ];
        Outcome OUTCOME_FAILURE = 1 => "outcome-failure" @393 [
            scope: Variant => "batch-error-scope", operation: Option => "u32", reason: Utf8(FIELD_BYTES),
            aliases: List(crate::BATCH_OUTCOME_ALIASES as u32) => "alias-handle",
            symbols: List(crate::BATCH_OUTCOME_ALIASES as u32) => "symbol-handle",
        ];

        BatchErrorScope BATCH_ERROR_OPERATION = 0 => "empty";
        BatchErrorScope BATCH_ERROR_COMMIT = 1 => "empty";

        Option OPTION_NONE = 0 => "empty";
        Option OPTION_SOME = 1 => "present";

        AssetResourceStatus RESOURCE_UNLOADED = 0 => "resource-status-unloaded" @394 [];
        AssetResourceStatus RESOURCE_START = 1 => "resource-status-start" @395 [];
        AssetResourceStatus RESOURCE_PROGRESS = 2 => "resource-status-progress" @396 [
            completed: U64, total: Option => "u64",
        ];
        AssetResourceStatus RESOURCE_LOADED = 3 => "resource-status-loaded" @397 [];
        AssetResourceStatus RESOURCE_FAILED = 4 => "resource-status-failed" @398 [
            error: Utf8(ipp_core::services::asset_management::MAX_ASSET_ERROR_BYTES as u32),
        ];
    }
}

pub(crate) const CONVENTIONS: &[(&str, &str)] = &[
    ("dataset-request-magic", "49504453"),
    ("dataset-response-magic", "49504452"),
    (
        "dataset-protocol",
        "connection-u64;request-u64-increasing;request-tag-u8;credit-is-transport-only;one-final-update-result-on-begin-id;domain-failure=outcome-prefix,index-u64,reason-utf8;malformed-incomplete-update-refused-without-mutation;pages-independent;incarnation-zero=any;last-row-zero=none;no-demand-or-time-side-effects",
    ),
    (
        "dataset-values",
        "count-u32;value=core-kind-u8,payload;f32-or-matrices=ieee754-le;ints=exact-i32-or-u32-le;bool=u8-0-or-1;text=length-u32,utf8;no-assets;decode-representation-before-ordered-service-domain-admission",
    ),
    (
        "attachment-receipts",
        "session-owned-bounded-registry;effects=ordered-operation-index,exact-parent,anchor,component-incarnation,nonreused-write-revision,child;conditional-detach-resolves-at-operation;partial-prefix-retained;pending-is-not-retired;release-invalidates-handle;runtime-only;reply-and-registry-capacity-before-callbacks",
    ),
    (
        "gui-local",
        "ordinary-world-entity-component-incarnation;payloads=length-u32-bytes;per-world-session-only;query=kind-u8:entity0-u64|tree1-root?-bool-u64,after?-bool-u64,limit-u16-1..256,maxdepth-u16-0..64;action=world-u64x2,entity-u64,component-u16,incarnation-u64,revision-u32,operation-u8:press0|toggle1|scalar2-f32|text3-utf8|focus4-part-u32|replace5-value|blur6;value=tag-u8:none0|bool1-u8|scalar2-f32|text3-utf8-max65536;page=world-u64x2,next?-bool-u64,count-u32-max256,row*;row=entity-u64,parent?-bool-u64,order-u128-le,depth-u16,control?-bool-(target,role-u8:button0|checkbox1|slider2|text3,revision-u32,value,label-utf8,ancestry-count-u32-u64*,enabled-bool,visible-bool,available-bool,focused-bool,hovered-bool,pressed-bool,captured-bool);terminal=tag-u8:applied0-effect|rejected1-reason|cancelled2;effect=target,source-u8:semantic0|replacement1,tick-u64,ancestry-count-u32-u64*,kind-u8:pressed0|focus-changed1-focused-bool-changed-bool-part-u32|committed2-revision-u32-value;reason=u8:session0|capacity1|duplicate2|unavailable3|context6|path7|cancelled8|delivery-session9|delivery-capacity10|target11|revision12-current-u32|local-unavailable13|unsupported14|value15|revision-exhausted16;reserve-slot-rejection-and-exact-applied-bytes-before-mutation;single-terminal-no-generic-command-ack;header-tick=applied-effect-tick|no-effect-zero;terminal-not-frame-observation;no-root-required;equal-replacement-advances-revision;visited-entity-pages-not-state-replication",
    ),
    (
        "gui-scroll",
        "ordinary-control-roles=scroll-view4|virtual-list5;actions=scroll-to8-f32x2|scroll-by9-f32x2|scroll-to-index10-u32-f32;value=scroll4-offset-f32x2-anchor-index-u32-anchor-offset-f32;snapshot-trailer=scroll?-bool-(revision-u32,viewport-f32x2,content-f32x2,capacity-f32x2,item-count?-bool-u32,first-u32,last-u32);effect-source=layout3;effect=scroll-changed5-committed-revision-u32-value-scroll-snapshot;application-class;single-authoritative-position;owner-normalizes-measurements-during-layout-before-completed-paint-and-semantics;shrink-keeps-clamped-surviving-anchor-no-regrowth-intent;runtime-measurements-excluded-from-persistence",
    ),
    (
        "host-presentation",
        "root-binding=output,viewport,host-u64,generation-u64;root-config-independent-of-surface-selection-and-authoring-sessions;clear-compares-exact-generation;one-surface-one-selected-view;selection-fresh-on-equal-rebind;resize-rebinds-selected-output-and-reselects-in-one-step;context-loss-fences-pending-completion;actual-successful-draw-only;no-headless-noop-or-invalid-camera-clear-success;exact-publication-constrains-current-authorized-draw-never-history-replay;viewport-exact-no-silent-clamp;capture=top-left-rgba8;immutable-completed-capture-survives-rebind-and-context-loss;capture-connection-owned-release-expiry-disconnect;frame-deadline-monotonic-host-time;no-simulation-step",
    ),
    ("host-request-magic", HOST_REQUEST_MAGIC_HEX),
    (
        "asset-source-data-plane",
        "revision=1;request=IPAS,session-u64,request-u64,tag-u8;response=IPAR,session-u64,request-u64,result-u8:ok0|error1-string;begin0=source,length-u64;chunk1=transfer-u64,offset-u64,bytes-u32-length;finish2=transfer-u64;cancel3=transfer-u64;release4=source;source=kind-u32,uri-utf8,variant-u32;chunk-limit=65536;frame-limit=65664;begin-request-is-transfer-id;session-fenced;ordered-chunks;complete-only-registration;no-world-tick;independent-of-command-batches",
    ),
    ("host-response-magic", HOST_RESPONSE_MAGIC_HEX),
    (
        "mesh-skin-streams",
        "IPPM-v3;semantic4-format4=u8x4;semantic5-format5=f32x4;paired;indices=0..31;weights=finite-0..1-positive-sum-normalized;rigid-omits-streams",
    ),
    ("endianness", "little"),
    ("bool", "u8;false=0;true=1;other-values-reject"),
    (
        "render-state-patch",
        "mask-u16;masked-field-limit-is-presence-bit;unknown-bits-reject;omitted-unchanged;empty-noop-no-event;linear-rgb=finite-0..1;stage0-ordered;atomic;session-default-reset",
    ),
    (
        "hello",
        "request=IPPB;reply=IPPB,version-u32,schema-hash-u64,connection-u64;no-client-claim;client-decides-compatibility",
    ),
    (
        "contract-request",
        "request=IPCQ;reply=IPCR,contract=IPPB,version-u32,schema-hash-u64,descriptors;after-hello;admitted-and-charged-as-reply",
    ),
    (
        "host-control",
        "revision=2;request=IPPH-2-0-0-0,connection-u64,request-u64,tag-u8;response=IPPA-2-0-0-0,connection-u64,request-u64,tag-u8;requests=1-list,2-create,3-open,4-rename,5-destroy,6-detach,14-resolve-world,15-bind-output,16-resolve-output,17-set-root,18-clear-root;responses=1-worlds,2-attached,3-world,4-complete,5-error,6-detached,10-world-reference,11-output-reference,12-created;create=world-options,selected-system-names-option,canvas-state-option=extent-f32x2,units-per-metre-f32-finite-positive,only-with-canvas-system;output-reference=world-reference,target-u8:canvas0-world-lifetime|camera1-entity-u64,incarnation-u64;attached=descriptor,session-u64,selected-world-manifest,world-reference;world-manifest=systems-string-list,components-u16-list,operations-u8-list;operations=entity-links0,animation2,joint-animation3,constraints4,look-at5,geometry6,rendering7,camera8,surface9,gui10,particles11,canvas12;descriptor=id-u64,symbol-string,persistent-u128;selector=tag-u8:0-id-u64,1-symbol-string;connection-hello=announcement-only;standalone-session-hello=announcement-and-world-manifest;creation-independent-of-opening;opening-independent-of-root;ordered-with-world-ingress;world-list-page=32;session-fresh;temporary-explicit;world-clock-host-owned",
    ),
    (
        "world-persistence",
        "IPPW-version=8;authored-graph;graph-local-node-ids;unchanged-asset-references;no-source-reads;target-contract-required;host-requests=8-save,9-read,10-begin-load,11-write,12-finish,13-cancel,19-inspect,20-names,21-bindings,22-ack;host-responses=7-transfer,9-chunk,13-typed-busy-world,14-metadata-page,15-graph-loaded,16-binding-page;job-offset-length=u64;page-offset=u32;chunk=bytes-u32-max65536;max-file=67108864;preview-and-renames-bound-to-same-transfer;load-revalidates;private-all-or-none-publication;all-created-exact-refs-journaled-before-reply;ack-after-all-binding-pages;cancel-timeout-disconnect-destroy-only-unacknowledged-transfer-owned-worlds-without-cascade;acknowledged-worlds-outlive-connection",
    ),
    (
        "request-id",
        "nonzero-rpc-and-query;zero-command-and-unsolicited-event;commands-no-reply",
    ),
    (
        "system-state-events",
        "zero-id;sparse-committed-values;no-success-or-failure;no-command-correlation;nonempty-mask",
    ),
    ("length-prefix", "u32"),
    ("utf8", "strict"),
    ("max-message-bytes", "1048576"),
    ("command-page-bytes", "262144"),
    ("batch-outcome-aliases", "32768"),
    ("lifecycle-preferred-page-members", "2728"),
    (
        "lifecycle-watch",
        "exact-world-session;single-owned-ack;apply-cut-not-frame;outer-tick-zero;sorted-unique-member-generations;no-history;connection-byte-budget;kind-bits-or-within-target-domain;baseline-absence-zero;strict-acquisition-not-baseline;value-target=schema-fields-ascending-max64,kinds=value-changed128,baseline=component-lifetime;value-record=frame-end-tick,current-first-then-changed,absent-none,superseded-until-delivered",
    ),
    ("unsupported", "hierarchy"),
    (
        "playback",
        "control-u32:play=0,pause=1,stop=2,seek=3,restart=4;time-f64:nonnegative;nonseek-time=0;state-u32:stopped=0,playing=1,paused=2,completed=3;event-u32:started=0,paused=1,stopped=2,completed=3,invalidated=4,failed=5;reason-empty=none;stage0-ordered;world-owned-controller;multi-entity-drivers;seek-no-advance;stop-withdraws;completion-holds;loops-no-completion",
    ),
    (
        "geometry-query",
        "normalized-top-left;nonzero-viewport;RootView=current-root-exact-output-and-viewport;PublicationView=available-retained-CPU-history-without-presentation-or-input-authority;completed-camera-and-geometry;World-qualified-hits-and-publication-identities;camera-clipping;world-distance;entity-then-part-ties;no-live-active-camera-fallback",
    ),
    (
        "dynamic-property-values",
        "f32:1,i32:2,u32:3,bool:4,vec2:5,vec3:6,vec4:7,mat2:8,mat3:9,mat4:10,asset:12;asset=type-u16,variant-u32,source-utf8;retired-tag11-rejected;asset-type-is-value;consumer-validates-requirements",
    ),
];

/// Numeric bounds generated clients enforce that no wire layout field carries, each
/// read from its Rust constant so generated codecs never repeat the value.
pub(crate) const LIMITS: &[(&str, u32)] = &[
    ("dataset-chunk-bytes", crate::dataset::CHUNK_BYTES as u32),
    ("dataset-update-bytes", crate::dataset::UPDATE_BYTES as u32),
    ("dataset-frame-bytes", crate::dataset::FRAME_BYTES as u32),
    ("dataset-page-bytes", crate::dataset::PAGE_BYTES as u32),
    ("dataset-page-rows", crate::dataset::PAGE_ROWS as u32),
    ("dataset-columns", crate::dataset::COLUMNS as u32),
    ("dataset-name-bytes", crate::dataset::NAME_BYTES as u32),
    ("dataset-deltas", crate::dataset::DELTAS as u32),
    ("dataset-transfers", crate::dataset::TRANSFERS as u32),
    (
        "dataset-staging-bytes",
        crate::dataset::STAGING_BYTES as u32,
    ),
    ("dataset-producers", crate::dataset::PRODUCERS as u32),
    ("entity-tree-depth", crate::MAX_ENTITY_TREE_DEPTH as u32),
    (
        "physics-substeps",
        ipp_core::systems::physics::MAX_PHYSICS_SUBSTEPS as u32,
    ),
    ("mesh-vertices", ipp_core::MAX_MESH_VERTICES),
    (
        "skin-palette-joints",
        ipp_core::services::asset_management::MAX_SKIN_JOINTS as u32,
    ),
];

pub(crate) const ASSET_FORMATS: &[AssetFormat] = &[
    AssetFormat {
        name: "ASSET_EXPRESSION",
        type_id: ipp_core::services::asset_management::formats::expression::EXPRESSION_TYPE.0,
        format: "IPPE;version-u32=1;inputs-u32;nodes-u32;output-u32;input=name-utf8,core-kind-u8;node=input0|constant1|unary2|binary3|clamp4|ternary5|fallback6;references-u32;bool-constant-u32;text-length-u32;exact-core-values;immutable;one-shared-core-expression-declaration-codec",
    },
    AssetFormat {
        name: "ASSET_FONT",
        type_id: 17,
        format: "IPPF;version=2;quadratic-contours;original-glyph-identities;cmap;metrics;pair-kerning;ligatures;cpu-layout;renderer-owned-acceleration",
    },
    AssetFormat {
        name: "ASSET_DRAWING",
        type_id: 18,
        format: "IPPD;version=1;quadratic-contours;paint-order;solid-srgb-rgba;nonzero-or-evenodd;source-bounds;tolerance;renderer-owned-acceleration",
    },
    AssetFormat {
        name: "ASSET_PARTICLE_CACHE",
        type_id: ipp_core::systems::particles::PARTICLE_CACHE_TYPE.0,
        format: "IPPC;version-u32=1;space-u32=local0|world1;frames-u32;directory=time-f32,offset-u32,count-u32;sample=id-u64,birth-f32,death-f32,position-f32x3,velocity-f32x3,rotation-f32x4,size-f32;60-byte-samples;ordered-times-and-identities;exact-payload",
    },
    AssetFormat {
        name: "ASSET_PARTICLE_SURFACE",
        type_id: ipp_core::systems::particles::PARTICLE_SURFACE_TYPE.0,
        format: "IPPM;version=1|2|3;decoded-mesh-metadata;triangle-area-weighted-emission;cpu-only",
    },
    AssetFormat {
        name: "ASSET_SHADER",
        type_id: ipp_core::services::asset_management::formats::shader::SHADER_TYPE.0,
        format: "IPPH;version-u32=3;recipe-flags-u32;backend-utf8;attributes-u32;parameters-count-u32:name-utf8,kind-u8;backends-count-u32:name-utf8,vertex-utf8,fragment-utf8,paint-utf8;paint-excludes-stages-recipe-attributes;paint-parameters=f32,vec2,vec3,vec4;immutable;interface=glsl-es-300-v1;shader-parameter-kinds=f32:1,i32:2,u32:3,bool:4,vec2:5,vec3:6,vec4:7,mat2:8,mat3:9,mat4:10,texture2D:11",
    },
    AssetFormat {
        name: "ASSET_GEOMETRY",
        type_id: ipp_core::systems::geometry::GEOMETRY_TYPE.0,
        format: "IPPG;version-u32=1;count-u32>=1;part=tag-u32,parameters-f32x7,trs-f32x10,joints-u32x2;box0=min3,max3,zero;sphere1=center3,radius,zero3;pill2=start3,end3,radius;joints-none=4294967295,4294967295;joint-pair-requires-skeleton:valid-ordinals-and-zero-endpoints;positive-radius;finite-values;exact-payload;union-leaf-order;geometry-skeleton-zero=own-skin-or-self",
    },
    AssetFormat {
        name: "ASSET_ANIMATION",
        type_id: ipp_core::systems::animation::ANIMATION_TYPE.0,
        format: "IPPA;version-u32=4;track=target-u8:property0|joints1|dynamic2|entity-link3;entity-link-key-kind10=parent-slot-u32,before-slot-u32;none-slot=4294967295;slots-resolve-per-driver;dynamic=component-u16,name-utf8;dynamic-value-kind11=length-u32,typed-value;joints=count-u32>=1,ordinals-u32-ascending;pose-kind9=count-u32,trs-f32x10;pose-count-matches-joints;duration-f64;tracks-u32>=1;property=component-u16,offset-count-u8:1|4,offsets-u32;key-count-u32;key=time-f64,value,curve-u8;value=field-kind-u8,payload;quaternion-kind=8:xyzw-f32;entity=u64;owned=length-u32,bytes;curve=step:0,linear:1,bezier:2;bezier=time1-f64,value1,time2-f64,value2;monotone-times;last-key-step;exact-payload",
    },
    AssetFormat {
        name: "ASSET_SKELETON",
        type_id: ipp_core::SKELETON_TYPE.0,
        format: "IPPS;version=1;count-u32>=1;parent-u32-root=4294967295;parent-precedes-child;trs-f32x10;exact-payload",
    },
    AssetFormat {
        name: "ASSET_POSE",
        type_id: ipp_core::POSE_TYPE.0,
        format: "IPPP;version=1;count-u32>=1;trs-f32x10;exact-payload",
    },
    AssetFormat {
        name: "ASSET_SKIN",
        type_id: ipp_core::SKIN_TYPE.0,
        format: "IPPB;version=1;count-u32=1..32;joint-u32;inverse-bind-f32x16-column-major-affine-invertible;exact-payload",
    },
    AssetFormat {
        name: "ASSET_MESH",
        type_id: ipp_core::MESH_TYPE.0,
        format: "IPPM;version=1|2|3;v1=position-f32x3,color-f32x3,index-u16;v2=position-f32x3,color-f32x3,uv-f32x2,index-u16;v3=ordered-attribute-descriptors-and-packed-streams,normal-f32x3-semantic4-finite-nonzero;finite-values;loaded-means-usable",
    },
    AssetFormat {
        name: "ASSET_TEXTURE",
        type_id: ipp_core::TEXTURE_TYPE.0,
        format: "IPPT;version=3;width-u32;height-u32;rgba8-srgb-linear-alpha;top-left-row-first;exact-payload;loaded-means-usable",
    },
];

macro_rules! reasons {
    ($( $(#[$meta:meta])* $reason:ident),+ $(,)?) => {
        pub(crate) const REASONS: &[&str] = &[$( $(#[$meta])* stringify!($reason)),+];

        pub(crate) fn error_name(reason: ipp_core::ErrorReason) -> &'static str {
            match reason {
                $( $(#[$meta])* ipp_core::ErrorReason::$reason => stringify!($reason)),+
            }
        }
    };
}

reasons! {
    NonConvergentCommit,
    InvalidEntity,
    UnknownAlias,
    DuplicateAlias,
    DuplicateSymbolicId,
    UnknownComponent,
    MissingComponent,
    MissingCreationContract,
    InvalidField,
    InvalidValue,
    Capacity,
    UnsupportedDependency,
    MissingSymbolicId,
    ValueMismatch,
    StaleTarget,
    Unavailable,
    UnsupportedAction,
    InvalidAsset,
    MissingAsset,
    DuplicateAsset,
    NoActiveCamera,
    ActiveCamera,
    InvalidViewport,
    GeometryUnavailable,
    InvalidGeometry,
}

pub(crate) fn write_contract(sink: &mut impl ContractSink) {
    sink.write(&3u16.to_le_bytes());

    sink.write(&((CONVENTIONS.len() + 1) as u16).to_le_bytes());
    for (name, value) in CONVENTIONS {
        write_string(sink, name);
        write_string(sink, value);
    }

    write_string(sink, "data-authoring");
    write_string(sink, super::data_authoring::metadata());

    sink.write(&(LIMITS.len() as u16).to_le_bytes());
    for (name, value) in LIMITS {
        write_string(sink, name);
        sink.write(&value.to_le_bytes());
    }

    sink.write(&(LAYOUTS.len() as u16).to_le_bytes());
    for layout in LAYOUTS {
        write_layout(sink, layout);
    }

    sink.write(&(TAGS.len() as u16).to_le_bytes());
    for tag in TAGS {
        write_string(sink, tag.name);
        sink.write(&[tag.space as u8, tag.value]);
        write_string(sink, tag.layout);
    }

    sink.write(&(ASSET_FORMATS.len() as u16).to_le_bytes());
    for format in ASSET_FORMATS {
        write_string(sink, format.name);
        sink.write(&format.type_id.to_le_bytes());
        write_string(sink, format.format);
    }

    sink.write(&(REASONS.len() as u16).to_le_bytes());
    for reason in REASONS {
        write_string(sink, reason);
    }
}

fn write_layout(sink: &mut impl ContractSink, layout: &WireLayout) {
    write_string(sink, layout.name);
    sink.write(&(layout.fields.len() as u16).to_le_bytes());
    for field in layout.fields {
        write_string(sink, field.name);
        sink.write(&[field.encoding as u8]);
        sink.write(&field.limit.to_le_bytes());
        write_string(sink, field.target);
    }
}

#[cfg(test)]
#[path = "wire_manifest_tests.rs"]
mod tests;
