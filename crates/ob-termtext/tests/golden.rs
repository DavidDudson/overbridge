//! The text primitives against what `src/term.ts` printed (`tests/golden/text.json`, recorded from it before the TypeScript was deleted).

#[cfg(test)]
mod cases {
    use ob_termtext::{
        Color, bold, cell, colorize, dim, fit, fit_tail, flat_line, inverse, is_unsafe_code,
        plural, strip_control, text_width,
    };
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    fn golden() -> Value {
        serde_json::from_str(include_str!("golden/text.json")).expect("golden json")
    }

    fn text(value: &Value) -> &str {
        value.as_str().expect("string")
    }

    fn number(value: &Value) -> usize {
        usize::try_from(value.as_u64().expect("number")).expect("fits")
    }

    fn cases(name: &str) -> Vec<Value> {
        golden()[name].as_array().expect("cases").clone()
    }

    #[test]
    fn widths_match() {
        for case in cases("widths") {
            assert_eq!(
                text_width(text(&case["text"])),
                number(&case["out"]),
                "{case}"
            );
        }
    }

    #[test]
    fn fitting_matches() {
        let all = cases("fits");
        assert!(all.len() >= 150, "the golden covers the grid");

        for case in all {
            let (word, width) = (text(&case["text"]), number(&case["width"]));

            assert_eq!(fit(word, width), text(&case["fit"]), "fit {case}");
            assert_eq!(fit_tail(word, width), text(&case["tail"]), "tail {case}");
            assert_eq!(cell(word, width), text(&case["cell"]), "cell {case}");
        }
    }

    #[test]
    fn stripping_matches() {
        for case in cases("strips") {
            let word = text(&case["text"]);
            let unsafe_flags: Vec<bool> = word.chars().map(is_unsafe_code).collect();
            let expected: Vec<bool> = case["unsafe"]
                .as_array()
                .expect("flags")
                .iter()
                .map(|flag| flag.as_bool().expect("flag"))
                .collect();

            assert_eq!(strip_control(word), text(&case["strip"]), "strip {case}");
            assert_eq!(flat_line(word), text(&case["flat"]), "flat {case}");
            assert_eq!(unsafe_flags, expected, "unsafe {case}");
        }

        for case in cases("flats") {
            assert_eq!(
                flat_line(text(&case["text"])),
                text(&case["flat"]),
                "{case}"
            );
        }
    }

    #[test]
    fn colours_and_plurals_match() {
        for case in cases("colors") {
            let color = Color::from_name(text(&case["name"])).expect("a colour");

            assert_eq!(color.code(), text(&case["code"]));
            assert_eq!(colorize("hi", color), text(&case["painted"]));
        }

        let golden = golden();
        assert_eq!(inverse("s"), text(&golden["styles"]["inverse"]));
        assert_eq!(dim("s"), text(&golden["styles"]["dim"]));
        assert_eq!(bold("s"), text(&golden["styles"]["bold"]));
        assert!(Color::from_name("pink").is_none());

        for case in cases("plurals") {
            assert_eq!(plural(number(&case["count"]), "check"), text(&case["out"]));
        }
    }
}
