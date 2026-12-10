use miruken::handler;

#[derive(Default)]
struct H;

#[handler]
impl H {
    #[skip_filters]
    fn helper(&self) {}
}

fn main() {}
