use miruken::handler;

struct H;

#[handler(no_constructor)]
impl H {
    #[init]
    fn init(&self) {}
}

fn main() {}
