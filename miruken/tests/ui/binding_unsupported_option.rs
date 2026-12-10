use miruken::handler;

struct Cmd;
struct H;

#[handler(no_constructor)]
impl H {
    #[handles(bogus)]
    fn on(&self, _cmd: &Cmd) {}
}

fn main() {}
