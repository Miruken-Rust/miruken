use miruken::handler;

struct Cmd;

#[derive(Default)]
struct H;

#[handler]
impl H {
    #[handles]
    fn run(&mut self, _cmd: &Cmd) {}
}

fn main() {}
