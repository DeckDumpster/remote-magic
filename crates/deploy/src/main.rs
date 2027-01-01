//! `play-deploy <path to the play binary>`: run by CI's deploy job on the host.

use std::path::PathBuf;
use std::process::{self, Command};
use std::time::Duration;
use std::{env, thread};

use play_deploy::{Host, deploy};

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
}

fn main() {
    if let Err(err) = run() {
        eprintln!("play-deploy: {err}");
        process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let (Some(binary), None) = (args.next(), args.next()) else {
        return Err("usage: play-deploy <path to the play binary>".into());
    };
    let home = env::var_os("HOME").ok_or("HOME is not set")?;
    // Set by the runner; a deploy by hand has none and is never taken for an old one.
    let number = match env::var("GITHUB_RUN_NUMBER") {
        Ok(n) => Some(n.parse().map_err(|_| format!("GITHUB_RUN_NUMBER: {n}"))?),
        Err(_) => None,
    };
    let said = deploy(
        &mut Machine,
        &PathBuf::from(home),
        &PathBuf::from(binary),
        number,
    )?;
    println!("{said}");
    Ok(())
}
