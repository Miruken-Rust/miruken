use miruken::{handler, Instance};

struct H;

#[handler(no_constructor)]
impl H {
    #[provides(any)]
    fn make(&self) -> Instance {
        unimplemented!()
    }
}

fn main() {}
