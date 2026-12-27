# Lifecycle publisher

`LifecyclePublisherSystem` tracks [exact entity/component pairs](targets.rs). A lifetime member reports insertion, replacement and removal of the component and deletion of the entity, even when the component is absent. A member can also observe selected field offsets, or request fields alone. Asset changes use the separate resource channel.

Each lifetime transition carries its original tick and World sequence. A failed operation leaves earlier effects visible. [Ordered indexes](target_index.rs) select one key for component transitions and the entity's key range on deletion. Session release retires every member in that session.

[Field observations](value_observation.rs) read evaluated storage at frame end. They report the current fields or absence after registration, then changes to the last reported state. An undelivered value can be superseded by newer state. Lifetime transitions always retain their order.

## Ordered membership and delivery

The Host creates a [LifecycleWatchOutput](output.rs) for one World and session. A [membership command](membership.rs) carries a page of members with reply capacity reserved before admission. Its acknowledgement freezes entity liveness and component incarnation or absence at the ordered command boundary. Later changes cannot rewrite the baseline.

Removing a member preserves queued observations before its acknowledgement. A new registration always receives a fresh member generation. Clients should install listeners before registering and locally fence disposed callbacks before awaiting removal.

The connection's [reliable output account](../../../services/reliable_output.rs) charges retained records and encoded storage through handoff. Exhaustion fails the affected connection. [Cumulative diagnostics](statistics.rs) count index lookups, candidate visits and successfully queued events and reserved bytes. Counters saturate and never decrease as messages drain.

[Tests](target_tests.rs) cover ordering, lifetime and accounting. `python tools/ipp.py test lifecycle` exercises generated native and worker clients. The [System lifecycle contract](../../../../../../docs/architecture/runtime.md#lifecycle-and-state-access) owns the cleanup boundary.
