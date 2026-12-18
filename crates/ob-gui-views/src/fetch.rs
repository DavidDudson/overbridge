//! Reading one view: the injected transport and the typed load over it.

use serde::de::DeserializeOwned;
use thiserror::Error;

use crate::key::ViewKey;

/// Why the transport gave no body.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum FetchError {
    /// The server did not answer (not running, socket closed, timed out).
    #[error("server unavailable: {0}")]
    Unavailable(String),
    /// The server answered with a status other than 200; `message` is its `error` text.
    #[error("server answered {status}: {message}")]
    Status {
        /// HTTP status.
        status: u16,
        /// The `error` field of the body, or the body.
        message: String,
    },
}

/// Why a view did not load.
#[derive(Debug, Error)]
pub enum LoadError {
    /// The transport failed.
    #[error(transparent)]
    Fetch(#[from] FetchError),
    /// The body is not the model of the view.
    #[error("{path} is not the expected model: {source}")]
    Model {
        /// The path read.
        path: String,
        /// What the parser said.
        source: serde_json::Error,
    },
}

/// A transport for `GET <path>`, returning the body of a 200. The shell implements it over the daemon socket; tests
/// implement it over a table.
pub trait Fetch {
    /// Reads `path`.
    ///
    /// # Errors
    /// [`FetchError`] when the server is down or answers with a status other than 200.
    fn get(&self, path: &str) -> Result<String, FetchError>;
}

/// Reads the model of `key`.
///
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
        assert_eq!(err.to_string(), "server answered 404: no view");
    }

    #[test]
    fn a_body_of_the_wrong_shape_names_the_path() {
        let wrong = Canned(Ok(r#"{"rows":3}"#.to_owned()));
        let err = load::<Requests>(&wrong, &ViewKey::Requests).expect_err("fails");
        assert!(
            err.to_string()
                .starts_with("/view/requests is not the expected model")
        );
    }
}
