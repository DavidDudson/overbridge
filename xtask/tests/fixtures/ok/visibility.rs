pub(crate) fn narrow() {}

fn private() {}

struct Hidden;

#[cfg(test)]
pub fn only_in_tests() {}

#[cfg(test)]
pub mod tests {
    pub fn helper() {}
}
