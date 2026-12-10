use miruken::handler;

struct H;

#[handler]
impl H {
    #[constructor]
    fn new() -> Self {
        H
    }

    #[constructor]
    fn other() -> Self {
        H
    }
}

fn main() {}
