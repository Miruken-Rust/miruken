use miruken::handler;

struct H;

#[handler]
impl H {
    #[constructor]
    fn new(&self) -> Self {
        H
    }
}

fn main() {}
