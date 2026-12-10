use miruken::handler;

struct H;

#[handler]
impl H {
    #[constructor]
    fn new() -> u32 {
        1
    }
}

struct J;

#[handler]
impl J {
    #[constructor]
    fn new() -> Result<u32, std::io::Error> {
        Ok(1)
    }
}

fn main() {}
