use miruken::handler;

struct H;

#[handler(no_constructor)]
impl H {
    #[constructor]
    fn new() -> Self {
        H
    }
}

fn main() {}
