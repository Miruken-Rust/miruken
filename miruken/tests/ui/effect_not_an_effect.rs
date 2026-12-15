use miruken::effect::ensure;

struct NotAnEffect;

fn main() {
    let _ = ensure(NotAnEffect);
}
