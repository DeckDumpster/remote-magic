//! Whether a push to `main` may skip the suite, because a passed `gate` run of its pull request
//! tested exactly this tree.
//!
//! A pull request's run tests GitHub's merge of the branch into `main`, so `gate` records the tree
//! it checked out, as an artifact named [`RECORD`] followed by the tree. Every doubt runs the suite.

use serde_json::Value;

/// `.github/workflows/ci.yml` names the artifact this way.
pub const RECORD: &str = "tested-tree-";
const WORKFLOW: &str = ".github/workflows/ci.yml";

/// What started this run, and on which commit.
pub struct Push<'a> {
    pub event: &'a str,
    pub repository: &'a str,
    pub sha: &'a str,
}

#[derive(Debug)]
pub struct Decision {
    pub skip: bool,
    pub why: String,
}

/// `api` answers a path of GitHub's REST API, such as `repos/o/r/commits/abc`.
pub fn decide(push: &Push, api: impl Fn(&str) -> Result<Value, String>) -> Decision {
    match tested(push, api) {
        Ok(why) => Decision { skip: true, why },
        Err(why) => Decision { skip: false, why },
    }
}

/// `Ok` names the run that tested the tree; `Err` says why the suite has to run.
fn tested(push: &Push, api: impl Fn(&str) -> Result<Value, String>) -> Result<String, String> {
    let Push {
        event,
        repository,
        sha,
    } = push;
    if *event != "push" {
        return Err(format!("a {event} run always runs the suite"));
    }
    let repo = format!("repos/{repository}");

    let commit = api(&format!("{repo}/commits/{sha}"))?;
    let tree = text(&commit["commit"]["tree"]["sha"], "the pushed tree")?;

    let pulls = api(&format!("{repo}/commits/{sha}/pulls"))?;
    let merged: Vec<&Value> = list(&pulls, "the pull requests")?
        .iter()
        .filter(|p| p["merged_at"].is_string() && p["base"]["ref"] == "main")
        .collect();
    let [pull] = merged[..] else {
        let found = merged.len();
        return Err(format!("{found} merged pull requests for {sha}, not one"));
    };
    let number = pull["number"]
        .as_u64()
        .ok_or("can't read the pull request's number")?;
    let head = text(&pull["head"]["sha"], "the pull request's head")?;

    let runs = api(&format!(
        "{repo}/actions/runs?head_sha={head}&event=pull_request&status=success&per_page=100"
    ))?;
    let name = format!("{RECORD}{tree}");
    for run in list(&runs["workflow_runs"], "the runs")? {
        let passed = run["path"] == WORKFLOW
            && run["event"] == "pull_request"
            && run["conclusion"] == "success"
            && run["head_sha"] == head;
        let Some(id) = run["id"].as_u64().filter(|_| passed) else {
            continue;
        };
        let records = api(&format!("{repo}/actions/runs/{id}/artifacts?name={name}"))?;
        if list(&records["artifacts"], "the run's artifacts")?
            .iter()
            .any(|a| a["name"] == name.as_str())
        {
            return Ok(format!(
                "tree {tree} was already tested by pull request #{number} in \
                 https://github.com/{repository}/actions/runs/{id}"
            ));
        }
    }
    Err(format!(
        "no passed run of pull request #{number} tested tree {tree}"
    ))
}

fn text<'a>(value: &'a Value, what: &str) -> Result<&'a str, String> {
    value
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("can't read {what}"))
}

fn list<'a>(value: &'a Value, what: &str) -> Result<&'a Vec<Value>, String> {
    value.as_array().ok_or_else(|| format!("can't read {what}"))
}
