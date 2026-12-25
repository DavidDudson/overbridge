#[cfg(test)]
use std::path::Path;

pub(crate) use ob_perf::{Views, Window};

/// # Errors
///
/// The file cannot be read or parsed.
#[cfg(test)]
pub(crate) fn load(file: &Path) -> Result<Views, String> {
    let text = std::fs::read_to_string(file).map_err(|err| err.to_string())?;

    Views::parse(&text).map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests;
