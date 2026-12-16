//! Which cached instances being built wait for which others, to find the dependency
//! cycles that span several resolutions (tasks, or overlapping parts of one).
//!
//! A cycle on one resolution chain is found on its frames. Two chains that each build an
//! instance the other needs would instead wait for each other's
//! [`InstanceCell`](crate::rt::InstanceCell) forever. So a wait for a contended cell is
//! recorded here first, and refused if it closes a loop. A cell that is free, which
//! includes every instance already built, never gets here.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::Key;

/// A cached instance under construction: a resolution chain holds the lock of its cell.
pub(crate) struct Building {
    /// The address of the cell.
    cell: usize,
    key: Key,
    /// Cleared when the construction ends. A composer can outlive it, and still carry
    /// its frame.
    active: AtomicBool,
}

impl Building {
    pub(crate) fn new(cell: usize, key: Key) -> Arc<Self> {
        Arc::new(Building {
            cell,
            key,
            active: AtomicBool::new(true),
        })
    }

    pub(crate) fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }
}

/// Ends the construction when dropped, whether it finished, failed or was cancelled.
pub(crate) struct BuildGuard(pub(crate) Arc<Building>);

impl Drop for BuildGuard {
    fn drop(&mut self) {
        self.0.active.store(false, Ordering::Release);
    }
}

/// `building` waits for the cell `to`.
struct Edge {
    wait: u64,
    building: Arc<Building>,
    to: usize,
}

#[derive(Default)]
struct Edges {
    next_wait: u64,
    /// By the cell that waits. One can wait for several, when its dependencies overlap.
    from: HashMap<usize, Vec<Edge>>,
}

/// The waits in progress in a root context and its children.
#[derive(Default)]
pub(crate) struct WaitGraph(Mutex<Edges>);

impl WaitGraph {
    /// Never held across an `.await`.
    fn edges(&self) -> MutexGuard<'_, Edges> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records that all of `waiting` wait for the cell `to`, until the guard is dropped.
    /// If one of them is what `to` (indirectly) waits for, records nothing and returns
    /// the keys that lead from `to` to it.
    pub(crate) fn wait(
        &self,
        waiting: Vec<Arc<Building>>,
        to: usize,
    ) -> Result<WaitGuard<'_>, Vec<Key>> {
        let mut edges = self.edges();
        if let Some(path) = edges.path(to, &waiting) {
            return Err(path);
        }
        let wait = edges.next_wait;
        edges.next_wait += 1;
        for building in &waiting {
            edges.from.entry(building.cell).or_default().push(Edge {
                wait,
                building: building.clone(),
                to,
            });
        }
        Ok(WaitGuard {
            graph: self,
            wait,
            waiting,
        })
    }
}

impl Edges {
    /// The keys after `start` on the shortest path from it to one of `targets`.
    fn path(&self, start: usize, targets: &[Arc<Building>]) -> Option<Vec<Key>> {
        // Each entry: a cell, and the keys that led to it.
        let mut queue = VecDeque::from([(start, Vec::new())]);
        let mut seen = HashSet::from([start]);
        while let Some((cell, mut path)) = queue.pop_front() {
            let target = targets.iter().find(|t| t.cell == cell);
            let edges = self.from.get(&cell).map_or(&[][..], Vec::as_slice);
            let mut active = edges.iter().filter(|e| e.building.is_active()).peekable();
            let key = target.or_else(|| active.peek().map(|e| &e.building));
            if let (Some(building), true) = (key, cell != start) {
                path.push(building.key.clone());
            }
            if target.is_some() {
                return Some(path);
            }
            for edge in active {
                if seen.insert(edge.to) {
                    queue.push_back((edge.to, path.clone()));
                }
            }
        }
        None
    }
}

/// A recorded wait. Dropping it, also when the waiting future is cancelled, forgets it.
pub(crate) struct WaitGuard<'a> {
    graph: &'a WaitGraph,
    wait: u64,
    waiting: Vec<Arc<Building>>,
}

impl Drop for WaitGuard<'_> {
    fn drop(&mut self) {
        let mut edges = self.graph.edges();
        for building in &self.waiting {
            if let Some(from) = edges.from.get_mut(&building.cell) {
                from.retain(|edge| edge.wait != self.wait);
                if from.is_empty() {
                    edges.from.remove(&building.cell);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn building(cell: usize) -> Arc<Building> {
        Building::new(cell, Key::name(cell.to_string()))
    }

    fn cycle(result: Result<WaitGuard<'_>, Vec<Key>>) -> Option<Vec<String>> {
        let path = result.err()?;
        Some(path.iter().map(Key::to_string).collect())
    }

    fn path(cells: &[usize]) -> Option<Vec<String>> {
        let keys = cells.iter().map(|c| Key::name(c.to_string()).to_string());
        Some(keys.collect())
    }

    #[test]
    fn a_wait_that_closes_a_loop_is_refused() {
        let graph = WaitGraph::default();
        let (a, b, c) = (building(1), building(2), building(3));
        let _a = graph.wait(vec![a], 2);
        let _b = graph.wait(vec![b.clone()], 3);
        // 1 → 2 → 3, then 3 → 1.
        assert_eq!(cycle(graph.wait(vec![c.clone()], 1)), path(&[2, 3]));
        // The refused wait left nothing behind.
        assert!(!graph.edges().from.contains_key(&3));
        // A diamond is no loop.
        assert!(graph.wait(vec![building(4)], 3).is_ok());
        // Nor is a second wait of the same instance.
        assert!(graph.wait(vec![b], 4).is_ok());
    }

    #[test]
    fn an_instance_cannot_wait_for_itself() {
        let graph = WaitGraph::default();
        assert_eq!(cycle(graph.wait(vec![building(1)], 1)), path(&[]));
    }

    #[test]
    fn every_enclosing_construction_waits() {
        let graph = WaitGraph::default();
        // 1 builds 2, which waits for 3; so 3 can't wait for 1.
        let _wait = graph.wait(vec![building(2), building(1)], 3);
        assert_eq!(cycle(graph.wait(vec![building(3)], 1)), path(&[3]));
    }

    #[test]
    fn a_dropped_wait_is_forgotten() {
        let graph = WaitGraph::default();
        let (a, b) = (building(1), building(2));
        let first = graph.wait(vec![a.clone()], 2);
        let second = graph.wait(vec![a], 3);
        drop(first);
        assert!(graph.wait(vec![b], 1).is_ok());
        assert!(graph.wait(vec![building(3)], 1).is_err());
        drop(second);
        assert!(graph.edges().from.is_empty());
    }

    #[test]
    fn a_finished_construction_waits_for_nothing() {
        let graph = WaitGraph::default();
        let a = building(1);
        let _wait = graph.wait(vec![a.clone()], 2);
        drop(BuildGuard(a));
        assert!(graph.wait(vec![building(2)], 1).is_ok());
    }
}
