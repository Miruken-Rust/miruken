use miruken::handler;

#[derive(Default)]
struct H;

#[handler]
impl H {
    #[provides]
    fn make(&self) {}
}

fn main() {}
