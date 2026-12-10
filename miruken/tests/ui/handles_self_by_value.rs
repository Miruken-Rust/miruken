use miruken::handler;

struct Cmd;

#[derive(Default)]
struct H;

#[handler]
impl H {
    #[handles]
    fn run(self, _cmd: &Cmd) {}
}

fn main() {}
