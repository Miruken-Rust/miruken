use miruken::handles;

struct Cmd;
struct H;

impl H {
    #[handles]
    fn on(&self, _cmd: &Cmd) {}
}

fn main() {}
