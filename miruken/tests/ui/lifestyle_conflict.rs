use miruken::handler;

#[derive(Default)]
struct Both;

#[handler(scoped, rooted)]
impl Both {}

struct Provider;

#[handler(no_constructor)]
impl Provider {
    #[provides(single, rooted)]
    fn value(&self) -> u32 {
        1
    }
}

#[derive(Default)]
struct Custom;

#[handler(single, lifestyle = Custom)]
impl Custom {}

struct CustomProvider;

#[handler(no_constructor)]
impl CustomProvider {
    #[provides(lifestyle = Custom, scoped)]
    fn value(&self) -> u32 {
        1
    }
}

fn main() {}
