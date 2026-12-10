use miruken::handler;

struct Cmd;

#[derive(Default)]
struct H;

#[handler]
impl H {
    #[handles]
    fn on(&self, _cmd: Cmd) {}
}

fn main() {}
