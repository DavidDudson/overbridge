//! A typed error, a compile-time check and test code that may do anything.

#[derive(Debug)]
pub enum ReadError {
    Empty,
}

pub fn read(path: &str) -> Result<String, ReadError> {
    const { assert!(size_of::<u8>() == 1) };
    if path.is_empty() {
        return Err(ReadError::Empty);
    }
    Ok(path.to_owned())
}

pub trait Port {
    fn probe(&self) -> impl Future<Output = Result<u8, ReadError>>;
}

#[allow(dead_code, reason = "not a panic-family lint")]
fn unused() {}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use anyhow::Context;

    fn check() -> Result<(), String> {
        assert_eq!(1, 1);
        Ok(())
    }

    #[test]
    fn it_works() {
        assert!(check().is_ok());
    }
}

#[test]
#[allow(clippy::unwrap_used, reason = "test")]
fn top_level_test() {
    assert_eq!(1, 1);
}

#[cfg(test)]
fn helper() -> Result<(), String> {
    assert!(true);
    Ok(())
}

#[cfg(test)]
use anyhow::Context as _;

const _: () = assert!(size_of::<u8>() == 1);
