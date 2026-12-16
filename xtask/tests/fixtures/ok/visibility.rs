pub(crate) fn narrow() {}

fn private() {}

struct Hidden;

#[cfg(test)]
pub mod tests {
    pub fn helper() {}
}
