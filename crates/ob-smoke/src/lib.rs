//! Proves the workspace dependency set resolves, compiles and links.
//! Delete this crate once real crates exercise the dependencies.

#[cfg(test)]
mod tests {
    use anyhow::Context as _;
    use clap::Parser;
    use pretty_assertions::assert_eq;
    use proptest::prelude::*;
    use rstest::rstest;
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Serialize, Deserialize, PartialEq)]
    struct Item {
        name: String,
        #[serde(rename = "n")]
        count: u32,
    }

    #[derive(Debug, thiserror::Error)]
    enum SmokeError {
        #[error("bad value: {0}")]
        Bad(u32),
    }

    #[derive(Debug, Parser)]
    struct Cli {
        #[arg(long)]
        count: u32,
    }

    #[test]
    fn serde_json_round_trips() -> anyhow::Result<()> {
        let item = Item {
            name: "a".into(),
            count: 1,
        };
        let json = serde_json::to_string(&item).context("serialize")?;
        assert_eq!(json, r#"{"name":"a","n":1}"#);
        assert_eq!(serde_json::from_str::<Item>(&json)?, item);
        Ok(())
    }

    #[test]
    fn clap_parses_args() -> anyhow::Result<()> {
        let cli = Cli::try_parse_from(["x", "--count", "3"])?;
        assert_eq!(cli.count, 3);
        Ok(())
    }

    #[rstest]
    #[case(1, "bad value: 1")]
    #[case(7, "bad value: 7")]
    fn thiserror_displays(#[case] value: u32, #[case] msg: &str) {
        assert_eq!(SmokeError::Bad(value).to_string(), msg);
    }

    #[tokio::test]
    async fn tokio_runs_a_process() -> anyhow::Result<()> {
        let out = tokio::process::Command::new("echo")
            .arg("hi")
            .output()
            .await?;
        assert_eq!(String::from_utf8(out.stdout)?, "hi\n");
        Ok(())
    }

    #[test]
    fn tracing_subscriber_builds() {
        let sub = tracing_subscriber::fmt()
            .json()
            .with_env_filter(tracing_subscriber::EnvFilter::new("info"))
            .with_writer(std::io::sink)
            .finish();
        tracing::subscriber::with_default(sub, || tracing::info!(k = 1, "smoke"));
    }

    #[test]
    fn tempfile_and_assert_cmd_work() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        assert_cmd::Command::new("echo")
            .arg(dir.path())
            .assert()
            .success()
            .stdout(predicates::str::contains("/"));
        Ok(())
    }

    proptest! {
        #[test]
        fn json_u32_round_trips(value in any::<u32>()) {
            let json = serde_json::to_string(&value).unwrap();
            prop_assert_eq!(serde_json::from_str::<u32>(&json).unwrap(), value);
        }
    }
}
