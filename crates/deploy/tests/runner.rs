//! The runner's own setup on the host refuses every job but a push to main of this repository,
//! whatever a workflow file says.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

fn program(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn the_registered_runner_takes_only_a_push_to_main() {
    let dir = TempDir::new().unwrap();
    let bin = dir.path().join("bin");
    program(&bin.join("hostname"), "echo ubuntu-mini-0");
    program(&bin.join("id"), "echo ryangantt");
    program(&bin.join("systemctl"), "true");
    program(&bin.join("loginctl"), "true");
    // As if already downloaded and registered, so nothing reaches the network.
    let home = dir.path().join("home");
    program(&home.join("actions-runner-play/run.sh"), "true");
    fs::write(home.join("actions-runner-play/.runner"), "").unwrap();

    let setup = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../deploy/runner-setup.sh");
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    for _ in 0..2 {
        let ran = Command::new("bash")
            .arg(&setup)
            .env("HOME", &home)
            .env("PATH", &path)
            .status()
            .unwrap();
        assert!(ran.success());
    }

    let env = fs::read_to_string(home.join("actions-runner-play/.env")).unwrap();
    let hooks: Vec<_> = env
        .lines()
        .filter_map(|l| l.strip_prefix("ACTIONS_RUNNER_HOOK_JOB_STARTED="))
        .collect();
    let [hook] = hooks[..] else {
        panic!("one hook: {env}")
    };
    // As the runner calls it.
    let takes = |repository: &str, event: &str, git_ref: &str| {
        let ran = Command::new("bash")
            .args(["-e", hook])
            .env("GITHUB_REPOSITORY", repository)
            .env("GITHUB_EVENT_NAME", event)
            .env("GITHUB_REF", git_ref)
            .output()
            .unwrap();
        ran.status.success()
    };
    let (ours, main) = ("DeckDumpster/remote-magic", "refs/heads/main");
    assert!(takes(ours, "push", main));
    assert!(!takes(ours, "pull_request", "refs/pull/1/merge"));
    assert!(!takes(ours, "pull_request_target", main));
    assert!(!takes(ours, "workflow_dispatch", main));
    assert!(!takes(ours, "push", "refs/heads/other"));
    assert!(!takes("someone/remote-magic", "push", main));
}
