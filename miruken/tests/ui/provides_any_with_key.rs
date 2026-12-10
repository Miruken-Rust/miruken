use miruken::handler;

#[derive(Default)]
struct H;

#[handler]
impl H {
    #[provides(any, key = "x")]
    fn make(&self) -> u32 {
        1
    }
}

fn main() {}
