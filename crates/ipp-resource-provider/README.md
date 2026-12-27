# Resource provider ABI

This dependency-free crate defines the synchronous native boundary between a Host and an immutable resource generator. It carries borrowed byte ranges and a function table; Rust types, allocator ownership and runtime World state remain on their own side of the boundary.

The [Rust declarations](src/lib.rs) and [C header](include/ipp_resource_provider.h) describe version one. A provider exports `ipp_resource_provider_v1`, validates its request and input, and emits complete named outputs through the Host callback. The Host copies each output and commits the family only after success. A failed or cancelled call publishes nothing. The library must remain loaded throughout the call and its callbacks; providers must not retain pointers or unwind across the boundary.

Hosts own immutable source names, input delivery, caching, library loading and reload revisions. An implementation reload must not change the bytes accepted under an existing source identity.

Generation is deterministic from the captured implementation, request and input. Native artifacts contain their implementation and use only process-stable platform dynamic dependencies. A library that reads mutable external code/data cannot satisfy immutable recovery; the initial Host loader snapshots one provider artifact and its input, not an arbitrary dependency closure.
