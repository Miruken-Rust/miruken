//! Port of Go's `graph_test.go`, plus early stops, cycles and the context tree.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::ControlFlow;
use std::sync::{Arc, Mutex, Weak};

use miruken::{Error, Setup, Traversing, TraversingAxis};

/// A tree node; equality and hashing are identity. A node holds its parent weakly,
/// so a test keeps every ancestor of the nodes it walks.
#[derive(Clone)]
struct Node(Arc<NodeData>);

struct NodeData {
    name: &'static str,
    parent: Mutex<Weak<NodeData>>,
    children: Mutex<Vec<Node>>,
}

impl Node {
    fn new(name: &'static str) -> Node {
        Node(Arc::new(NodeData {
            name,
            parent: Mutex::new(Weak::new()),
            children: Mutex::new(Vec::new()),
        }))
    }

    fn add(&self, children: &[&Node]) -> &Self {
        for child in children {
            *child.0.parent.lock().unwrap() = Arc::downgrade(&self.0);
            self.0.children.lock().unwrap().push((*child).clone());
        }
        self
    }
}

impl Traversing for Node {
    fn parent(&self) -> Option<Self> {
        self.0.parent.lock().unwrap().upgrade().map(Node)
    }

    fn children(&self) -> Vec<Self> {
        self.0.children.lock().unwrap().clone()
    }
}

impl PartialEq for Node {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Node {}

impl Hash for Node {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl fmt::Debug for Node {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0.name)
    }
}

type Visitor<'a> = &'a mut dyn FnMut(&Node) -> ControlFlow<()>;
type Walk<'a> = dyn Fn(Visitor<'_>) -> Result<(), Error> + 'a;

/// Collects the names a walk visits.
fn names(
    walk: impl FnOnce(&mut dyn FnMut(&Node) -> ControlFlow<()>) -> Result<(), Error>,
) -> Vec<&'static str> {
    let mut visited = Vec::new();
    walk(&mut |node| {
        visited.push(node.0.name);
        ControlFlow::Continue(())
    })
    .unwrap();
    visited
}

fn axis(node: &Node, axis: TraversingAxis) -> Vec<&'static str> {
    names(|v| node.traverse(axis, v))
}

/// Go's `TraversalTestSuite` tree.
struct Tree {
    root: Node,
    child1: Node,
    child3: Node,
}

fn tree() -> Tree {
    let root = Node::new("root");
    let child1 = Node::new("child1");
    let child2 = Node::new("child2");
    let child3 = Node::new("child3");
    child1.add(&[&Node::new("child11")]);
    child2.add(&[&Node::new("child21"), &Node::new("child22")]);
    child3.add(&[
        &Node::new("child31"),
        &Node::new("child32"),
        &Node::new("child33"),
    ]);
    root.add(&[&child1, &child2, &child3]);
    Tree {
        root,
        child1,
        child3,
    }
}

/// A root with three children, the last having one child (most `GraphTestSuite` cases).
fn small() -> (Node, Node, Node, Node) {
    let root = Node::new("root");
    let child1 = Node::new("child1");
    let child2 = Node::new("child2");
    let child3 = Node::new("child3");
    child3.add(&[&Node::new("child31")]);
    root.add(&[&child1, &child2, &child3]);
    (root, child1, child2, child3)
}

// TraversalTestSuite

#[test]
fn pre_order_traversal() {
    let t = tree();
    assert_eq!(
        names(|v| t.root.traverse_pre_order(v)),
        [
            "root", "child1", "child11", "child2", "child21", "child22", "child3", "child31",
            "child32", "child33"
        ]
    );
}

#[test]
fn post_order_traversal() {
    let t = tree();
    assert_eq!(
        names(|v| t.root.traverse_post_order(v)),
        [
            "child11", "child1", "child21", "child22", "child2", "child31", "child32", "child33",
            "child3", "root"
        ]
    );
}

#[test]
fn level_order_traversal() {
    let t = tree();
    assert_eq!(
        names(|v| t.root.traverse_level_order(v)),
        [
            "root", "child1", "child2", "child3", "child11", "child21", "child22", "child31",
            "child32", "child33"
        ]
    );
}

#[test]
fn reverse_level_order_traversal() {
    let t = tree();
    assert_eq!(
        names(|v| t.root.traverse_reverse_level_order(v)),
        [
            "child11", "child21", "child22", "child31", "child32", "child33", "child1", "child2",
            "child3", "root"
        ]
    );
}

// GraphTestSuite

#[test]
fn traverse_self() {
    let root = Node::new("root");
    assert_eq!(axis(&root, TraversingAxis::Itself), ["root"]);
}

#[test]
fn traverse_root() {
    let (root, _, _, child3) = small();
    assert_eq!(axis(&root, TraversingAxis::Root), ["root"]);
    let child31 = child3.children()[0].clone();
    assert_eq!(axis(&child31, TraversingAxis::Root), ["root"]);
}

#[test]
fn traverse_children() {
    let (root, ..) = small();
    assert_eq!(
        axis(&root, TraversingAxis::Child),
        ["child1", "child2", "child3"]
    );
}

#[test]
fn traverse_siblings() {
    let (_root, _child1, child2, _child3) = small();
    assert_eq!(axis(&child2, TraversingAxis::Sibling), ["child1", "child3"]);
}

#[test]
fn traverse_children_and_self() {
    let (root, ..) = small();
    assert_eq!(
        axis(&root, TraversingAxis::SelfOrChild),
        ["root", "child1", "child2", "child3"]
    );
}

#[test]
fn traverse_sibling_and_self() {
    let (_root, _child1, child2, _child3) = small();
    assert_eq!(
        axis(&child2, TraversingAxis::SelfOrSibling),
        ["child2", "child1", "child3"]
    );
}

fn lineage() -> (Node, Node, Node) {
    let root = Node::new("root");
    let child = Node::new("child");
    let grandchild = Node::new("grandChild");
    root.add(&[&child]);
    child.add(&[&grandchild]);
    (root, child, grandchild)
}

#[test]
fn traverse_ancestors() {
    let (_root, _child, grandchild) = lineage();
    assert_eq!(
        axis(&grandchild, TraversingAxis::Ancestor),
        ["child", "root"]
    );
}

#[test]
fn traverse_ancestors_and_self() {
    let (_root, _child, grandchild) = lineage();
    assert_eq!(
        axis(&grandchild, TraversingAxis::SelfOrAncestor),
        ["grandChild", "child", "root"]
    );
    assert_eq!(TraversingAxis::default(), TraversingAxis::SelfOrAncestor);
}

#[test]
fn traverse_descendants() {
    let (root, ..) = small();
    assert_eq!(
        axis(&root, TraversingAxis::Descendant),
        ["child1", "child2", "child3", "child31"]
    );
}

#[test]
fn traverse_descendants_reverse() {
    let (root, ..) = small();
    assert_eq!(
        axis(&root, TraversingAxis::DescendantReverse),
        ["child31", "child1", "child2", "child3"]
    );
}

#[test]
fn traverse_descendants_and_self() {
    let (root, ..) = small();
    assert_eq!(
        axis(&root, TraversingAxis::SelfOrDescendant),
        ["root", "child1", "child2", "child3", "child31"]
    );
}

#[test]
fn traverse_descendants_and_self_reverse() {
    let (root, ..) = small();
    assert_eq!(
        axis(&root, TraversingAxis::SelfOrDescendantReverse),
        ["child31", "child1", "child2", "child3", "root"]
    );
}

#[test]
fn traverse_ancestor_sibling_and_self() {
    let root = Node::new("root");
    let parent = Node::new("parent");
    let (child1, child2, child3) = (
        Node::new("child1"),
        Node::new("child2"),
        Node::new("child3"),
    );
    child3.add(&[&Node::new("child31")]);
    parent.add(&[&child1, &child2, &child3]);
    root.add(&[&parent]);
    assert_eq!(
        axis(&child3, TraversingAxis::SelfSiblingOrAncestor),
        ["child3", "child1", "child2", "parent", "root"]
    );
}

// Beyond Go's tests

#[test]
fn a_node_without_parent_has_no_siblings_or_ancestors() {
    let root = Node::new("root");
    assert!(axis(&root, TraversingAxis::Sibling).is_empty());
    assert!(axis(&root, TraversingAxis::Ancestor).is_empty());
    assert_eq!(axis(&root, TraversingAxis::SelfSiblingOrAncestor), ["root"]);
}

/// Stops after `n` visits.
fn first(
    n: usize,
    walk: impl FnOnce(&mut dyn FnMut(&Node) -> ControlFlow<()>) -> Result<(), Error>,
) -> Vec<&'static str> {
    let mut visited = Vec::new();
    walk(&mut |node| {
        visited.push(node.0.name);
        if visited.len() == n {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    })
    .unwrap();
    visited
}

#[test]
fn a_visitor_stops_the_whole_walk() {
    let t = tree();
    assert_eq!(
        first(2, |v| t.root.traverse_pre_order(v)),
        ["root", "child1"]
    );
    assert_eq!(
        first(3, |v| t.root.traverse_post_order(v)),
        ["child11", "child1", "child21"]
    );
    assert_eq!(
        first(2, |v| t.root.traverse_level_order(v)),
        ["root", "child1"]
    );
    assert_eq!(
        first(2, |v| t.root.traverse_reverse_level_order(v)),
        ["child11", "child21"]
    );
    assert_eq!(
        first(1, |v| t.root.traverse(TraversingAxis::Child, v)),
        ["child1"]
    );
    assert_eq!(
        first(1, |v| t.child1.traverse(TraversingAxis::Sibling, v)),
        ["child2"]
    );
    let child11 = t.child1.children()[0].clone();
    assert_eq!(
        first(2, |v| child11.traverse(TraversingAxis::SelfOrAncestor, v)),
        ["child11", "child1"]
    );
    assert_eq!(
        first(3, |v| t
            .child3
            .traverse(TraversingAxis::SelfSiblingOrAncestor, v)),
        ["child3", "child1", "child2"]
    );
    assert_eq!(
        first(2, |v| t.root.traverse(TraversingAxis::Descendant, v)),
        ["child1", "child2"]
    );
}

/// `a` and `b` are each other's child (and parent).
fn cycle() -> (Node, Node) {
    let a = Node::new("a");
    let b = Node::new("b");
    a.add(&[&b]);
    b.add(&[&a]);
    (a, b)
}

#[test]
fn walks_detect_cycles() {
    let (a, _) = cycle();
    let walks: [&Walk<'_>; 7] = [
        &|v| a.traverse_pre_order(v),
        &|v| a.traverse_post_order(v),
        &|v| a.traverse_level_order(v),
        &|v| a.traverse_reverse_level_order(v),
        &|v| a.traverse(TraversingAxis::Ancestor, v),
        &|v| a.traverse(TraversingAxis::Root, v),
        &|v| a.traverse(TraversingAxis::SelfOrDescendant, v),
    ];
    for walk in walks {
        let err = walk(&mut |_| ControlFlow::Continue(())).unwrap_err();
        assert!(matches!(err, Error::TraversalCycle { .. }), "{err:?}");
    }
    let err = a
        .traverse_pre_order(|_| ControlFlow::Continue(()))
        .unwrap_err();
    assert_eq!(err.to_string(), "circularity detected for node a");
}

#[test]
fn contexts_are_traversing() {
    let root = Setup::new().build();
    let child1 = root.child();
    let child2 = root.child();
    let grandchild = child1.child();

    let mut visited = Vec::new();
    root.traverse(TraversingAxis::SelfOrDescendant, |ctx| {
        visited.push(ctx.clone());
        ControlFlow::Continue(())
    })
    .unwrap();
    assert_eq!(
        visited,
        [
            root.clone(),
            child1.clone(),
            child2.clone(),
            grandchild.clone()
        ]
    );

    let mut visited = Vec::new();
    grandchild
        .traverse(TraversingAxis::Root, |ctx| {
            visited.push(ctx.clone());
            ControlFlow::Continue(())
        })
        .unwrap();
    assert_eq!(visited, std::slice::from_ref(&root));

    let mut visited = Vec::new();
    child2
        .traverse(TraversingAxis::SelfSiblingOrAncestor, |ctx| {
            visited.push(ctx.clone());
            ControlFlow::Continue(())
        })
        .unwrap();
    assert_eq!(visited, [child2.clone(), child1.clone(), root.clone()]);
}
