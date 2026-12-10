use miruken::handler;

struct Cmd;

#[derive(Default)]
struct H;

#[handler]
impl H {
    #[handles]
    #[provides]
    fn both(&self, _cmd: &Cmd) -> u32 {
        1
    }
}

fn main() {}
