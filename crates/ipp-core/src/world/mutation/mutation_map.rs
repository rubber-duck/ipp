//! A commit usually touches one component. Keep that entry inline and
//! promote to a B-tree for deterministic callback order on larger commits.

use std::collections::BTreeMap;

use crate::{ComponentValue, EntityId};

type Key = (EntityId, u16);

pub(in crate::world) struct ComponentChange {
    /// Retained identity at the start of this commit, before any operation.
    pub previous: Option<u64>,
    /// Removed components and sparse numeric edits have no whole candidate.
    pub candidate: Option<ComponentValue>,
}

#[derive(Default)]
pub(in crate::world) struct ComponentChanges {
    single: Option<(Key, ComponentChange)>,
    multiple: BTreeMap<Key, ComponentChange>,
}

impl ComponentChanges {
    pub fn get(&self, key: &Key) -> Option<&ComponentChange> {
        match &self.single {
            Some((k, change)) => (k == key).then_some(change),
            None => self.multiple.get(key),
        }
    }

    pub fn contains_key(&self, key: &Key) -> bool {
        self.get(key).is_some()
    }

    pub fn candidate(&self, key: &Key) -> Option<&ComponentValue> {
        self.get(key)?.candidate.as_ref()
    }

    pub fn candidate_mut(&mut self, key: &Key) -> Option<&mut ComponentValue> {
        match &mut self.single {
            Some((k, change)) => (k == key).then_some(change),
            None => self.multiple.get_mut(key),
        }?
        .candidate
        .as_mut()
    }

    /// The first touch records the original incarnation. Subsequent touches
    /// replace or edit only the candidate, including a remove followed by insert.
    pub fn touch(&mut self, key: Key, previous: Option<u64>) -> &mut ComponentChange {
        let new = || ComponentChange {
            previous,
            candidate: None,
        };
        if let Some((old, _)) = &self.single
            && *old != key
        {
            let (old, value) = self.single.take().unwrap();
            self.multiple.insert(old, value);
        }
        if self.multiple.is_empty() {
            &mut self.single.get_or_insert_with(|| (key, new())).1
        } else {
            self.multiple.entry(key).or_insert_with(new)
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Key, &ComponentChange)> {
        self.single
            .iter()
            .map(|(key, value)| (key, value))
            .chain(&self.multiple)
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&Key, &mut ComponentChange)> {
        self.single
            .iter_mut()
            .map(|(key, value)| (&*key, value))
            .chain(&mut self.multiple)
    }

    pub fn keys(&self) -> impl Iterator<Item = &Key> {
        self.iter().map(|(key, _)| key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_incarnation_survives_replacement_spill_and_installation() {
        let mut changes = ComponentChanges::default();
        let key = |n| (EntityId::from_bits(n), ComponentValue::SCALAR);
        for (k, incarnation) in [(8, 1), (8, 2), (3, 3), (12, 4), (3, 5)] {
            changes.touch(key(k), Some(incarnation)).candidate =
                Some(ComponentValue::Scalar(crate::components::Scalar {
                    value: incarnation as f32,
                }));
            assert!(changes.candidate_mut(&key(k)).is_some());
        }
        let installed: Vec<_> = changes
            .iter_mut()
            .map(|(&key, change)| {
                let Some(ComponentValue::Scalar(value)) = change.candidate.take() else {
                    panic!("missing candidate");
                };
                (key, change.previous.unwrap(), value.value)
            })
            .collect();
        assert_eq!(
            installed,
            [(key(3), 3, 5.), (key(8), 1, 2.), (key(12), 4, 4.)]
        );
        assert!(changes.candidate(&key(8)).is_none());
        assert_eq!(changes.get(&key(8)).unwrap().previous, Some(1));
    }
}
