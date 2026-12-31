/// One line has changed words.
pub const DIFF_PATCH: &str = "diff --git a/src/planner/retry.rs b/src/planner/retry.rs
--- a/src/planner/retry.rs
+++ b/src/planner/retry.rs
@@ -18,6 +18,8 @@ async fn fetch_with_retry(url: &Url) -> Result<Response> {
 for attempt in 0..MAX_RETRIES {
     let reply = fetch(url).await?;
-    sleep(Duration::ZERO).await;
+    let wait = retry_after(&reply).unwrap_or_else(|| backoff(attempt));
+    sleep(wait.min(MAX_WAIT)).await;
+    jitter().await;
 }
 // Every attempt was rate limited.
 Err(Error::RateLimited)
";

/// Where `DIFF_PATCH`'s hunk starts in the new file.
const PATCHED_AT: usize = 18;
/// Under the size the diff pane still parses whole.
const SOURCE_BYTES: usize = 60_000;

/// The new side of the file `DIFF_PATCH` changes, with the patch's lines where its hunk header says.
pub(crate) fn patched_source() -> Vec<String> {
    let filler = |no: usize| {
        format!("fn step_{no}(wait: u64) -> u64 {{ wait.saturating_mul({no}) }} // pad")
    };
    let patched = DIFF_PATCH
        .lines()
        .skip_while(|line| !line.starts_with("@@"))
        .skip(1)
        .filter_map(|line| line.strip_prefix([' ', '+']))
        .map(str::to_owned);
    let head = (1..PATCHED_AT).map(filler).chain(patched);
    let mut size = 0_usize;

    head.chain((PATCHED_AT..SOURCE_BYTES).map(filler))
        .take_while(|line| {
            size = size.saturating_add(line.len()).saturating_add(1);
            size <= SOURCE_BYTES
        })
        .collect()
}

/// One method changes a line; the others and the second `impl` do not.
/// A change of a log line, judged routine, and one of the wait, judged to matter.
pub(crate) const MATTERS_PATCH: &str = "diff --git a/src/planner/retry.rs b/src/planner/retry.rs\n--- a/src/planner/retry.rs\n+++ b/src/planner/retry.rs\n@@ -8,3 +8,3 @@ fn log_attempt(attempt: u32) {\n     let left = MAX_ATTEMPTS - attempt;\n-    log::debug!(\"attempt {attempt}\");\n+    log::debug!(\"attempt {attempt}, {left} left\");\n }\n@@ -20,3 +20,3 @@ fn wait_for(attempt: u32, response: &Response) -> Duration {\n     let cap = Duration::from_secs(30);\n-    backoff(attempt)\n+    response.retry_after().unwrap_or_else(|| backoff(attempt)).min(cap)\n }\n";

pub(crate) const SIGNATURES_PATCH: &str = "diff --git a/src/planner/retry.rs b/src/planner/retry.rs
--- a/src/planner/retry.rs
+++ b/src/planner/retry.rs
@@ -12,3 +12,3 @@ impl Planner {
     fn retry_after(&self, reply: &Response) -> Duration {
-        parse_seconds(reply.header(\"retry-after\"))
+        parse_seconds(reply.header(\"retry-after\")).min(MAX_WAIT)
     }
";

pub(crate) const SIGNATURES_SOURCE: &str = "use std::time::Duration;

impl Planner {
    fn backoff(&self, attempt: u32) -> Duration {
        BASE.saturating_mul(attempt)
    }

    fn jitter(&self, wait: Duration) -> Duration {
        wait + Duration::from_millis(self.seed % 100)
    }

    fn retry_after(&self, reply: &Response) -> Duration {
        parse_seconds(reply.header(\"retry-after\")).min(MAX_WAIT)
    }

    fn is_rate_limited(&self, reply: &Response) -> bool {
        reply.status() == 429
    }
}

impl Metrics {
    fn record(&mut self, wait: Duration) {
        self.waits.push(wait);
    }

    fn total(&self) -> Duration {
        self.waits.iter().sum()
    }
}
";

pub const TERMINAL_OUTPUT: &[u8] = b"\x1b[1;32m>\x1b[0m cargo test -p planner\r\n\
   \x1b[1;32mCompiling\x1b[0m planner v0.4.1\r\n\
    \x1b[1;32mFinished\x1b[0m test profile in 3.82s\r\n\
running 3 tests\r\n\
test retry::honours_retry_after ... \x1b[32mok\x1b[0m\r\n\
test retry::caps_the_wait ... \x1b[32mok\x1b[0m\r\n\
test retry::adds_jitter ... \x1b[31mFAILED\x1b[0m\r\n\
\r\n\
\x1b[1;32m>\x1b[0m ";
