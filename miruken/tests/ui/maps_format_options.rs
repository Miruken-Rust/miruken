use miruken::handler;

struct Data;

#[derive(Default)]
struct Mapper;

#[handler]
impl Mapper {
    // `key` is not a `#[maps]` option: formats are `to` / `from`.
    #[maps(key = "application/json")]
    fn keyed(_data: &Data) -> String {
        String::new()
    }

    #[maps(to = "/ /")]
    fn empty(_data: &Data) -> String {
        String::new()
    }

    #[maps(to = "a", from = "b")]
    fn both(_data: &Data) -> String {
        String::new()
    }
}

fn main() {}
