use miruken::handler;

#[derive(Default)]
struct H;

#[handler]
impl H {
    #[handles]
    fn on(&self) {}
}

fn main() {}
