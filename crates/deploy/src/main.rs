//! `play-deploy <path to the play binary>`: run by CI's deploy job on the host.
//!
//! `play-deploy backup` and `play-deploy check` are what the installed timers run.
//! `play-deploy drill` restores a backup, as whoever runs it (see README).

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{self, Command};
use std::time::{Duration, SystemTime};
use std::{env, thread};

use play_deploy::backup::{self, Source};
use play_deploy::{Host, deploy};

const USAGE: &str = "usage: play-deploy <path to the play binary>
       play-deploy backup | check
       play-deploy drill (--newest | --archive <file>) --into <empty folder> [--reference <folder>]";

struct Machine;

impl Host for Machine {
    fn run(&mut self, program: &str, args: &[&str]) -> Result<String, String> {
        let out = Command::new(program)
            .args(args)
            .output()
            .map_err(|e| format!("{program}: {e}"))?;
        if out.status.success() {
            return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
        }
        let said = String::from_utf8_lossy(&out.stderr);
        let line = [program].iter().chain(args).copied().collect::<Vec<_>>();
        Err(format!(
            "{}: {} {}",
            line.join(" "),
            out.status,
            said.trim()
        ))
    }

    fn pause(&mut self, time: Duration) {
        thread::sleep(time);
    }

    fn random(&mut self) -> Result<[u8; 32], String> {
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
        Ok(bytes)
    }

    fn now(&self) -> SystemTime {
        SystemTime::now()
    }
}

fn main() {
    if let Err(err) = run() {
        eprintln!("play-deploy: {err}");
        process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    let Some((first, rest)) = args.split_first() else {
        return Err(USAGE.into());
    };
    let home = || env::var_os("HOME").map(PathBuf::from);
    let home = || home().ok_or("HOME is not set".to_string());
    let bucket =
        || env::var("PLAY_BACKUP_BUCKET").map_err(|_| "PLAY_BACKUP_BUCKET is not set".to_string());
    let said = match (first.to_str(), rest) {
        (Some("backup"), []) => backup::run(&mut Machine, &home()?, &bucket()?)?,
        (Some("check"), []) => backup::check(&mut Machine, &home()?)?,
        (Some("drill"), rest) => drill(rest, bucket)?,
        (_, []) => {
            // Set by the runner; a deploy by hand has none and is never taken for an old one.
            let number = match env::var("GITHUB_RUN_NUMBER") {
                Ok(n) => Some(n.parse().map_err(|_| format!("GITHUB_RUN_NUMBER: {n}"))?),
                Err(_) => None,
            };
            let tool = env::current_exe().map_err(|e| e.to_string())?;
            let binary = PathBuf::from(first);
            deploy(&mut Machine, &home()?, &binary, &tool, number)?
        }
        _ => return Err(USAGE.into()),
    };
    println!("{said}");
    Ok(())
}

fn drill(args: &[OsString], bucket: impl Fn() -> Result<String, String>) -> Result<String, String> {
    let (mut source, mut into, mut reference) = (None, None, None);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut path = || args.next().map(PathBuf::from).ok_or(USAGE.to_string());
        match arg.to_str() {
            Some("--newest") => source = Some(Source::Newest(bucket()?)),
            Some("--archive") => source = Some(Source::File(path()?)),
            Some("--into") => into = Some(path()?),
            Some("--reference") => reference = Some(path()?),
            _ => return Err(USAGE.into()),
        }
    }
    let (Some(source), Some(into)) = (source, into) else {
        return Err(USAGE.into());
    };
    backup::drill(&mut Machine, &source, &into, reference.as_deref())
}
