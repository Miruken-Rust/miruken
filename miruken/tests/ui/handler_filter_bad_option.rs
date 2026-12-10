use miruken::handler;

struct Log;
struct H;

#[handler(no_constructor, filter(Log, bogus))]
impl H {}

fn main() {}
