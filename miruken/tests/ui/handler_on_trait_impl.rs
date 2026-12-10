use miruken::handler;

trait Speak {}
struct H;

#[handler]
impl Speak for H {}

fn main() {}
