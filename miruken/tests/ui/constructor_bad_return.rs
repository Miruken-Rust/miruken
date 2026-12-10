use miruken::handler;

struct H;

#[handler]
impl H {
    #[constructor]
    fn new() {}
}

fn main() {}
