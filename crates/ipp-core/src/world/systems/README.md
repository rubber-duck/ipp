# World Systems and Host configuration

Each World owns fresh instances of the Systems it selects from a fixed catalog. The Host retains reusable factories and shared services. Systems own behavior and bookkeeping, while components own per-instance data. The [runtime architecture](../../../../../docs/architecture/runtime.md#system-composition) defines composition, borrowing and frame order.

Construction validates required and conditional predecessors and fixes a deterministic sequential order. Initialization failure and teardown release completed instances in reverse order.

The immutable World manifest admits component declarations and typed animation/constraint targets independently of the compiled schema. Creation, adoption and private restoration use the same support checks; unavailable evaluators reject authoring rather than leaving inert declarations. Core entity-link animation needs no component evaluator. Inspection of an unselected animation system returns no controllers, while its mutation APIs report `UnsupportedDependency`.

Applications can configure [native physics extensions](physics/README.md#extending-a-host) at Host creation. Only test and instrumentation builds can substitute a factory graph for probes.

Queued commands declare foreign World lifetimes through the pure `System::command_world_references` hook. Host admission collects only borrow scope; each command receives its own restricted, short-lived [`HostIngressView`](../../host/ingress.rs) through `SystemCommandContext::host_ingress`. The owning System validates before its first mutation. The view reborrows current local storage and declared remote Worlds, root binding identities, attachment writes, input admission and publication/resource availability; it is not a generic guard or presentation grant. A source publication need not still be latest. Missing declarations, unavailable borrows and stale lifetimes fail closed, including native command scopes that did not acquire those foreign borrows. Already-admitted commands may finish while a later intent is Reserved.

Owned command payloads may carry subsystem RAII tickets for exactly-once terminal disposition and permit release. Queue filtering on session release and World destruction drop those payloads without requiring another frame. Generic dispatch does not fabricate external replies after session loss; delivery and cancellation policy belong to the owning subsystem. The [command-boundary tests](../host_ingress_tests.rs) exercise these lifetimes without a GUI service.

## Lifecycle boundaries

Ordered mutations retain applied effects on failure. Every selected System invalidates affected bindings before occupied component storage or shared resource payloads can be released or reused. Asynchronous subscription delivery cannot hold this barrier.

Entity and component removals use ordered World mutation. Shared asset release waits for all prepared World updates to finish. Prepared render and query outputs must reflect completed cleanup before publication.

## Source entrypoints

- [System and factory contracts](composition/system_trait.rs), [validated schedules](composition/schedule.rs), the [World manifest](composition/manifest.rs) and the [compiled catalog](composition/catalog.rs) define selection and order.
- [Factory declarations](composition/factory.rs) pair each built-in System with its stable identity and concrete type. [Scoped contexts](composition/contexts.rs) control access during each callback.
- [Ordered mutation](../mutation/mod.rs) and [asset lifecycle](../../services/asset_management/lifecycle.rs) implement invalidation and publication boundaries.
- [Persistence hooks](composition/persistence.rs) let each System capture and restore its own contribution through the [serialization service](../../services/world_serialization/README.md).

Factories declare ordering and required predecessors. A System that reads a predecessor keeps a typed slot resolved during initialization. [RenderSystem](render/system.rs) reads optional rig diagnostics and immutable assets. [AssetDependencySystem](asset_dependencies/system.rs) borrows Animation when selected and reconciles demand through the mutable asset service.

Resolution checks declared edges and concrete types before the World is published. A read checks the World and dependent identities before borrowing the stored slot. Each callback borrows only for its duration.

[WorldContext](../context.rs) lends the current instance separately from the other Systems. An update borrows ECS data and services directly through `SystemUpdateContext::world`. Temporary reads must end before a synchronous invalidation callback reborrows the Systems mutably.

`SystemRuntimeAccess` and `SystemWorldView` expose the same stored components, identity, metadata and link as outer inspection. Persistence uses the outer World boundary and System restoration hooks.

## Lifecycle and frame boundaries

The [frame loop](../update.rs) and [ordered mutation](../mutation/mod.rs) dispatch frame and operation callbacks. Systems list their mutation phases with `operation_hooks!`. Construction resolves the participating slots in schedule order. Systems interpret their own commands and reconcile their own changes. Constraint owns declaration binding and scalar evaluation, Animation owns playback commands and sampling, and Camera/Geometry own their queries. A final `System::observe_frame` pass after every System's finish pass lets the lifecycle publisher compare watched fields with the values it last reported. No component mirror is retained.

Earlier operations of a failed batch stay applied; an invalid operation has no effect. Generic commit calls every System's validation and synchronous `before_commit` hooks while old occupied storage remains live. Cleanup restores are owned values queued into the same barrier; if cleanup changes another component, every handler sees that change before any storage is cleared. Only after all handlers finish may storage be released, allocator slots reused, prepared values installed and applied observations published. `after_commit` refreshes subsystem bookkeeping. Evaluated commits do not publish client-authored component events. `SystemWorldView::effective_component` can inspect old storage even when deletion has been staged.

The prepare-evaluation pass initializes internal component inputs before Animation samples them; scheduled evaluation produces final component results. Skeleton owns its component's local/global pose allocation, Skin owns its palette, and bounding/picking components own evaluated geometry. [Hierarchy and terminal LookAt](hierarchy/README.md) keep affine placement and aimed rotation in their components, with distinct initial, terminal and final propagation passes. Systems own algorithms and shared bookkeeping. Invalid numerical rig results retain their allocation but suppress consumption until valid again. Typed internal animation targets bypass the public schema while public fields remain ordinary authored inputs.

## Shared assets and persistence

The resource service queues destructive releases. Host forwards transitions to every World and System, waits until all prepared World updates finish, completes every pre-release callback and component cleanup barrier, then releases payloads or identities. A single completed World cannot authorize a shared release while peer updates remain prepared. Payload unload preserves resource identity and indexed animation clocks/binding descriptions; actual identity/source invalidation follows whole-controller invalidation policy. The [asset service](../../services/asset_management/README.md) documents residency and demand bookkeeping.

The [lifecycle publisher](lifecycle_publisher/README.md) tracks exact component lifetimes and selected fields. Asset readiness is visible through resource inspection. Slow clients cannot retain component or resource borrows.

Every System has save/load callbacks with empty defaults. Generic World capture supplies selected identities, stored components and shared byte accounting; restore supplies fresh identity maps after generic component installation. The [serialization service](../../services/world_serialization/README.md) owns the current container format and opaque named contributions; no legacy adapter is retained. Animation owns its codec, reference validation, clock capture and driver reconstruction. Evaluated component buffers are never serialized, and unknown/unselected contributions reject restore explicitly.

[Host/system tests](../../../tests/host_systems.rs), [dependency tests](../../../tests/system_parameters.rs), [asset barrier tests](../../../tests/system_asset_lifecycle.rs) and internal storage tests cover generic contracts on real Host-owned Worlds. Maintained native WebSocket/browser worker suites cover lifecycle, animation, geometry and snapshots through generated clients; WebGL and GLES captures verify evaluated output and recovery. Parallel execution, mutable World-system dependencies and dynamic schedules remain outside this implementation.

## Compiled numeric evaluation

Per-frame evaluators use [typed component bindings](../direct_bindings/component_binding.rs) and [retained component queries](../direct_bindings/component_query.rs). Bindings originate from stable storage cells, not temporary mutable references; their lifecycle owner discards them before incarnation destruction. Access borrows the owning World's storage for each read or write. These helpers allocate only when membership/capacity changes and add no per-element virtual dispatch. Query owners call their before/after commit methods; preparation covers initial construction and restoration once.

`System::before_numeric_update` is the batched derived-result notification for compiled numeric writes. Its context exposes affected keys and old values, with no structural cleanup API. Numeric updates do not call commit validators or manufacture component replacements. Systems retain structural hooks for client edits, discrete resource/relationship changes and storage lifetime barriers. Output-dependent arithmetic guards are separate from binding/type validation.
