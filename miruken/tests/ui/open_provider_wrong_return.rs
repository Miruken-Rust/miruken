use miruken::{handler, Key};

struct H;

#[handler(no_constructor)]
impl H {
    #[provides(any)]
    fn make(&self, _key: &Key) -> u32 {
        1
    }
}

fn main() {}
