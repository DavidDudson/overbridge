use serde::de::DeserializeOwned;
use thiserror::Error;

use crate::key::ViewKey;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum FetchError {
    /// Not running, socket closed or timed out.
    #[error("Server unavailable: {0}. Check that the server is running")]
    Unavailable(String),
    /// Connected and asked, but no answer within the limit.
    #[error("Server is slow: no answer to {0} yet")]
    Slow(String),
    /// The server answered with more than the client reads.
    #[error("Reply refused: {path} is over the {mib} MiB limit")]
    TooLarge { path: String, mib: u64 },
    /// A status other than 200; `message` is its `error` text.
    #[error("Server answered {status}: {message}")]
    Status {
        status: u16,
        /// The body's `error` field, or the body.
        message: String,
    },
}

#[derive(Debug, Error)]
pub enum LoadError {
    #[error(transparent)]
    Fetch(#[from] FetchError),
    #[error("Could not read {path}: unexpected response shape: {source}")]
    Model {
        path: String,
        source: serde_json::Error,
    },
}

/// Returns the body of a 200 for `GET <path>`.
pub trait Fetch {
    /// # Errors
    /// [`FetchError`] when the server is down or the status is not 200.
    fn get(&self, path: &str) -> Result<String, FetchError>;
}

/// # Errors
/// [`LoadError::Fetch`] when the transport fails, [`LoadError::Model`] when the body is not a `Model`.
pub fn load<Model: DeserializeOwned>(fetch: &dyn Fetch, key: &ViewKey) -> Result<Model, LoadError> {
    let path = key.path();
    let body = fetch.get(&path)?;

    serde_json::from_str(&body).map_err(|source| LoadError::Model { path, source })
}

#[cfg(test)]
mod tests {
    use ob_proto::gui::Requests;
    use pretty_assertions::assert_eq;

    use super::*;

    struct Canned(Result<String, FetchError>);

    impl Fetch for Canned {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            self.0.clone()
        }
    }

    #[test]
    fn a_body_loads_as_its_model_and_a_server_error_stays_a_fetch_error() {
        let ok = Canned(Ok(r#"{"rows":[]}"#.to_owned()));
        let loaded: Requests = load(&ok, &ViewKey::Requests).expect("loads");
        assert_eq!(loaded.rows.len(), 0);

        let down = Canned(Err(FetchError::Status {
            status: 404,
            message: "no view".to_owned(),
        }));
        let err = load::<Requests>(&down, &ViewKey::Requests).expect_err("fails");
        assert_eq!(err.to_string(), "Server answered 404: no view");
    }

    #[test]
    fn a_body_of_the_wrong_shape_names_the_path() {
        let wrong = Canned(Ok(r#"{"rows":3}"#.to_owned()));
        let err = load::<Requests>(&wrong, &ViewKey::Requests).expect_err("fails");
        assert!(
            err.to_string()
                .starts_with("Could not read /view/requests: unexpected response shape")
        );
    }
}
