use miruken::handler;

#[derive(Default)]
struct H;

#[handler(bogus)]
impl H {}

fn main() {}
