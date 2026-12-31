fn other() {
    Command::new("jj");
    // arch-allow(git-spawn): the fixture's written exception
    Command::new("git");
}

#[cfg(test)]
mod tests {
    fn repo() {
        Command::new("git");
    }
}
