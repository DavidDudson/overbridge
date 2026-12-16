use crate::b::Thing;

pub fn run(_: Thing) -> u8 {
    crate::a::helper()
}

fn helper() -> u8 {
    1
}
