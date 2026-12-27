use super::output::LifecycleMemberStatus;
use super::target_index::LifecycleTargetIndex;
use super::*;

const MAX_SESSIONS: usize = 128;

/// World-owned subscription policy; no storage references or delivery callbacks escape.
#[derive(Default)]
pub struct LifecyclePublisherSystem {
    sequence: u64,
    targets: LifecycleTargetIndex,
}

impl LifecyclePublisherSystem {
    /// Stable composition and generic command/event routing identity.
    pub const ID: SystemId = SystemId("ipp.lifecycle-publisher");

    /// Copy cumulative index work without visiting members or observing World time.
    pub fn target_work(&self) -> LifecycleTargetWork {
        self.targets.work
    }

    fn observe(&mut self, tick: u64, observation: &LifecycleObservation) {
        self.sequence = self
            .sequence
            .checked_add(1)
            .expect("World lifecycle sequence exhausted");

        for member in self.targets.matching(observation) {
            if let Some(output) = member.0.output.upgrade() {
                output.observe(member.id(), self.sequence, tick, observation);
            }
        }
    }

    fn membership(
        &mut self,
        world: super::super::SystemWorldView<'_>,
        session: u64,
        command: &LifecycleMembershipCommand,
    ) {
        let Some(mut pending) = command.take() else {
            return;
        };

        let rejection = if command.world() != world.reference() {
            Some(LifecycleMembershipRejection::StaleWorld)
        } else if command.session() != session {
            Some(LifecycleMembershipRejection::StaleSession)
        } else if command.action == LifecycleMembershipAction::Add && !command.output.0.tracking() {
            Some(LifecycleMembershipRejection::TrackingEnded)
        } else if command.action == LifecycleMembershipAction::Add
            && !self.targets.has_session(session)
            && self.targets.session_count() == MAX_SESSIONS
        {
            Some(LifecycleMembershipRejection::Capacity)
        } else if command.action == LifecycleMembershipAction::Add {
            pending
                .members
                .iter()
                .find_map(|member| match member.0.status.get() {
                    LifecycleMemberStatus::Pending => None,
                    LifecycleMemberStatus::Active => {
                        Some(LifecycleMembershipRejection::AlreadyActive)
                    }
                    LifecycleMemberStatus::Removed => {
                        Some(LifecycleMembershipRejection::StaleMember)
                    }
                })
        } else {
            None
        };

        let result = if let Some(rejection) = rejection {
            LifecycleMembershipResult::Rejected(rejection)
        } else {
            for member in &pending.members {
                let lifetime = match command.action {
                    LifecycleMembershipAction::Add => {
                        self.targets.add(session, member.clone());
                        let target = &member.0.target;
                        LifecycleTargetLifetime::Component {
                            entity_live: world.entity_is_live(target.entity),
                            incarnation: world
                                .component_incarnation(target.entity, target.component),
                        }
                    }
                    LifecycleMembershipAction::Remove => {
                        self.targets.remove(session, member);
                        LifecycleTargetLifetime::Removed
                    }
                };
                pending.baselines.push(LifecycleMembershipBaseline {
                    member: member.id(),
                    target: member.target(),
                    lifetime,
                });
            }

            LifecycleMembershipResult::Applied(pending.baselines)
        };

        command.finish(
            Some((self.sequence, world.next_tick())),
            result,
            pending.lease,
        );
    }
}

/// Stateless composition factory.
#[derive(Default)]
pub struct LifecyclePublisherSystemFactory;

crate::systems::composition::system_factory! {
    LifecyclePublisherSystemFactory for LifecyclePublisherSystem {
        create(self, _context) => LifecyclePublisherSystem::default()
    }
}

impl System for LifecyclePublisherSystem {
    operation_hooks!(Lifecycle);

    fn command(
        &mut self,
        context: &mut SystemCommandContext<'_>,
        session: u64,
        command: &dyn Any,
    ) -> Result<(), ErrorReason> {
        let command = command
            .downcast_ref::<LifecycleMembershipCommand>()
            .ok_or(ErrorReason::InvalidValue)?;
        self.membership(context.world.view(), session, command);
        Ok(())
    }

    fn lifecycle(
        &mut self,
        context: &SystemLifecycleContext<'_>,
        observation: &LifecycleObservation,
    ) {
        self.observe(context.world.next_tick(), observation);
    }

    fn release_session(&mut self, session: u64) {
        for output in self.targets.release_session(session) {
            output.retire();
        }
    }

    fn update(&mut self, _: &mut SystemUpdateContext<'_, '_>) {}

    fn observe_frame(&mut self, world: super::super::SystemWorldView<'_>, tick: u64) {
        self.targets.observe_values(world, tick);
    }
}

#[cfg(test)]
#[path = "target_tests.rs"]
mod target_tests;
