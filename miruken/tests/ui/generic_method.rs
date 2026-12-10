use miruken::handler;

struct Cmd;

#[derive(Default)]
struct H;

#[handler]
impl H {
    #[handles]
    fn on<T>(&self, _cmd: &Cmd, _t: T) {}
}

fn main() {}
