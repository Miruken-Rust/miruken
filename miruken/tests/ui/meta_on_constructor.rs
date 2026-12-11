use miruken::handler;

struct Tagged;

#[handler]
impl Tagged {
    #[constructor]
    #[meta("tag")]
    fn new() -> Self {
        Tagged
    }
}

fn main() {}
