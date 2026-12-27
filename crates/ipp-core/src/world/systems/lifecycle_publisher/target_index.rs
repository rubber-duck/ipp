use super::output::{LifecycleMemberStatus, LifecycleOutputState};
use super::value_observation::LifecycleValueMember;
use super::*;
use crate::world::systems::SystemWorldView;
use std::rc::Rc;

/// World-owned sparse indexes; removal retires entries without retaining tombstones.
#[derive(Default)]
pub(super) struct LifecycleTargetIndex {
    /// Lifetime members keyed by entity generation and component.
    by_target: BTreeMap<(EntityId, u16), BTreeMap<LifecycleWatchId, LifecycleWatchMember>>,
    /// Value members, each compared with the stored values at every frame end.
    values: BTreeMap<LifecycleWatchId, LifecycleValueMember>,
    by_session: BTreeMap<u64, BTreeMap<LifecycleWatchId, LifecycleWatchMember>>,
    pub work: LifecycleTargetWork,
}

impl LifecycleTargetIndex {
    pub fn add(&mut self, session: u64, member: LifecycleWatchMember) {
        member.0.status.set(LifecycleMemberStatus::Active);

        if !member.0.target.fields.is_empty() {
            self.values
                .insert(member.id(), LifecycleValueMember::new(member.clone()));
        }
        if member.0.target.lifetime {
            self.by_target
                .entry((member.0.target.entity, member.0.target.component))
                .or_default()
                .insert(member.id(), member.clone());
        }
        self.by_session
            .entry(session)
            .or_default()
            .insert(member.id(), member);
    }

    pub fn remove(&mut self, session: u64, member: &LifecycleWatchMember) {
        member.0.status.set(LifecycleMemberStatus::Removed);

        self.values.remove(&member.id());
        let key = (member.0.target.entity, member.0.target.component);
        if let Some(members) = self.by_target.get_mut(&key) {
            members.remove(&member.id());
            if members.is_empty() {
                self.by_target.remove(&key);
            }
        }

        if let Some(members) = self.by_session.get_mut(&session) {
            members.remove(&member.id());
            if members.is_empty() {
                self.by_session.remove(&session);
            }
        }
    }

    pub fn matching(
        &mut self,
        observation: &LifecycleObservation,
    ) -> impl Iterator<Item = &LifecycleWatchMember> {
        // A deletion visits only this entity's watched components, even if
        // some components were absent when the entity was deleted.
        let (entity, first, last) = match *observation {
            LifecycleObservation::Entity {
                entity,
                ..
            } => (entity, 0, u16::MAX),
            LifecycleObservation::Component {
                entity,
                component,
                ..
            } => (entity, component, component),
        };
        let work = &mut self.work;
        work.record(1, 0);
        self.by_target
            .range((entity, first)..=(entity, last))
            .flat_map(move |(_, members)| {
                work.record(0, members.len());
                members.values()
            })
            .filter(|member| member.is_active())
    }

    /// Compare every value member with the final stored values of `tick`, in member order.
    /// The cost is one visit per value member; unchanged members allocate nothing.
    pub fn observe_values(&mut self, world: SystemWorldView<'_>, tick: u64) {
        for value in self.values.values_mut() {
            value.observe(world, tick);
        }
    }

    pub fn release_session(&mut self, session: u64) -> Vec<Rc<LifecycleOutputState>> {
        let Some(members) = self.by_session.remove(&session) else {
            return Vec::new();
        };

        let mut outputs = BTreeMap::new();
        for member in members.into_values() {
            if let Some(output) = member.0.output.upgrade() {
                outputs.insert(member.id().output, output);
            }
            self.remove(session, &member);
        }

        outputs.into_values().collect()
    }

    pub fn session_count(&self) -> usize {
        self.by_session.len()
    }

    pub fn has_session(&self, session: u64) -> bool {
        self.by_session.contains_key(&session)
    }

    #[cfg(test)]
    pub fn counts(&self) -> (usize, usize, usize) {
        (
            self.by_target.len(),
            self.by_session.len(),
            self.by_target.values().map(BTreeMap::len).sum(),
        )
    }
}

impl Drop for LifecycleTargetIndex {
    fn drop(&mut self) {
        while let Some((&session, _)) = self.by_session.first_key_value() {
            for output in self.release_session(session) {
                output.retire();
            }
        }
    }
}
