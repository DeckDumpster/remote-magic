//! Copies of the games off the machine: the run that uploads one, the check that notices when
//! that has stopped, and the drill that restores one and has the server open it.
//!
//! The credential on the host can only upload, so a copy is one whole object under a new name, and
//! the server keeps running while it is made.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use drafts::saved;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use play::store::{self, SeatsFile};
use play::{Config, Server};
use record::Line;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;

use crate::{DATA, Host, at, read, replace, value, variables};

/// A last good run older than this is an alarm.
const STALE: Duration = Duration::from_secs(60 * 60);

/// What the server's game files are named after their number, in the order they are copied. A
/// game ends by its record being renamed into place and only then the other two removed, so one
/// that is gone by the time it is read has its record there when the records are listed, last.
const KINDS: [&str; 3] = [".running", ".seats.json", ".game.gz"];

const PUSHOVER: &str = "https://api.pushover.net/1/messages.json";

fn state_dir(home: &Path) -> PathBuf {
    home.join(".local/state/play")
}

/// When the last good run began.
pub(crate) fn stamp(home: &Path) -> PathBuf {
    state_dir(home).join("last-backup")
}

/// Every game and draft file in `dir` by name, as a server could recover from at any moment. Scryfall's
/// answers and half-written `.tmp` files are left. `listed` is told after each kind is copied.
pub fn copy_games(
    dir: &Path,
    listed: &mut dyn FnMut(&str),
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut files = BTreeMap::new();
    for kind in KINDS {
        for entry in fs::read_dir(dir).map_err(at(dir))? {
            let name = entry.map_err(at(dir))?.file_name();
            let Some(name) = name.to_str() else { continue };
            let number = name.strip_suffix(kind).unwrap_or_default();
            if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let path = dir.join(name);
            match fs::read(&path) {
                Ok(bytes) => {
                    files.insert(name.to_string(), bytes);
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(at(&path)(e)),
            }
        }
        listed(kind);
    }
    // A draft is one file, replaced whole.
    for (_, path) in saved::paths(dir).map_err(at(dir))? {
        match fs::read(&path) {
            Ok(bytes) => {
                let name = path.strip_prefix(dir).unwrap_or(&path);
                files.insert(name.display().to_string(), bytes);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(at(&path)(e)),
        }
    }
    // A record is the whole game: what was copied of it while it was ending is left out.
    let ended: Vec<String> = files
        .keys()
        .filter_map(|name| name.strip_suffix(".game.gz"))
        .map(str::to_string)
        .collect();
    for number in ended {
        files.remove(&format!("{number}.running"));
        files.remove(&format!("{number}.seats.json"));
    }
    Ok(files)
}

fn archive(files: &BTreeMap<String, Vec<u8>>) -> io::Result<Vec<u8>> {
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
    for (name, bytes) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o600);
        tar.append_data(&mut header, name, bytes.as_slice())?;
    }
    tar.into_inner()?.finish()
}

fn seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Uploads the games as one object under a name never used before, unless they are as they were
/// at the last upload. Either is a good run.
pub fn run(host: &mut impl Host, home: &Path, bucket: &str) -> Result<String, String> {
    let began = host.now();
    let volume = DATA.lines().find_map(|l| l.strip_prefix("VolumeName="));
    let volume = volume.ok_or("the volume's unit names no volume")?;
    let mount = host.run(
        "podman",
        &["volume", "inspect", volume, "--format", "{{.Mountpoint}}"],
    )?;
    let files = copy_games(Path::new(mount.trim()), &mut |_| {})?;

    let mut digest = Sha256::new();
    digest.update(bucket);
    for (name, bytes) in &files {
        digest.update(format!("\0{name}\0{}\0", bytes.len()));
        digest.update(bytes);
    }
    let digest = hex(&digest.finalize());

    let state = state_dir(home);
    fs::create_dir_all(&state).map_err(at(&state))?;
    let uploaded = state.join("last-uploaded");
    let said = if read(&uploaded)?.as_deref() == Some(&digest) {
        "no game has changed since the last upload".to_string()
    } else {
        let now = OffsetDateTime::from(began);
        let key = format!(
            "play-{:04}{:02}{:02}T{:02}{:02}{:02}Z-{}.tar.gz",
            now.year(),
            u8::from(now.month()),
            now.day(),
            now.hour(),
            now.minute(),
            now.second(),
            hex(&host.random()?[..4]),
        );
        let body = state.join("upload.tar.gz");
        let bytes = archive(&files).map_err(at(&body))?;
        replace(&body, &bytes, 0o600)?;
        let put = host.run(
            "aws",
            &[
                "s3api",
                "put-object",
                "--bucket",
                bucket,
                "--key",
                &key,
                "--body",
                &body.display().to_string(),
                "--no-cli-pager",
            ],
        );
        let _ = fs::remove_file(&body);
        put?;
        replace(&uploaded, digest.as_bytes(), 0o600)?;
        format!("uploaded {key} to s3://{bucket}")
    };
    replace(&stamp(home), seconds(began).to_string().as_bytes(), 0o600)?;
    Ok(said)
}

/// Raises one Pushover alarm while no good run is recent, and says once that one is again. A push
/// that fails records nothing, so the next check tries it again. An error is an unhealthy backup.
pub fn check(host: &mut impl Host, home: &Path) -> Result<String, String> {
    let last = read(&stamp(home))?.and_then(|s| s.trim().parse::<u64>().ok());
    let problem = match last {
        None => Some("no backup of the games has ever succeeded".to_string()),
        Some(last) => {
            let age = seconds(host.now()).saturating_sub(last);
            (age > STALE.as_secs()).then(|| {
                format!(
                    "the last good backup of the games is {} minutes old",
                    age / 60
                )
            })
        }
    };
    let alarm = state_dir(home).join("alarm");
    let alarmed = alarm.exists();
    match problem {
        Some(problem) => {
            if !alarmed {
                push(host, home, "ALARM: play.dumpster.cards", &problem)?;
                replace(&alarm, problem.as_bytes(), 0o600)?;
            }
            Err(problem)
        }
        None => {
            if alarmed {
                let said = "The games are being backed up again.";
                push(host, home, "RECOVERED: play.dumpster.cards", said)?;
                fs::remove_file(&alarm).map_err(at(&alarm))?;
            }
            Ok("backups are recent".into())
        }
    }
}

/// Sends one message, with the credentials the host's other services use. They go to curl in a
/// file, so that they are in no process list and in no error.
fn push(host: &mut impl Host, home: &Path, title: &str, message: &str) -> Result<(), String> {
    let state = state_dir(home);
    fs::create_dir_all(&state).map_err(at(&state))?;
    let alerts = home.join(".config/pkdump/alerts.env");
    let text = read(&alerts)?.unwrap_or_default().replace("export ", "");
    let set = variables(&text);
    let named = |name: &str| {
        value(&set, name)
            .map(|v| v.trim().trim_matches(['"', '\'']).to_string())
            .filter(|v| !v.is_empty() && v != "CHANGE_ME")
            .ok_or_else(|| {
                format!(
                    "{}: {name} is not set; this reached nobody: {title}: {message}",
                    alerts.display()
                )
            })
    };
    let quoted = |v: String| v.replace('\\', "\\\\").replace('"', "\\\"");
    let mut config = format!("url = \"{PUSHOVER}\"\n");
    for field in [
        format!("token={}", named("PUSHOVER_TOKEN")?),
        format!("user={}", named("PUSHOVER_USER")?),
        format!("title={title}"),
        format!("message={message}"),
    ] {
        config.push_str(&format!("form-string = \"{}\"\n", quoted(field)));
    }
    let file = state.join("push.curl");
    replace(&file, config.as_bytes(), 0o600)?;
    let sent = host.run(
        "curl",
        &[
            "-fsS",
            "--max-time",
            "15",
            "-o",
            "/dev/null",
            "-K",
            &file.display().to_string(),
        ],
    );
    let _ = fs::remove_file(&file);
    sent.map(drop)
}

/// Where a drill's copy comes from.
pub enum Source {
    /// A copy already on this machine.
    File(PathBuf),
    /// The newest in this bucket, fetched as whoever runs the drill.
    Newest(String),
}

/// One game as a folder holds it.
#[derive(PartialEq)]
enum Game {
    NotStarted(SeatsFile),
    Running(SeatsFile, Vec<Line>),
    Finished(Vec<Line>),
}

impl Game {
    fn kind(&self) -> &'static str {
        match self {
            Game::NotStarted(_) => "not started",
            Game::Running(..) => "running",
            Game::Finished(_) => "finished",
        }
    }
}

/// The games in `dir`, writing nothing.
fn games(dir: &Path) -> Result<BTreeMap<u64, Game>, String> {
    let (_, next) = store::scan_dir(dir).map_err(at(dir))?;
    let mut games = BTreeMap::new();
    for id in 0..next {
        let record = record::file(dir, id);
        let running = store::running_path(dir, id);
        let seats = store::seats_path(dir, id);
        if record.exists() {
            games.insert(id, Game::Finished(record::load(&record)?));
            continue;
        }
        let lines = match running.exists() {
            true => store::read_running(&running)?.lines,
            false => Vec::new(),
        };
        if record::ending(&lines).is_some() {
            games.insert(id, Game::Finished(lines));
        } else if !lines.is_empty() {
            games.insert(id, Game::Running(store::read_seats(dir, id)?, lines));
        } else if seats.exists() {
            let mut seats = store::read_seats(dir, id)?;
            // A table that is open has this written over and over, which is no difference.
            seats.open_at = None;
            games.insert(id, Game::NotStarted(seats));
        }
    }
    Ok(games)
}

/// The drafts in `dir` by number, writing nothing.
fn draft_files(dir: &Path) -> Result<BTreeMap<u64, saved::File>, String> {
    let paths = saved::paths(dir).map_err(at(dir))?;
    let read = paths.into_iter();
    read.map(|(number, path)| Ok((number, saved::read(&path)?)))
        .collect()
}

/// Restores a copy into the empty folder `into` and has the server open it. Fails if the server
/// skips a game or draft as damaged, or if `reference`, a folder of them, does not hold the same ones.
pub fn drill(
    host: &mut impl Host,
    source: &Source,
    into: &Path,
    reference: Option<&Path>,
) -> Result<String, String> {
    fs::create_dir_all(into).map_err(at(into))?;
    if fs::read_dir(into).map_err(at(into))?.next().is_some() {
        return Err(format!(
            "{} is not empty; a restore never writes over games",
            into.display()
        ));
    }
    // Read before anything is restored, so that a wrong path is not found out afterwards.
    let reference = match reference {
        Some(dir) if !dir.is_dir() => return Err(format!("{} is no folder", dir.display())),
        Some(dir) => Some((games(dir)?, draft_files(dir)?)),
        None => None,
    };

    let (file, said) = match source {
        Source::File(file) => (file.clone(), String::new()),
        Source::Newest(bucket) => {
            // The names sort by time. As JSON the CLI picks from every page; as text, from each.
            let newest = host.run(
                "aws",
                &[
                    "s3api",
                    "list-objects-v2",
                    "--bucket",
                    bucket,
                    "--prefix",
                    "play-",
                    "--query",
                    "sort(Contents[].Key)[-1]",
                    "--output",
                    "json",
                    "--no-cli-pager",
                ],
            );
            let newest = newest?;
            let key: String = serde_json::from_str(newest.trim())
                .map_err(|_| format!("no backups in {bucket}"))?;
            let file = into.with_extension("tar.gz");
            host.run(
                "aws",
                &[
                    "s3api",
                    "get-object",
                    "--bucket",
                    bucket,
                    "--key",
                    &key,
                    &file.display().to_string(),
                    "--no-cli-pager",
                ],
            )?;
            (file, format!("newest backup: {key}\n"))
        }
    };
    let packed = fs::File::open(&file).map_err(at(&file))?;
    tar::Archive::new(GzDecoder::new(packed))
        .unpack(into)
        .map_err(at(&file))?;

    // Read as restored, before the server lets go of a table that has waited too long.
    let restored = games(into);
    let drafts = draft_files(into);
    let (_, report) = Server::open(Config {
        dir: into.to_path_buf(),
        ..Config::default()
    })?;
    if !report.errors.is_empty() {
        return Err(format!(
            "the server skips damaged games or drafts: {}",
            report.errors.join("; ")
        ));
    }
    let restored = restored?;
    let drafts = drafts?;

    if let Some((reference, kept)) = reference {
        let mut wrong = Vec::new();
        for (id, game) in &reference {
            match restored.get(id) {
                None => wrong.push(format!("game {id:05} ({}) is missing", game.kind())),
                Some(copy) if copy != game => wrong.push(format!("game {id:05} differs")),
                Some(_) => {}
            }
        }
        for id in restored.keys().filter(|id| !reference.contains_key(id)) {
            wrong.push(format!("game {id:05} is not in the reference"));
        }
        for (number, draft) in &kept {
            match drafts.get(number) {
                None => wrong.push(format!("draft {number:05} is missing")),
                Some(copy) if copy != draft => wrong.push(format!("draft {number:05} differs")),
                Some(_) => {}
            }
        }
        for number in drafts.keys().filter(|n| !kept.contains_key(n)) {
            wrong.push(format!("draft {number:05} is not in the reference"));
        }
        if !wrong.is_empty() {
            return Err(wrong.join("; "));
        }
    }

    let count = |kind| restored.values().filter(|g| g.kind() == kind).count();
    Ok(format!(
        "{said}the server opens {}: {} running, {} finished, {} not started, {} drafts",
        into.display(),
        count("running"),
        count("finished"),
        count("not started"),
        drafts.len(),
    ))
}
