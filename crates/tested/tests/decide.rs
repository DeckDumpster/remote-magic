//! The decision, against made-up GitHub answers.

use play_tested::{Decision, Push, decide};
use serde_json::{Value, json};

const COMMIT: &str = "repos/o/r/commits/merge";
const PULLS: &str = "repos/o/r/commits/merge/pulls";
const RUNS: &str =
    "repos/o/r/actions/runs?head_sha=head&event=pull_request&status=success&per_page=100";
const ARTIFACTS: &str = "repos/o/r/actions/runs/7/artifacts?name=tested-tree-abc";

fn pull() -> Value {
    json!({"number": 99, "merged_at": "2027-01-02T00:00:00Z",
           "base": {"ref": "main"}, "head": {"sha": "head"}})
}

fn run() -> Value {
    json!({"id": 7, "path": ".github/workflows/ci.yml", "event": "pull_request",
           "conclusion": "success", "head_sha": "head"})
}

/// GitHub after a merge whose tree run 7 tested, with the answer to one path replaced.
fn ask(event: &str, changed: Option<(&str, Result<Value, String>)>) -> Decision {
    let push = Push {
        event,
        repository: "o/r",
        sha: "merge",
    };
    decide(&push, |path| {
        if let Some((at, answer)) = &changed
            && *at == path
        {
            return answer.clone();
        }
        Ok(match path {
            COMMIT => json!({"commit": {"tree": {"sha": "abc"}}}),
            PULLS => json!([pull()]),
            RUNS => json!({"workflow_runs": [run()]}),
            ARTIFACTS => json!({"artifacts": [{"name": "tested-tree-abc"}]}),
            _ => return Err(format!("404 {path}")),
        })
    })
}

#[test]
fn a_tree_its_pull_request_tested_is_skipped_and_the_run_named() {
    let decision = ask("push", None);
    assert!(decision.skip, "{}", decision.why);
    assert!(
        decision
            .why
            .contains("https://github.com/o/r/actions/runs/7")
    );
}

#[test]
fn a_run_started_by_hand_runs_the_suite() {
    assert!(!ask("workflow_dispatch", None).skip);
}

#[test]
fn any_doubt_runs_the_suite() {
    let with = |mut value: Value, key: &str, changed: Value| {
        value[key] = changed;
        value
    };
    let runs = |key, changed| json!({"workflow_runs": [with(run(), key, changed)]});
    let mut doubts = vec![
        ("no pull request", PULLS, json!([])),
        ("two pull requests", PULLS, json!([pull(), pull()])),
        (
            "not merged",
            PULLS,
            json!([with(pull(), "merged_at", Value::Null)]),
        ),
        (
            "another base",
            PULLS,
            json!([with(pull(), "base", json!({"ref": "next"}))]),
        ),
        ("no run", RUNS, json!({"workflow_runs": []})),
        ("a failed run", RUNS, runs("conclusion", json!("failure"))),
        ("another workflow", RUNS, runs("path", json!("x.yml"))),
        (
            "a run by hand",
            RUNS,
            runs("event", json!("workflow_dispatch")),
        ),
        ("another head", RUNS, runs("head_sha", json!("older"))),
        ("no record", ARTIFACTS, json!({"artifacts": []})),
        (
            "a different tree",
            COMMIT,
            json!({"commit": {"tree": {"sha": "def"}}}),
        ),
    ];
    for path in [COMMIT, PULLS, RUNS, ARTIFACTS] {
        doubts.push(("an unreadable answer", path, json!({"message": "?"})));
    }
    for (doubt, path, answer) in doubts {
        let decision = ask("push", Some((path, Ok(answer))));
        assert!(!decision.skip, "{doubt}: {}", decision.why);
    }
    for path in [COMMIT, PULLS, RUNS, ARTIFACTS] {
        let decision = ask("push", Some((path, Err("502".into()))));
        assert!(!decision.skip, "{path}: {}", decision.why);
    }
}
