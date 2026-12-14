//! Graph traversal (Go's `graph.go`): the [`Traversing`] trait, the
//! [`TraversingAxis`] paths, and pre-order, post-order, level-order and
//! reverse-level-order walks.

use std::collections::{HashSet, VecDeque};
use std::fmt;
use std::hash::Hash;
use std::ops::ControlFlow;

use crate::Error;

/// A path through a graph of [`Traversing`] nodes, relative to a starting node
/// (Go's `TraversingAxis`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum TraversingAxis {
    /// The node alone (Go's `TraverseSelf`; `Self` is a Rust keyword).
    Itself,
    /// The top of the node's tree.
    Root,
    /// The node's children.
    Child,
    /// The node's parent's other children.
    Sibling,
    /// The node's parent, its parent, and so on up to the root.
    Ancestor,
    /// Every node below the node, level by level.
    Descendant,
    /// Every node below the node, deepest level first.
    DescendantReverse,
    /// The node, then its children.
    SelfOrChild,
    /// The node, then its siblings.
    SelfOrSibling,
    /// The node, then its ancestors. The default.
    #[default]
    SelfOrAncestor,
    /// The node, then its descendants level by level.
    SelfOrDescendant,
    /// The node's descendants deepest level first, then the node.
    SelfOrDescendantReverse,
    /// The node, its siblings, then its ancestors.
    SelfSiblingOrAncestor,
}

/// A node in a graph that can be walked (Go's `Traversing`).
///
/// Implement [`parent`](Traversing::parent) and
/// [`children`](Traversing::children); the walks are provided. A visitor returns
/// [`ControlFlow::Break`] to stop the whole walk early, which then returns `Ok(())`.
///
/// Equality must mean *the same node* (identity), not equal contents: it is how a
/// walk skips the starting node among its siblings and detects a node reached twice,
/// which fails the walk with [`Error::TraversalCycle`].
pub trait Traversing: Sized + Clone + Eq + Hash + fmt::Debug {
    /// The node's parent, if any.
    fn parent(&self) -> Option<Self>;

    /// The node's children, in order.
    fn children(&self) -> Vec<Self>;

    /// Visits the nodes on `axis` (Go's `TraverseAxis`).
    fn traverse(
        &self,
        axis: TraversingAxis,
        mut visitor: impl FnMut(&Self) -> ControlFlow<()>,
    ) -> Result<(), Error> {
        done(traverse_axis(self, axis, &mut visitor))
    }

    /// Visits the node, then each child's subtree in order (Go's `TraversePreOrder`).
    fn traverse_pre_order(
        &self,
        mut visitor: impl FnMut(&Self) -> ControlFlow<()>,
    ) -> Result<(), Error> {
        done(pre_order(self, &mut visitor, &mut HashSet::new()))
    }

    /// Visits each child's subtree in order, then the node (Go's
    /// `TraversePostOrder`).
    fn traverse_post_order(
        &self,
        mut visitor: impl FnMut(&Self) -> ControlFlow<()>,
    ) -> Result<(), Error> {
        done(post_order(self, &mut visitor, &mut HashSet::new()))
    }

    /// Visits the node, then its tree level by level (Go's `TraverseLevelOrder`).
    fn traverse_level_order(
        &self,
        mut visitor: impl FnMut(&Self) -> ControlFlow<()>,
    ) -> Result<(), Error> {
        done(level_order(self, &mut visitor, false))
    }

    /// Visits the node's tree from the deepest level up, each level left to right,
    /// ending with the node (Go's `TraverseReverseLevelOrder`).
    fn traverse_reverse_level_order(
        &self,
        mut visitor: impl FnMut(&Self) -> ControlFlow<()>,
    ) -> Result<(), Error> {
        done(reverse_level_order(self, &mut visitor, false))
    }
}

/// `Err` is a cycle; `Ok(Break)` means the visitor stopped.
type Walk = Result<ControlFlow<()>, Error>;

/// The visitor as a trait object, so the recursive walks instantiate once.
type Visitor<'a, T> = &'a mut dyn FnMut(&T) -> ControlFlow<()>;

const CONTINUE: Walk = Ok(ControlFlow::Continue(()));

fn done(walk: Walk) -> Result<(), Error> {
    walk.map(|_| ())
}

/// Runs `$e` (a `ControlFlow`) and returns early from the walk on `Break`.
macro_rules! visit {
    ($e:expr) => {
        if $e.is_break() {
            return Ok(ControlFlow::Break(()));
        }
    };
}

/// Like [`visit!`] for a nested walk, which may also fail.
macro_rules! walk {
    ($e:expr) => {
        if $e?.is_break() {
            return Ok(ControlFlow::Break(()));
        }
    };
}

/// Records `node`, failing if it was already reached.
fn check<T: Traversing>(node: &T, visited: &mut HashSet<T>) -> Result<(), Error> {
    if !visited.insert(node.clone()) {
        return Err(Error::TraversalCycle {
            node: format!("{node:?}"),
        });
    }
    Ok(())
}

fn traverse_axis<T: Traversing>(node: &T, axis: TraversingAxis, visitor: Visitor<'_, T>) -> Walk {
    match axis {
        TraversingAxis::Itself => {
            visit!(visitor(node));
            CONTINUE
        }
        TraversingAxis::Root => {
            let mut visited = HashSet::new();
            let mut root = node.clone();
            while let Some(parent) = root.parent() {
                check(&parent, &mut visited)?;
                root = parent;
            }
            visit!(visitor(&root));
            CONTINUE
        }
        TraversingAxis::Child => children(node, visitor, false),
        TraversingAxis::SelfOrChild => children(node, visitor, true),
        TraversingAxis::Sibling => siblings(node, visitor, false, false),
        TraversingAxis::SelfOrSibling => siblings(node, visitor, true, false),
        TraversingAxis::SelfSiblingOrAncestor => siblings(node, visitor, true, true),
        TraversingAxis::Ancestor => ancestors(node, visitor, false),
        TraversingAxis::SelfOrAncestor => ancestors(node, visitor, true),
        TraversingAxis::Descendant => level_order(node, visitor, true),
        TraversingAxis::SelfOrDescendant => level_order(node, visitor, false),
        TraversingAxis::DescendantReverse => reverse_level_order(node, visitor, true),
        TraversingAxis::SelfOrDescendantReverse => reverse_level_order(node, visitor, false),
    }
}

fn children<T: Traversing>(node: &T, visitor: Visitor<'_, T>, with_self: bool) -> Walk {
    if with_self {
        visit!(visitor(node));
    }
    for child in node.children() {
        visit!(visitor(&child));
    }
    CONTINUE
}

fn ancestors<T: Traversing>(node: &T, visitor: Visitor<'_, T>, with_self: bool) -> Walk {
    if with_self {
        visit!(visitor(node));
    }
    let mut visited = HashSet::new();
    let mut parent = node.parent();
    while let Some(p) = parent {
        check(&p, &mut visited)?;
        visit!(visitor(&p));
        parent = p.parent();
    }
    CONTINUE
}

fn siblings<T: Traversing>(
    node: &T,
    visitor: Visitor<'_, T>,
    with_self: bool,
    with_ancestors: bool,
) -> Walk {
    if with_self {
        visit!(visitor(node));
    }
    let Some(parent) = node.parent() else {
        return CONTINUE;
    };
    for sibling in parent.children() {
        if sibling != *node {
            visit!(visitor(&sibling));
        }
    }
    if with_ancestors {
        return ancestors(&parent, visitor, true);
    }
    CONTINUE
}

fn pre_order<T: Traversing>(node: &T, visitor: Visitor<'_, T>, visited: &mut HashSet<T>) -> Walk {
    check(node, visited)?;
    visit!(visitor(node));
    for child in node.children() {
        walk!(pre_order(&child, visitor, visited));
    }
    CONTINUE
}

fn post_order<T: Traversing>(node: &T, visitor: Visitor<'_, T>, visited: &mut HashSet<T>) -> Walk {
    check(node, visited)?;
    for child in node.children() {
        walk!(post_order(&child, visitor, visited));
    }
    visit!(visitor(node));
    CONTINUE
}

/// Level order from `node`; `skip_self` leaves `node` itself unvisited.
fn level_order<T: Traversing>(node: &T, visitor: Visitor<'_, T>, skip_self: bool) -> Walk {
    let mut visited = HashSet::new();
    let mut queue = VecDeque::from([node.clone()]);
    let mut first = true;
    while let Some(next) = queue.pop_front() {
        check(&next, &mut visited)?;
        if !(first && skip_self) {
            visit!(visitor(&next));
        }
        first = false;
        queue.extend(next.children());
    }
    CONTINUE
}

/// Reverse level order from `node`; `skip_self` leaves `node` itself unvisited. The
/// whole tree is collected (and checked for cycles) before the first visit.
fn reverse_level_order<T: Traversing>(node: &T, visitor: Visitor<'_, T>, skip_self: bool) -> Walk {
    let mut visited = HashSet::new();
    let mut queue = VecDeque::from([node.clone()]);
    let mut stack = Vec::new();
    while let Some(next) = queue.pop_front() {
        check(&next, &mut visited)?;
        queue.extend(next.children().into_iter().rev());
        stack.push(next);
    }
    // `node` is first on the stack, so it is visited last.
    for next in stack.iter().skip(usize::from(skip_self)).rev() {
        visit!(visitor(next));
    }
    CONTINUE
}
