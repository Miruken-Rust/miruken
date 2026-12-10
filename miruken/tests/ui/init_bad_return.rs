use miruken::handler;

#[derive(Default)]
struct H;

#[handler]
impl H {
    #[init]
    fn init(&self) -> u32 {
        1
    }
}

fn main() {}
