use miruken::handler;

#[derive(Default)]
struct H;

#[handler]
impl H {
    #[init]
    fn init() {}
}

fn main() {}
