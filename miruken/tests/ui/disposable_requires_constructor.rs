use miruken::{handler, Disposable};

struct Pool;

#[handler(scoped, no_constructor, disposable)]
impl Pool {}

impl Disposable for Pool {
    fn dispose(&self) {}
}

fn main() {}
