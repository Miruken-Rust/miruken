#[derive(Clone, Default, miruken::Options)]
struct Settings {
    #[options(deep)]
    name: Option<String>,
}

fn main() {}
