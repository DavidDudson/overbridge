//! Every agent starts through `ob agent-exec`, which holds its workspace's lock while the agent runs.

#[must_use]
pub fn locked(program: &[String], ws: &str, cmd: &[String]) -> Vec<String> {
    let mut argv = program.to_vec();
    argv.extend(["agent-exec", ws, "--"].map(str::to_owned));
    argv.extend(cmd.iter().cloned());
    argv
}
