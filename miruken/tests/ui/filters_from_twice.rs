use miruken::{handler, FilterSet};

#[derive(Default)]
struct H {
    a: FilterSet,
    b: FilterSet,
}

#[handler(filters_from = a, filters_from = b)]
impl H {}

fn main() {}
