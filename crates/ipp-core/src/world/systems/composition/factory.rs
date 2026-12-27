//! Declare built-in factories next to the Systems they construct.
//!
//! Capability groups affect authoring when another System is selected.
//! Dependencies order evaluation and remain separate from admission.

macro_rules! system_factory {
    (
        $factory:ident for $system:ident {
            $(capabilities {
                $(components [$($component:ident),+ $(,)?] $(requires $provider:path)?;)*
                $(operations [$($operation:ident),+ $(,)?] $(requires $support:path)?;)*
            })?
            $(dependencies: $dependencies:expr;)?
            create($this:ident, $context:ident) => $instance:expr
        }
    ) => {
        impl $crate::systems::SystemFactory for $factory {
            fn id(&self) -> $crate::systems::SystemId {
                $system::ID
            }

            $(
                fn capabilities(&self) -> $crate::systems::SystemCapabilities {
                    let mut capabilities = $crate::systems::SystemCapabilities::default();
                    $(
                        capabilities.components.extend(
                            [$($crate::ComponentValue::$component),+].map(|id| {
                                $crate::systems::SystemCapability::requiring(id, [$($provider)?])
                            }),
                        );
                    )*
                    $(
                        capabilities.operations.extend(
                            [$($crate::systems::WorldOperation::$operation),+].map(|op| {
                                $crate::systems::SystemCapability::requiring(op, [$($support)?])
                            }),
                        );
                    )*
                    capabilities
                }
            )?

            $(
                fn dependencies(&self) -> &[$crate::systems::SystemDependency] {
                    $dependencies
                }
            )?

            fn create(
                &$this,
                $context: &mut $crate::systems::SystemInitContext<'_>,
            ) -> Result<Box<dyn $crate::systems::System>, $crate::systems::SystemInitError> {
                let system: $system = $instance;
                Ok(Box::new(system))
            }
        }
    };
}

pub(in crate::world::systems) use system_factory;
