//! Dispatch along an axis (Go's `Axis(..)` builders and `Context.HandleAxis`): the
//! `Traverse` cases of Go's `context/test/context_test.go`, then handlers added to the
//! contexts on an axis, greedy calls and the registry.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use miruken::{block_on, handler, handles, Callback, Context, Setup, TraversingAxis};

/// The value stored in one context.
struct Data;

fn new_context() -> Context {
    Setup::new().build()
}

/// Resolves the stored `Data` from `ctx` along `axis`, checking it is `data`.
fn found(ctx: &Context, axis: TraversingAxis, data: &Arc<Data>) -> bool {
    match block_on(ctx.axis(axis).resolve::<Data>()).unwrap() {
        Some(resolved) => {
            assert!(Arc::ptr_eq(&resolved, data));
            true
        }
        None => false,
    }
}

fn store(ctx: &Context) -> Arc<Data> {
    let data = Arc::new(Data);
    ctx.store_shared(data.clone());
    data
}

#[test]
fn ancestors_by_default() {
    let root = new_context();
    let child = root.child();
    let grand_child = child.child();
    let data = store(&root);
    let resolved = block_on(grand_child.resolve::<Data>()).unwrap().unwrap();
    assert!(Arc::ptr_eq(&resolved, &data));
}

#[test]
fn self_axis() {
    let root = new_context();
    let child = root.child();
    let data = store(&root);
    assert!(!found(&child, TraversingAxis::Itself, &data));
    assert!(found(&root, TraversingAxis::Itself, &data));
}

#[test]
fn root_axis() {
    let root = new_context();
    let child = root.child();
    let data = store(&child);
    assert!(!found(&child, TraversingAxis::Root, &data));
    root.store_shared(data.clone());
    assert!(found(&root, TraversingAxis::Root, &data));
    assert!(found(&child, TraversingAxis::Root, &data));
}

#[test]
fn children() {
    let root = new_context();
    let _child1 = root.child();
    let child2 = root.child();
    let child3 = root.child();
    let grand_child = child3.child();
    let data = store(&child2);
    assert!(!found(&child2, TraversingAxis::Child, &data));
    assert!(!found(&grand_child, TraversingAxis::Child, &data));
    assert!(found(&root, TraversingAxis::Child, &data));
}

#[test]
fn siblings() {
    let root = new_context();
    let _child1 = root.child();
    let child2 = root.child();
    let child3 = root.child();
    let grand_child = child3.child();
    let data = store(&child3);
    assert!(!found(&root, TraversingAxis::Sibling, &data));
    assert!(!found(&child3, TraversingAxis::Sibling, &data));
    assert!(!found(&grand_child, TraversingAxis::Sibling, &data));
    assert!(found(&child2, TraversingAxis::Sibling, &data));
}

#[test]
fn children_or_self() {
    let root = new_context();
    let child1 = root.child();
    let _child2 = root.child();
    let child3 = root.child();
    let grand_child = child3.child();
    let data = store(&child3);
    assert!(!found(&child1, TraversingAxis::SelfOrChild, &data));
    assert!(!found(&grand_child, TraversingAxis::SelfOrChild, &data));
    assert!(found(&child3, TraversingAxis::SelfOrChild, &data));
    assert!(found(&root, TraversingAxis::SelfOrChild, &data));
}

#[test]
fn siblings_or_self() {
    let root = new_context();
    let _child1 = root.child();
    let child2 = root.child();
    let child3 = root.child();
    let grand_child = child3.child();
    let data = store(&child3);
    assert!(!found(&root, TraversingAxis::SelfOrSibling, &data));
    assert!(!found(&grand_child, TraversingAxis::SelfOrSibling, &data));
    assert!(found(&child3, TraversingAxis::SelfOrSibling, &data));
    assert!(found(&child2, TraversingAxis::SelfOrSibling, &data));
}

#[test]
fn ancestors() {
    let root = new_context();
    let child = root.child();
    let grand_child = child.child();
    let data = store(&root);
    assert!(!found(&root, TraversingAxis::Ancestor, &data));
    assert!(found(&grand_child, TraversingAxis::Ancestor, &data));
}

#[test]
fn ancestors_or_self() {
    let root = new_context();
    let child = root.child();
    let grand_child = child.child();
    let data = store(&root);
    assert!(found(&root, TraversingAxis::SelfOrAncestor, &data));
    assert!(found(&grand_child, TraversingAxis::SelfOrAncestor, &data));
}

/// The tree of Go's descendant cases: root → (child1, child2, child3 → grand_child),
/// with the value stored in the grandchild.
fn descendant_tree() -> (Context, Vec<Context>, Context, Arc<Data>) {
    let root = new_context();
    let children: Vec<Context> = (0..3).map(|_| root.child()).collect();
    let grand_child = children[2].child();
    let data = store(&grand_child);
    (root, children, grand_child, data)
}

#[test]
fn descendants() {
    let (root, children, grand_child, data) = descendant_tree();
    assert!(!found(&grand_child, TraversingAxis::Descendant, &data));
    assert!(!found(&children[1], TraversingAxis::Descendant, &data));
    assert!(found(&children[2], TraversingAxis::Descendant, &data));
    assert!(found(&root, TraversingAxis::Descendant, &data));
}

#[test]
fn descendants_reverse() {
    let (root, children, grand_child, data) = descendant_tree();
    assert!(!found(
        &grand_child,
        TraversingAxis::DescendantReverse,
        &data
    ));
    assert!(!found(
        &children[1],
        TraversingAxis::DescendantReverse,
        &data
    ));
    assert!(found(
        &children[2],
        TraversingAxis::DescendantReverse,
        &data
    ));
    assert!(found(&root, TraversingAxis::DescendantReverse, &data));
}

#[test]
fn descendants_or_self() {
    let (root, children, grand_child, data) = descendant_tree();
    assert!(!found(
        &children[1],
        TraversingAxis::SelfOrDescendant,
        &data
    ));
    assert!(found(&grand_child, TraversingAxis::SelfOrDescendant, &data));
    assert!(found(&children[2], TraversingAxis::SelfOrDescendant, &data));
    assert!(found(&root, TraversingAxis::SelfOrDescendant, &data));
}

#[test]
fn descendants_or_self_reverse() {
    let (root, children, grand_child, data) = descendant_tree();
    let axis = TraversingAxis::SelfOrDescendantReverse;
    assert!(!found(&children[1], axis, &data));
    assert!(found(&grand_child, axis, &data));
    assert!(found(&children[2], axis, &data));
    assert!(found(&root, axis, &data));
}

/// Go's DescendantsOrSELF: the value is in the starting context itself.
#[test]
fn descendants_or_self_found_in_self() {
    let root = new_context();
    let _child1 = root.child();
    let child2 = root.child();
    let child3 = root.child();
    let _grand_child = child3.child();
    let data = store(&root);
    assert!(!found(&child2, TraversingAxis::SelfOrDescendant, &data));
    assert!(found(&root, TraversingAxis::SelfOrDescendant, &data));
}

/// Go's AncestorsSIBLINGSorSelf: the value is in a sibling.
#[test]
fn self_sibling_or_ancestor_found_in_sibling() {
    let root = new_context();
    let _child1 = root.child();
    let child2 = root.child();
    let child3 = root.child();
    let grand_child = child3.child();
    let data = store(&child2);
    let axis = TraversingAxis::SelfSiblingOrAncestor;
    assert!(!found(&grand_child, axis, &data));
    assert!(found(&child3, axis, &data));
}

/// Go's ANCESTORSSiblingsOrSelf: the value is in an ancestor.
#[test]
fn self_sibling_or_ancestor_found_in_ancestor() {
    let root = new_context();
    let _child1 = root.child();
    let _child2 = root.child();
    let child3 = root.child();
    let grand_child = child3.child();
    let data = store(&child3);
    assert!(found(
        &grand_child,
        TraversingAxis::SelfSiblingOrAncestor,
        &data
    ));
}

// --- handlers added to the contexts on an axis --------------------------------------

struct Hit;

/// Records its name each time it handles a `Hit`.
struct Recorder {
    name: &'static str,
    log: Arc<Mutex<Vec<&'static str>>>,
}

#[handler(no_constructor)]
impl Recorder {
    #[handles]
    fn hit(&self, _: &Hit) {
        self.log.lock().unwrap().push(self.name);
    }
}

/// A registered handler: counts the `Hit`s that reach the registry.
#[derive(Default)]
struct Registered;

static REGISTERED: AtomicUsize = AtomicUsize::new(0);

#[handler]
impl Registered {
    #[handles]
    fn hit(_: &Hit) {
        REGISTERED.fetch_add(1, Ordering::SeqCst);
    }
}

/// root → (a → a1, b), a recorder added to each.
fn recorded_tree(setup: Setup) -> (Vec<Context>, Arc<Mutex<Vec<&'static str>>>) {
    let log = Arc::new(Mutex::new(Vec::new()));
    let root = setup.build();
    let a = root.child();
    let a1 = a.child();
    let b = root.child();
    let contexts = vec![root, a, a1, b];
    for (ctx, name) in contexts.iter().zip(["root", "a", "a1", "b"]) {
        ctx.add_handler(Recorder {
            name,
            log: log.clone(),
        });
    }
    (contexts, log)
}

fn take(log: &Mutex<Vec<&'static str>>) -> Vec<&'static str> {
    std::mem::take(&mut *log.lock().unwrap())
}

/// Go counts the handled results per axis; the port checks which contexts' handlers
/// ran, in order.
#[test]
fn greedy_commands_reach_each_context_on_the_axis() {
    let (contexts, log) = recorded_tree(Setup::new());
    let (root, a, a1, b) = (&contexts[0], &contexts[1], &contexts[2], &contexts[3]);
    let cases: [(&Context, TraversingAxis, &[&str]); 13] = [
        (a, TraversingAxis::Itself, &["a"]),
        (a1, TraversingAxis::Root, &["root"]),
        (root, TraversingAxis::Child, &["a", "b"]),
        (a, TraversingAxis::Sibling, &["b"]),
        (a1, TraversingAxis::Ancestor, &["a", "root"]),
        (root, TraversingAxis::Descendant, &["a", "b", "a1"]),
        (root, TraversingAxis::DescendantReverse, &["a1", "a", "b"]),
        (a, TraversingAxis::SelfOrChild, &["a", "a1"]),
        (b, TraversingAxis::SelfOrSibling, &["b", "a"]),
        (a1, TraversingAxis::SelfOrAncestor, &["a1", "a", "root"]),
        (
            root,
            TraversingAxis::SelfOrDescendant,
            &["root", "a", "b", "a1"],
        ),
        (
            root,
            TraversingAxis::SelfOrDescendantReverse,
            &["a1", "a", "b", "root"],
        ),
        (
            b,
            TraversingAxis::SelfSiblingOrAncestor,
            &["b", "a", "root"],
        ),
    ];
    for (ctx, axis, expected) in cases {
        block_on(ctx.axis(axis).command_all(&Hit)).unwrap();
        assert_eq!(take(&log), expected, "{axis:?}");
    }
}

#[test]
fn a_non_greedy_command_stops_at_the_first_context() {
    let (contexts, log) = recorded_tree(Setup::new());
    block_on(contexts[0].axis(TraversingAxis::Descendant).command(&Hit)).unwrap();
    assert_eq!(take(&log), ["a"]);
}

#[test]
fn nothing_on_the_axis_is_not_handled() {
    let (contexts, log) = recorded_tree(Setup::new());
    let leaf = &contexts[2];
    assert!(block_on(leaf.axis(TraversingAxis::Child).command(&Hit)).is_err());
    assert!(take(&log).is_empty());
}

/// The registered handlers are consulted once, after the contexts on the axis.
#[test]
fn the_registry_is_consulted_once() {
    let (contexts, log) = recorded_tree(Setup::new().handler::<Registered>());
    let before = REGISTERED.load(Ordering::SeqCst);
    block_on(
        contexts[0]
            .axis(TraversingAxis::Descendant)
            .command_all(&Hit),
    )
    .unwrap();
    assert_eq!(take(&log), ["a", "b", "a1"]);
    assert_eq!(REGISTERED.load(Ordering::SeqCst), before + 1);
    // A leaf with nothing on its child axis falls through to the registry.
    block_on(contexts[2].axis(TraversingAxis::Child).command(&Hit)).unwrap();
    assert!(take(&log).is_empty());
    assert_eq!(REGISTERED.load(Ordering::SeqCst), before + 2);
}

#[test]
fn greedy_resolution_collects_every_context_on_the_axis() {
    let root = new_context();
    let a = root.child();
    let b = root.child();
    root.store(0_i32);
    a.store(1_i32);
    b.store(2_i32);
    let all = block_on(root.axis(TraversingAxis::Descendant).resolve_all::<i32>()).unwrap();
    assert_eq!(all.iter().map(|v| **v).collect::<Vec<_>>(), [1, 2]);
    let all = block_on(root.axis(TraversingAxis::SelfOrChild).resolve_all::<i32>()).unwrap();
    assert_eq!(all.iter().map(|v| **v).collect::<Vec<_>>(), [0, 1, 2]);
}

#[test]
fn handle_axis() {
    let (contexts, log) = recorded_tree(Setup::new());
    let result = block_on(contexts[0].handle_axis(
        TraversingAxis::Child,
        &mut Callback::handles(&Hit),
        true,
    ));
    assert!(result.is_handled());
    assert_eq!(take(&log), ["a", "b"]);
}

/// The most recently added axis wins.
#[test]
fn a_later_axis_replaces_an_earlier_one() {
    let (contexts, log) = recorded_tree(Setup::new());
    let composer = contexts[0]
        .axis(TraversingAxis::Descendant)
        .axis(TraversingAxis::Itself);
    block_on(composer.command_all(&Hit)).unwrap();
    assert_eq!(take(&log), ["root"]);
}

// --- nested calls -------------------------------------------------------------------

struct Outer;

/// Handles `Outer` by sending a `Hit` through the composer it was given.
#[handles]
async fn forward(_: &Outer, composer: miruken::Composer) -> Result<(), miruken::Error> {
    composer.command_all(&Hit).await
}

/// Like semantics, the axis applies to the call made through the composer, not to
/// the nested calls its handlers make: those go to self and ancestors again.
#[test]
fn nested_calls_do_not_inherit_the_axis() {
    let (contexts, log) = recorded_tree(Setup::new());
    let (root, a1) = (&contexts[0], &contexts[2]);
    a1.add_handler(forward {});
    block_on(root.axis(TraversingAxis::Descendant).command(&Outer)).unwrap();
    // `forward` ran in a1 with root's composer, whose own axis is the default.
    assert_eq!(take(&log), ["root"]);
}
