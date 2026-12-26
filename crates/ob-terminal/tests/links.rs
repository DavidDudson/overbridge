use ob_terminal::{Screen, ScreenConfig, ScrollBy};
use pretty_assertions::assert_eq;

/// Row, first column, end column and URL of every link the viewport shows.
fn links(screen: &Screen) -> Vec<(usize, usize, usize, String)> {
    screen
        .snapshot()
        .links
        .iter()
        .map(|link| {
            let url = link.url.to_string();
            (link.row, link.start_column, link.end_column, url)
        })
        .collect()
}

fn fed(columns: usize, rows: usize, output: &str) -> Screen {
    let mut screen = Screen::new(columns, rows, ScreenConfig::default());
    screen.feed(output.as_bytes());
    screen
}

fn link(row: usize, start: usize, end: usize, url: &str) -> (usize, usize, usize, String) {
    (row, start, end, url.to_owned())
}

#[test]
fn written_urls_and_web_hyperlinks_are_links() {
    let cases = [
        (
            "see https://a.io/x.",
            vec![link(0, 4, 18, "https://a.io/x")],
        ),
        (
            "(http://a.io/w_(b))",
            vec![link(0, 1, 18, "http://a.io/w_(b)")],
        ),
        ("│HTTPS://a.io│", vec![link(0, 1, 13, "HTTPS://a.io")]),
        ("漢 https://a.io", vec![link(0, 3, 15, "https://a.io")]),
        (
            "go \x1b]8;;https://a.io/pr/1\x1b\\#1\x1b]8;;\x1b\\ now",
            vec![link(0, 3, 5, "https://a.io/pr/1")],
        ),
        ("\x1b]8;;file:///etc/passwd\x1b\\x\x1b]8;;\x1b\\", vec![]),
        ("https:// file:///tmp a.io", vec![]),
        ("https://a.io/x]))", vec![link(0, 0, 14, "https://a.io/x")]),
        (
            "https://a.io/cafe\u{301} x",
            vec![link(0, 0, 17, "https://a.io/cafe\u{301}")],
        ),
    ];

    for (output, expected) in cases {
        assert_eq!(links(&fed(40, 2, output)), expected, "{output:?}");
    }
}

#[test]
fn a_wrapped_url_is_one_link_even_when_it_begins_above_the_viewport() {
    let url = "https://a.io/abcdefghij";
    let mut screen = fed(10, 3, url);

    assert_eq!(
        links(&screen),
        [link(0, 0, 10, url), link(1, 0, 10, url), link(2, 0, 3, url)]
    );

    screen.feed(b"\r\n\r\n");
    assert_eq!(links(&screen), [link(0, 0, 3, url)]);

    screen.scroll(ScrollBy::Lines(1));
    assert_eq!(links(&screen), [link(0, 0, 10, url), link(1, 0, 3, url)]);
}
