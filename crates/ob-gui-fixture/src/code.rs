//! What the gallery's code panes draw: a patch and the bytes a shell wrote.

/// A patch with added, removed and unchanged lines, and one line whose words changed.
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

/// A test run as a terminal receives it, colour codes included.
pub const TERMINAL_OUTPUT: &[u8] = b"\x1b[1;32m>\x1b[0m cargo test -p planner\r\n\
   \x1b[1;32mCompiling\x1b[0m planner v0.4.1\r\n\
    \x1b[1;32mFinished\x1b[0m test profile in 3.82s\r\n\
running 3 tests\r\n\
test retry::honours_retry_after ... \x1b[32mok\x1b[0m\r\n\
test retry::caps_the_wait ... \x1b[32mok\x1b[0m\r\n\
test retry::adds_jitter ... \x1b[31mFAILED\x1b[0m\r\n\
\r\n\
\x1b[1;32m>\x1b[0m ";
