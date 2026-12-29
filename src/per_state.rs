//! One value for each reachable state.
use crate::model::{at, index32};
use std::ops::{Index, IndexMut};

/// A table with an entry for every state of a graph, indexed by the state's
/// number and by nothing else. A number no state has is a mistake in the
/// checker, so it panics rather than read as a default a verdict could rest on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PerState<T>(Vec<T>);

impl<T> PerState<T> {
    pub(crate) fn new() -> Self {
        Self(Vec::new())
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    /// Adds the entry of the next state.
    pub(crate) fn push(&mut self, value: T) {
        self.0.push(value);
    }

    /// Every state's number and entry, in the order states were found.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (u32, &T)> {
        self.0
            .iter()
            .enumerate()
            .map(|(state, value)| (index32(state), value))
    }

    /// The first state whose entry satisfies `accept`.
    pub(crate) fn find(&self, accept: impl Fn(&T) -> bool) -> Option<u32> {
        self.0.iter().position(accept).map(index32)
    }
}

impl<T: Clone> PerState<T> {
    pub(crate) fn filled(states: usize, value: T) -> Self {
        Self(vec![value; states])
    }
}

impl PerState<bool> {
    /// Sets the state's flag, and says whether it was clear.
    pub(crate) fn mark(&mut self, state: u32) -> bool {
        !std::mem::replace(&mut self[state], true)
    }
}

impl<T> FromIterator<T> for PerState<T> {
    fn from_iter<I: IntoIterator<Item = T>>(values: I) -> Self {
        Self(values.into_iter().collect())
    }
}

impl<T> Index<u32> for PerState<T> {
    type Output = T;

    fn index(&self, state: u32) -> &T {
        &self.0[at(state)]
    }
}

impl<T> IndexMut<u32> for PerState<T> {
    fn index_mut(&mut self, state: u32) -> &mut T {
        &mut self.0[at(state)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flag_is_marked_once() {
        let mut flags = PerState::filled(3, false);
        assert!(flags.mark(1));
        assert!(!flags.mark(1));
        assert_eq!(flags.find(|flag| *flag), Some(1));
        assert_eq!(flags.iter().filter(|(_, flag)| **flag).count(), 1);
    }

    #[test]
    #[should_panic(expected = "index out of bounds")]
    fn a_state_that_does_not_exist_is_not_read_as_a_default() {
        let flags = PerState::filled(3, false);
        let _ = flags[3];
    }
}
