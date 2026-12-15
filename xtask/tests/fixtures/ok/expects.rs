#[expect(dead_code, reason = "kept for the next layer")]
fn one() {}

#[expect(unused, reason = "same")]
fn two() {}

// arch-allow(bare-primitive): free text
pub fn three() {}
