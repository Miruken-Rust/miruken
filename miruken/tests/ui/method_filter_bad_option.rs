use miruken::handler;

struct Log;
struct Cmd;
struct H;

#[handler(no_constructor)]
impl H {
    #[handles]
    #[filter(Log, bogus)]
    fn on(&self, _cmd: &Cmd) {}
}

fn main() {}
