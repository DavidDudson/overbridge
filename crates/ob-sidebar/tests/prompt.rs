//! The prompt editing against what the TypeScript did to a chunk of input (`tests/golden/prompt.json`, made by `tests/golden/record-prompt.ts`).

#[cfg(test)]
mod cases {
    use ob_sidebar::{Input, Prompt, PromptStep, prompt_chunk};
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    fn want(step: &Value) -> PromptStep {
        let prompt = || serde_json::from_value::<Prompt>(step["prompt"].clone()).expect("prompt");

        match step["kind"].as_str().expect("kind") {
            "cancel" => PromptStep::Cancel,
            "submit" => PromptStep::Submit(prompt()),
            _ => PromptStep::Edit(prompt()),
        }
    }

    #[test]
    fn a_chunk_edits_submits_or_cancels_the_prompt_as_the_ts_did() {
        let golden: Value =
            serde_json::from_str(include_str!("golden/prompt.json")).expect("golden json");

        for case in golden["cases"].as_array().expect("cases") {
            let prompt: Prompt = serde_json::from_value(case["prompt"].clone()).expect("prompt");
            let inputs: Vec<Input> =
                serde_json::from_value(case["inputs"].clone()).expect("inputs");

            assert_eq!(
                prompt_chunk(&prompt, &inputs),
                want(&case["step"]),
                "case {case}"
            );
        }
    }
}
