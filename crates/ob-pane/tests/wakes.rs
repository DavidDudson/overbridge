//! The wake source: wakes that pile up before the loop reads them make one tick.

#[cfg(test)]
mod cases {
    use ob_pane::wakes;

    #[test]
    fn wakes_before_a_read_make_one() {
        let (waker, source) = wakes().unwrap();
        let other = waker.clone();

        waker.wake();
        waker.wake();
        other.wake();

        assert!(source.take());
        assert!(!source.take());
    }

    #[test]
    fn no_wake_is_none() {
        let (_waker, source) = wakes().unwrap();

        assert!(!source.take());
    }

    #[test]
    fn a_full_buffer_never_blocks_the_waker() {
        let (waker, source) = wakes().unwrap();

        for _ in 0..400_000 {
            waker.wake();
        }

        assert!(source.take());
        assert!(!source.take());
    }
}
