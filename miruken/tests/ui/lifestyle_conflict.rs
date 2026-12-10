use miruken::handler;

#[derive(Default)]
struct Both;

#[handler(scoped, rooted)]
impl Both {}

struct Provider;

#[handler(no_constructor)]
impl Provider {
    #[provides(single, rooted)]
    fn value(&self) -> u32 {
        1
    }
}

fn main() {}
