//! Asset lifecycle dispatch to every selected System in schedule order.

use crate::world::WorldContext;
use crate::world::systems;

impl WorldContext<'_> {
    pub(crate) fn dispatch_asset_lifecycle(
        &mut self,
        event: &crate::services::asset_management::AssetLifecycleEvent,
        before_release: bool,
    ) {
        let tick = self.world.tick;
        for index in 0..self.instances.before.len() {
            let (current, world) = self.system_at(index);
            let mut context = systems::SystemAssetContext {
                world,
                tick,
            };
            if before_release {
                current.system.before_asset_release(&mut context, event);
            } else {
                current.system.asset_lifecycle(&mut context, event);
            }
        }
    }
}

#[cfg(test)]
#[path = "asset_lifecycle_tests.rs"]
mod tests;
