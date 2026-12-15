use miruken::handler;

#[derive(Default)]
struct H {
    a: u32,
}

#[handler(filters_from = a)]
impl H {}

fn main() {}
