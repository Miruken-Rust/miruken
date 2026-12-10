use miruken::handler;

struct G<T>(T);

#[handler(no_constructor)]
impl<T> G<T> {}

fn main() {}
