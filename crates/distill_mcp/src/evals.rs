//! Checks that the modelling evals in `skill/evals/` stay runnable as the server changes. Each
//! eval must be allowed to use every tool that looks at or measures the model, and its case and
//! its grader must expect the same outcome.

use std::{
    fs,
    path::{Path, PathBuf},
};

use distill_protocol::CommandKind;

use crate::tools;

/// The folder of each eval.
fn evals() -> Vec<PathBuf> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("skill/evals");
    let mut evals: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect();
    evals.sort();
    assert!(!evals.is_empty());
    evals
}

/// The tools that an eval's settings allow, read from its `allowed_tools: [a, b]` line.
fn allowed_tools(eval: &Path) -> Vec<String> {
    let prompt = fs::read_to_string(eval.join("prompt.md")).unwrap();
    let line = prompt
        .lines()
        .find_map(|line| line.strip_prefix("allowed_tools:"))
        .expect("an eval lists the tools it allows");
    line.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split(',')
        .map(|tool| tool.trim().to_string())
        .collect()
}

/// Each eval chooses which commands it allows, but it always needs the tools that look at the
/// model and measure it.
#[test]
fn every_eval_allows_every_tool_that_is_not_a_command() {
    let needed: Vec<String> = tools::list()
        .into_iter()
        .map(|tool| tool.name.to_string())
        .filter(|name| name.parse::<CommandKind>().is_err())
        .collect();
    for eval in evals() {
        let allowed = allowed_tools(&eval);
        for tool in &needed {
            assert!(
                allowed.contains(&format!("mcp__distill__{tool}")),
                "{} does not allow the tool {tool}",
                eval.display()
            );
        }
    }
}

/// The text after `expected_outcome: |` in a case, joined into one paragraph.
fn case_outcome(eval: &Path) -> String {
    let case = fs::read_to_string(eval.join("case.yaml")).unwrap();
    let (_, outcome) = case
        .split_once("expected_outcome: |")
        .expect("a case says what it expects");
    outcome.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The grader's description of the result, without its front matter.
fn grader_outcome(eval: &Path) -> String {
    let grader = fs::read_to_string(eval.join("graders/01-expected-output.md")).unwrap();
    let body = grader
        .splitn(3, "---")
        .nth(2)
        .expect("a grader has front matter");
    let body = body
        .trim()
        .trim_start_matches("The result matches this description:");
    body.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn each_evals_case_and_grader_expect_the_same() {
    for eval in evals() {
        assert_eq!(
            case_outcome(&eval),
            grader_outcome(&eval),
            "{}: case.yaml and its grader differ",
            eval.display()
        );
    }
}
