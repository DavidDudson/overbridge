//! Differential run: reads recorder JSONL on stdin (`bun tools/shellview-corpus.ts --count N`), replays each case here and reports
//! every record that differs. Exits non-zero on a mismatch. `just rust-shellview-diff` wires the pipe.
#![allow(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a command-line example"
)]

use std::io::BufRead as _;
use std::process::ExitCode;

use ob_shellview::corpus::replay;
use serde_json::Value;

fn main() -> ExitCode {
    let (mut total, mut bad) = (0_u64, 0_u64);

    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else {
            eprintln!("could not read stdin");

            return ExitCode::FAILURE;
        };

        if line.is_empty() {
            continue;
        }

        let Ok(expected) = serde_json::from_str::<Value>(&line) else {
            eprintln!("unreadable line: {line}");

            return ExitCode::FAILURE;
        };

        total += 1;

        let got = replay(&expected);

        if got == expected {
            continue;
        }

        bad += 1;

        if bad <= 10 {
            let keys = expected
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(key, value)| got.get(key.as_str()) != Some(*value));

            println!(
                "MISMATCH input: {}",
                expected
                    .get("cmd")
                    .or_else(|| expected.get("err"))
                    .or_else(|| expected.get("resp"))
                    .unwrap_or(&Value::Null)
            );

            for (key, value) in keys {
                println!(
                    "  {key}: ts={value} rust={}",
                    got.get(key.as_str()).unwrap_or(&Value::Null)
                );
            }
        }
    }

    println!("{total} cases, {bad} mismatches");

    if total > 0 && bad == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
