//! CI's `decide` job: writes `skip=true` or `skip=false` to the step's outputs and says why in the
//! run's summary.

use std::env;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::process::{Command, Stdio};

use play_tested::{Push, decide};
use serde_json::Value;

fn main() -> io::Result<()> {
    let event = var("GITHUB_EVENT_NAME")?;
    let repository = var("GITHUB_REPOSITORY")?;
    let sha = var("GITHUB_SHA")?;
    let base = var("GITHUB_API_URL")?;
    let token = var("GH_TOKEN")?;
    let push = Push {
        event: &event,
        repository: &repository,
        sha: &sha,
    };
    let decision = decide(&push, |path| get(&format!("{base}/{path}"), &token));

    let verdict = if decision.skip {
        "Suite skipped"
    } else {
        "Running the suite"
    };
    let said = format!("{verdict}: {}", decision.why);
    println!("{said}");
    append("GITHUB_STEP_SUMMARY", &said)?;
    append("GITHUB_OUTPUT", &format!("skip={}", decision.skip))
}

fn var(name: &str) -> io::Result<String> {
    env::var(name).map_err(|e| io::Error::other(format!("{name}: {e}")))
}

fn append(file: &str, line: &str) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .append(true)
        .create(true)
        .open(var(file)?)?;
    writeln!(file, "{line}")
}

/// The token goes to curl on its input, not on its command line.
fn get(url: &str, token: &str) -> Result<Value, String> {
    let failed = |e: io::Error| format!("curl: {e}");
    let mut curl = Command::new("curl")
        .args(["--fail", "--silent", "--show-error"])
        .args(["--max-time", "30", "--retry", "3"])
        .args(["--header", "Accept: application/vnd.github+json"])
        .args(["--header", "@-", url])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    if let Some(mut input) = curl.stdin.take() {
        writeln!(input, "Authorization: Bearer {token}").map_err(failed)?;
    }
    let out = curl.wait_with_output().map_err(failed)?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        return Err(format!("{url}: {}", why.trim()));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("{url}: {e}"))
}
