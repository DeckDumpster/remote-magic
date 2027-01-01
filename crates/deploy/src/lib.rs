//! Puts a `play` binary that CI built into service on the host, as rootless Quadlet units of the
//! user, with its tunnel. A deploy of the same program, units and settings changes nothing, and a
//! version that does not answer is taken back out.
//!
//! Each program and each copy of the settings is kept under a name made from its contents, and
//! the units name them. So the units' text alone says whether anything changed, and putting the old
//! units back puts the old program and settings back.
//!
//! It also installs this program itself, which the timers of [`backup`] run.

pub mod backup;

use std::collections::HashMap;
use std::fs;
use std::io::{self, Write as _};
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use dumpster_kit_oidc::OidcConfig;
use sha2::{Digest, Sha256};

const HOST: &str = include_str!("../../../deploy/prod-host");
const USER: &str = "ryangantt";
const PORT: &str = include_str!("../../../deploy/port");

const PLAY: &str = include_str!("../../../deploy/units/play.container.in");
const DATA: &str = include_str!("../../../deploy/units/play-data.volume.in");
const TUNNEL: &str = include_str!("../../../deploy/units/cloudflared-play.container.in");

const BACKUP: &str = include_str!("../../../deploy/units/play-backup.service.in");
const BACKUP_TIMER: &str = include_str!("../../../deploy/units/play-backup.timer.in");
const CHECK: &str = include_str!("../../../deploy/units/play-backup-check.service.in");
const CHECK_TIMER: &str = include_str!("../../../deploy/units/play-backup-check.timer.in");

const COOKIE_KEY: &str = "PLAY_OIDC_COOKIE_KEY";
const TOKEN: &str = "TUNNEL_TOKEN";

/// How often a new version is asked whether it can play, a second apart, before it is given up.
const TRIES: u32 = 30;

/// What a deploy needs of the machine it runs on.
pub trait Host {
    /// Runs a program; its output if it succeeded.
    fn run(&mut self, program: &str, args: &[&str]) -> Result<String, String>;
    fn pause(&mut self, time: Duration);
    fn random(&mut self) -> Result<[u8; 32], String>;
    fn now(&self) -> SystemTime;
}

/// A unit file and what it is to say.
struct Unit {
    name: &'static str,
    text: String,
}

/// Deploys `binary` for the user whose home is `home`, and `tool`, this program, to back its games
/// up. `number` orders CI's runs, so that one that
/// finishes late does not put an older program back.
pub fn deploy(
    host: &mut impl Host,
    home: &Path,
    binary: &Path,
    tool: &Path,
    number: Option<u64>,
) -> Result<String, String> {
    refuse_other_hosts(host)?;

    let config = home.join(".config/play");
    let lib = home.join(".local/lib/play");
    let units = home.join(".config/containers/systemd");
    let newest = lib.join("run");
    if let Some(number) = number
        && let Some(live) = read(&newest)?.and_then(|n| n.trim().parse::<u64>().ok())
        && number < live
    {
        return Ok(format!(
            "nothing done: run {live} is deployed, and this is run {number}"
        ));
    }

    let (settings, tunnel_settings) = settings(host, &config)?;

    let program = fs::read(binary).map_err(at(binary))?;
    let program = keep(&lib, "play", &program, 0o755)?;
    let deployed = config.join("deployed");
    let settings = keep(&deployed, "play.env", settings.as_bytes(), 0o600)?;
    let tunnel_settings = keep(
        &deployed,
        "cloudflared.env",
        tunnel_settings.as_bytes(),
        0o600,
    )?;

    let render = |text: &str| {
        text.replace("@PORT@", PORT.trim())
            .replace("@PROGRAM@", &program.display().to_string())
            .replace("@SETTINGS@", &settings.display().to_string())
            .replace("@TUNNEL_SETTINGS@", &tunnel_settings.display().to_string())
    };
    let unit = |name, template: &str| Unit {
        name,
        text: render(template),
    };
    let play = [unit("play-data.volume", DATA), unit("play.container", PLAY)];
    let tunnel = [unit("cloudflared-play.container", TUNNEL)];
    fs::create_dir_all(&units).map_err(at(&units))?;

    // Fetched while the old version still serves, so the players do not wait for it.
    for image in play.iter().chain(&tunnel).flat_map(|u| images(&u.text)) {
        if host.run("podman", &["image", "exists", image]).is_err() {
            host.run("podman", &["pull", image])?;
        }
    }

    let before = installed(&units, &play)?;
    let changed = differs(&play, &before);
    if changed {
        let up = install(host, &units, &play, "play.service").and_then(|()| answers(host));
        if let Err(why) = up {
            let back = put_back(host, &units, &play, &before);
            return Err(match back {
                Ok(went) => format!("the new version did not answer; {went}. {why}"),
                Err(also) => format!("the new version did not answer ({why}), AND {also}"),
            });
        }
    } else {
        host.run("systemctl", &["--user", "start", "play.service"])?;
        answers(host)?;
    }

    // The tunnel only once play itself answers.
    let tunnel_changed = differs(&tunnel, &installed(&units, &tunnel)?);
    if tunnel_changed {
        install(host, &units, &tunnel, "cloudflared-play.service")?;
    } else {
        host.run(
            "systemctl",
            &["--user", "start", "cloudflared-play.service"],
        )?;
    }

    let (backups_changed, backups_off) = back_up(host, home, tool)?;

    if let Some(number) = number {
        fs::write(&newest, number.to_string()).map_err(at(&newest))?;
    }
    for kept in [&program, &settings, &tunnel_settings] {
        forget_others(kept)?;
    }
    let said = match changed || tunnel_changed || backups_changed {
        false => "nothing changed".to_string(),
        true => format!("deployed {}", program.display()),
    };
    Ok(match backups_off {
        Some(why) => format!("{said}; {why}"),
        None => said,
    })
}

/// Installs the backup and its check, and sets their timers going if the credential is there.
/// Says whether anything changed, and what is wrong with the backups if they are not running.
fn back_up(
    host: &mut impl Host,
    home: &Path,
    tool: &Path,
) -> Result<(bool, Option<String>), String> {
    let config = home.join(".config/play");
    let units = home.join(".config/systemd/user");
    let bytes = fs::read(tool).map_err(at(tool))?;
    // Not a name that begins with the server's, whose old copies are cleared by that.
    let tool = keep(&home.join(".local/lib/play"), "backup", &bytes, 0o755)?;
    let unit = |name, template: &str| Unit {
        name,
        text: template
            .replace("@TOOL@", &tool.display().to_string())
            .replace("@CONFIG@", &config.display().to_string()),
    };
    let all = [
        unit("play-backup.service", BACKUP),
        unit("play-backup.timer", BACKUP_TIMER),
        unit("play-backup-check.service", CHECK),
        unit("play-backup-check.timer", CHECK_TIMER),
    ];
    fs::create_dir_all(&units).map_err(at(&units))?;
    let changed = differs(&all, &installed(&units, &all)?);
    if changed {
        for unit in &all {
            replace(&units.join(unit.name), unit.text.as_bytes(), 0o644)?;
        }
        host.run("systemctl", &["--user", "daemon-reload"])?;
    }
    forget_others(&tool)?;

    let timers = ["play-backup.timer", "play-backup-check.timer"];
    let settings = config.join("backup.env");
    if !settings.exists() {
        for timer in timers {
            host.run("systemctl", &["--user", "disable", "--now", timer])?;
        }
        let why = format!(
            "backups are NOT running: {} is missing (see README)",
            settings.display()
        );
        return Ok((changed, Some(why)));
    }
    private(&settings, 0o600)?;
    let mut failed = None;
    for timer in timers {
        // Before the check first looks, so that it does not find that none has ever succeeded.
        if timer == "play-backup-check.timer" && !backup::stamp(home).exists() {
            let first = host.run("systemctl", &["--user", "start", "play-backup.service"]);
            failed = first.err().map(|e| format!("the first backup failed: {e}"));
        }
        host.run("systemctl", &["--user", "enable", "--now", timer])?;
        if changed {
            host.run("systemctl", &["--user", "restart", timer])?;
        }
    }
    Ok((changed, failed))
}

fn refuse_other_hosts(host: &mut impl Host) -> Result<(), String> {
    let name = host.run("hostname", &["-s"])?;
    if name.trim() != HOST.trim() {
        return Err(format!(
            "refusing to run on '{}'; this deploys only to '{}'",
            name.trim(),
            HOST.trim()
        ));
    }
    let user = host.run("id", &["-un"])?;
    if user.trim() != USER {
        return Err(format!("run as user {USER}, not {}", user.trim()));
    }
    Ok(())
}

/// The two settings files, once everything they must hold is there. A cookie key is made if there
/// is none.
fn settings(host: &mut impl Host, config: &Path) -> Result<(String, String), String> {
    fs::create_dir_all(config).map_err(at(config))?;
    private(config, 0o700)?;
    let play_env = config.join("play.env");
    let tunnel_env = config.join("cloudflared.env");
    let mut play = read(&play_env)?.unwrap_or_default();
    let tunnel = read(&tunnel_env)?.unwrap_or_default();

    if value(&variables(&play), COOKIE_KEY).is_none() {
        let key: String = host.random()?.iter().map(|b| format!("{b:02x}")).collect();
        // An empty line for it would hide the new one from a reader that takes the first.
        play = play
            .lines()
            .filter(|line| !line.trim_start().starts_with(COOKIE_KEY))
            .map(|line| format!("{line}\n"))
            .collect();
        play.push_str(&format!("{COOKIE_KEY}={key}\n"));
        replace(&play_env, play.as_bytes(), 0o600)?;
    }

    let mut wrong = Vec::new();
    let set = variables(&play);
    // The sign-in kit names every setting of its own that is missing or unfit.
    if let Err(error) = OidcConfig::from_lookup("PLAY", |name| value(&set, name)) {
        wrong.push(format!("{}: {error}", play_env.display()));
    }
    if value(&variables(&tunnel), TOKEN).is_none() {
        wrong.push(format!("{}: {TOKEN} is missing", tunnel_env.display()));
    }
    if !wrong.is_empty() {
        return Err(format!("{} (see README)", wrong.join("; ")));
    }
    private(&play_env, 0o600)?;
    private(&tunnel_env, 0o600)?;
    Ok((play, tunnel))
}

/// An environment file as podman reads it: `NAME=value` lines, nothing unquoted.
fn variables(text: &str) -> HashMap<&str, &str> {
    text.lines()
        .map(str::trim_start)
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .collect()
}

fn value(set: &HashMap<&str, &str>, name: &str) -> Option<String> {
    let value = set.get(name).filter(|v| !v.trim().is_empty());
    value.map(|v| v.to_string())
}

/// Writes `bytes` as `<dir>/<hash of them>/<name>`, and says where.
fn keep(dir: &Path, name: &str, bytes: &[u8], mode: u32) -> Result<PathBuf, String> {
    let hash = Sha256::digest(bytes);
    let hash: String = hash.iter().take(8).map(|b| format!("{b:02x}")).collect();
    let dir = dir.join(format!("{name}-{hash}"));
    fs::create_dir_all(&dir).map_err(at(&dir))?;
    let path = dir.join(name);
    // One already there may be running, and is left alone.
    if fs::read(&path).ok().as_deref() != Some(bytes) {
        replace(&path, bytes, mode)?;
    }
    Ok(path)
}

/// Removes every other copy that [`keep`] made of the file at `kept`.
fn forget_others(kept: &Path) -> Result<(), String> {
    let (Some(own), Some(name)) = (kept.parent(), kept.file_name()) else {
        return Ok(());
    };
    let Some(dir) = own.parent() else {
        return Ok(());
    };
    let prefix = format!("{}-", name.to_string_lossy());
    for entry in fs::read_dir(dir).map_err(at(dir))? {
        let path = entry.map_err(at(dir))?.path();
        let copy = path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(&prefix));
        if copy && path != own {
            fs::remove_dir_all(&path).map_err(at(&path))?;
        }
    }
    Ok(())
}

/// Writes beside `path` and renames over it, so no half-written file is ever there.
fn replace(path: &Path, bytes: &[u8], mode: u32) -> Result<(), String> {
    let mut new = path.as_os_str().to_owned();
    new.push(".new");
    let new = PathBuf::from(new);
    let _ = fs::remove_file(&new);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&new)
        .map_err(at(&new))?;
    file.write_all(bytes).map_err(at(&new))?;
    file.sync_all().map_err(at(&new))?;
    private(&new, mode)?;
    fs::rename(&new, path).map_err(at(path))
}

fn private(path: &Path, mode: u32) -> Result<(), String> {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(at(path))
}

fn read(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(at(path)(e)),
    }
}

fn at(path: &Path) -> impl Fn(io::Error) -> String {
    let path = path.display().to_string();
    move |e| format!("{path}: {e}")
}

fn images(unit: &str) -> impl Iterator<Item = &str> {
    unit.lines().filter_map(|line| line.strip_prefix("Image="))
}

fn installed(dir: &Path, units: &[Unit]) -> Result<Vec<Option<String>>, String> {
    units.iter().map(|u| read(&dir.join(u.name))).collect()
}

fn differs(units: &[Unit], installed: &[Option<String>]) -> bool {
    let mut pairs = units.iter().zip(installed);
    pairs.any(|(unit, was)| was.as_deref() != Some(unit.text.as_str()))
}

fn install(host: &mut impl Host, dir: &Path, units: &[Unit], service: &str) -> Result<(), String> {
    for unit in units {
        replace(&dir.join(unit.name), unit.text.as_bytes(), 0o644)?;
    }
    host.run("systemctl", &["--user", "daemon-reload"])?;
    host.run("systemctl", &["--user", "restart", service])?;
    Ok(())
}

/// Waits until play says it can play.
fn answers(host: &mut impl Host) -> Result<(), String> {
    let url = format!("http://127.0.0.1:{}/healthz", PORT.trim());
    let mut last = String::new();
    for _ in 0..TRIES {
        match host.run("curl", &["-fsS", "--max-time", "2", &url]) {
            Ok(_) => return Ok(()),
            Err(why) => last = why,
        }
        host.pause(Duration::from_secs(1));
    }
    Err(format!(
        "nothing good at {url} (journalctl --user -u play): {last}"
    ))
}

/// Undoes [`install`] of play: the units as they were, and the old version running again. On a
/// first deploy there is none, and the new one is stopped and taken out.
fn put_back(
    host: &mut impl Host,
    dir: &Path,
    units: &[Unit],
    before: &[Option<String>],
) -> Result<String, String> {
    let first = before.iter().all(Option::is_none);
    if first {
        // One that never got as far as being loaded cannot be stopped; it is removed either way.
        let _ = host.run("systemctl", &["--user", "stop", "play.service"]);
    }
    for (unit, was) in units.iter().zip(before) {
        let path = dir.join(unit.name);
        match was {
            Some(text) => replace(&path, text.as_bytes(), 0o644)?,
            None => fs::remove_file(&path).map_err(at(&path))?,
        }
    }
    host.run("systemctl", &["--user", "daemon-reload"])?;
    if first {
        return Ok("there is no older one, so it is stopped".into());
    }
    host.run("systemctl", &["--user", "restart", "play.service"])?;
    answers(host).map_err(|e| format!("the old one does not answer either: {e}"))?;
    Ok("the old one is running again".into())
}
