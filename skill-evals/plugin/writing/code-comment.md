Write the comment, if any is needed, above this Rust line:

`thread::sleep(Duration::from_millis(50)); // the child has not opened its socket yet`

The 50 ms was chosen because the slowest CI host took 30 ms to open it.
