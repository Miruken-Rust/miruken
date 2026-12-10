use miruken::handler;

struct Log;
struct H;

#[handler(no_constructor, filter(bogus = Log))]
impl H {}

fn main() {}
