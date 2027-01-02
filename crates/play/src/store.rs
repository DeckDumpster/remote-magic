//! Durable on-disk storage for running games, who holds each seat and ended `.game.gz` records.
//!
//! Each game takes the next unused integer `id` in the data directory:
//! - `{id:05}.seats.json`: join link id and each seat's name and holder (never in the record).
//! - `{id:05}.running`: plain text JSON lines, with one blank line (`\n\n`) terminating each
//!   action unit so any incomplete multi-line action at EOF is cleanly truncated on recovery.
//! - `{id:05}.game.gz`: the final compressed record (named by [`record::file`]), written via a
//!   temporary file and rename before `{id:05}.running` and `{id:05}.seats.json` are removed.

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use deck::Deck;
use drafts::saved::{replace, sync_dir};
use flate2::Compression;
use flate2::write::GzEncoder;
use record::{Line, Seat, Seq, VERSION, What};
use serde::{Deserialize, Serialize};

/// Persisted metadata for one table (never written to the game record).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeatsFile {
    pub id: u64,
    pub join_id: String,
    /// The life every player starts with.
    #[serde(default = "commander_life")]
    pub life: i32,
    pub seats: Vec<SeatRecord>,
    /// When the table was last known to be open, in the clock's seconds, which a table still
    /// waiting is let go by.
    #[serde(default)]
    pub open_at: Option<u64>,
    /// Browsers whose seats were removed while the table waited, so a page whose connection was
    /// down hears that it was removed rather than that it left.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<RemovedBrowser>,
    /// The draft the table was opened from, if it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<FromDraft>,
}

/// A table opened from a finished draft: a seat is kept for each of its players.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FromDraft {
    pub id: String,
    pub players: Vec<Kept>,
}

/// A seat kept for a draft's player, and the deck they drafted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    pub seat: Seat,
    pub name: String,
    /// As [`SeatRecord::person`].
    pub person: String,
    pub deck: Deck,
}

/// One browser whose seat was removed from a waiting table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemovedBrowser {
    pub person: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser: Option<String>,
}

pub fn commander_life() -> i32 {
    40
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeatRecord {
    pub seat: Seat,
    pub name: String,
    /// Who holds the seat: a signed-in account's `sub`, or without sign-in a hash of the browser's
    /// cookie.
    pub person: String,
    /// With sign-in, the browsers that show this seat, each a hash of its cookie. One account may
    /// hold several seats, and these tell which of them a browser is in.
    #[serde(default)]
    pub browsers: Vec<String>,
    /// Whether the player has changed the name themselves, which nothing else then writes over.
    #[serde(default)]
    pub chosen_name: bool,
    /// Where this seat's being taken, or its table last opened by it, comes among all of those,
    /// the later the higher.
    #[serde(default)]
    pub joined: u64,
    /// Whether this seat's player started the table, whose deck sets the life.
    #[serde(default)]
    pub starter: bool,
    /// In what order the seats still at this table were taken, from 1, never changed on reload or
    /// reconnect. The lowest (and on a table saved before this, the lowest seat number) may remove
    /// other seats while the table waits.
    #[serde(default)]
    pub seated: u64,
    /// The player's decks as one, once their lists have been read without a mistake.
    #[serde(default)]
    pub deck: Option<Deck>,
}

/// What [`read_running`] recovered from a `{id:05}.running` file.
#[derive(Debug)]
pub struct LoadedRunning {
    pub lines: Vec<Line>,
    /// Byte offset right after the last complete action unit.
    pub valid_len: u64,
    /// True if trailing incomplete bytes existed after `valid_len`.
    pub truncated: bool,
}

/// How a unit write should behave (used by tests to inject I/O failures and simulated kills).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WritePlan {
    Normal,
    /// Write `bytes` of the unit, then return an I/O error; the journal cuts the file back.
    FailAfterBytes(usize),
    /// Write `bytes` of the unit and immediately abort WITHOUT cutting back (simulates `SIGKILL`).
    KillAfterBytes(usize),
}

/// Points during game ending where tests may inject a simulated kill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndStep {
    WroteEndLine,
    DuringGzTmp,
    WroteGzTmp,
    RenamedGz,
    RemovedRunning,
}

/// Hooks for fault injection and simulated kills in tests. Production uses [`NoopHooks`].
pub trait DiskHooks: Send + Sync {
    fn plan_unit_write(&self, _game_id: u64, _unit_bytes: &[u8]) -> WritePlan {
        WritePlan::Normal
    }

    fn on_end_step(&self, _game_id: u64, _step: EndStep) -> io::Result<()> {
        Ok(())
    }
}

pub struct NoopHooks;
impl DiskHooks for NoopHooks {}

pub fn seats_path(dir: &Path, id: u64) -> PathBuf {
    dir.join(format!("{id:05}.seats.json"))
}

pub fn running_path(dir: &Path, id: u64) -> PathBuf {
    dir.join(format!("{id:05}.running"))
}

pub fn gz_tmp_path(dir: &Path, id: u64) -> PathBuf {
    dir.join(format!("{id:05}.game.gz.tmp"))
}

/// Scans `dir` for every numeric game id used by any `.game.gz`, `.running`, `.seats.json` or
/// `.tmp` file, returning `(all_game_ids, next_unused_id)`.
pub fn scan_dir(dir: &Path) -> io::Result<(BTreeSet<u64>, u64)> {
    fs::create_dir_all(dir)?;
    let mut ids = BTreeSet::new();
    let mut max_id = 0u64;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if let Some(id) = parse_game_id(name) {
            max_id = max_id.max(id);
            if name.ends_with(".running") || name.ends_with(".seats.json") {
                ids.insert(id);
            }
        }
    }
    Ok((ids, max_id + 1))
}

fn parse_game_id(name: &str) -> Option<u64> {
    let prefix = name.split('.').next()?;
    if prefix.is_empty() || !prefix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    prefix.parse::<u64>().ok()
}

/// Writes `seats` atomically via a temporary file, sync, rename and directory sync.
pub fn write_seats(dir: &Path, seats: &SeatsFile) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(seats)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    replace(&seats_path(dir, seats.id), &bytes)
}

pub fn read_seats(dir: &Path, id: u64) -> Result<SeatsFile, String> {
    let path = seats_path(dir, id);
    let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// Removes a waiting table's file, which is all there is of it.
pub fn remove_seats(dir: &Path, id: u64) -> io::Result<()> {
    fs::remove_file(seats_path(dir, id))?;
    sync_dir(dir)
}

/// Serializes one action's lines as a single `\n\n`-terminated unit.
pub fn encode_unit(lines: &[Line]) -> io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    for line in lines {
        serde_json::to_writer(&mut buf, line)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        buf.push(b'\n');
    }
    buf.push(b'\n');
    Ok(buf)
}

/// Reads a running game file. An incomplete last action (missing its terminating blank line) is
/// reported via `valid_len` and `truncated = true` so the caller can cut it back before appending.
/// Damage anywhere in a completed unit returns `Err` and leaves the file untouched.
pub fn read_running(path: &Path) -> Result<LoadedRunning, String> {
    let data = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut lines: Vec<Line> = Vec::new();
    let mut pos = 0usize;
    let mut valid_len = 0u64;

    while pos < data.len() {
        let unit_start = pos;
        let mut unit_lines: Vec<Line> = Vec::new();
        let mut unit_closed = false;

        while pos < data.len() {
            let Some(rel_nl) = data[pos..].iter().position(|&b| b == b'\n') else {
                // Partial line at EOF with no newline: incomplete last action.
                return Ok(LoadedRunning {
                    lines,
                    valid_len: unit_start as u64,
                    truncated: true,
                });
            };
            let line_slice = &data[pos..pos + rel_nl];
            let line_slice = line_slice.strip_suffix(b"\r").unwrap_or(line_slice);
            pos += rel_nl + 1;

            if line_slice.is_empty() {
                if unit_lines.is_empty() {
                    return Err(format!(
                        "{}: unexpected empty line at byte {unit_start}",
                        path.display()
                    ));
                }
                unit_closed = true;
                break;
            }

            let expected_seq = (lines.len() + unit_lines.len()) as Seq;
            match serde_json::from_slice::<Line>(line_slice) {
                Ok(Line {
                    what: What::Header(h),
                    ..
                }) if h.version > VERSION => {
                    return Err(format!(
                        "{}: version {} is newer than this program",
                        path.display(),
                        h.version
                    ));
                }
                Ok(read) if read.seq == expected_seq => unit_lines.push(read),
                Ok(read) => {
                    return Err(format!(
                        "{}: line {expected_seq} is numbered {}",
                        path.display(),
                        read.seq
                    ));
                }
                Err(e) => {
                    let start: String = String::from_utf8_lossy(line_slice)
                        .chars()
                        .take(300)
                        .collect();
                    return Err(format!(
                        "{}: line {expected_seq}: {e}: {start}",
                        path.display()
                    ));
                }
            }
        }

        if !unit_closed {
            // Reached EOF after one or more complete JSON lines without the blank-line unit
            // terminator (for example, killed between the two lines of `next_turn`).
            return Ok(LoadedRunning {
                lines,
                valid_len: unit_start as u64,
                truncated: true,
            });
        }

        lines.extend(unit_lines);
        valid_len = pos as u64;
    }

    Ok(LoadedRunning {
        lines,
        valid_len,
        truncated: false,
    })
}

/// Truncates a running file to `valid_len` and syncs it to disk.
pub fn truncate_running(path: &Path, valid_len: u64) -> io::Result<()> {
    let f = OpenOptions::new().write(true).open(path)?;
    f.set_len(valid_len)?;
    f.sync_all()?;
    Ok(())
}

/// Open append handle for a running game's `.running` file.
pub struct Journal {
    game_id: u64,
    dir: PathBuf,
    file: File,
    committed_len: u64,
    hooks: Arc<dyn DiskHooks>,
}

impl Journal {
    /// Creates a new running file and writes its initial unit (header + starting state).
    pub fn create(
        dir: &Path,
        game_id: u64,
        initial_lines: &[Line],
        hooks: Arc<dyn DiskHooks>,
    ) -> io::Result<Self> {
        let path = running_path(dir, game_id);
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(true)
            .open(&path)?;
        let mut journal = Self {
            game_id,
            dir: dir.to_path_buf(),
            file,
            committed_len: 0,
            hooks,
        };
        if let Err(e) = journal.append_unit(initial_lines) {
            // Remove empty/partial file if creation failed cleanly (unless simulating a kill).
            if journal.committed_len == 0 && fs::metadata(&path).is_ok_and(|m| m.len() == 0) {
                let _ = fs::remove_file(&path);
            }
            return Err(e);
        }
        sync_dir(dir)?;
        Ok(journal)
    }

    /// Opens an existing running file already truncated to `committed_len`.
    pub fn open_existing(
        dir: &Path,
        game_id: u64,
        committed_len: u64,
        hooks: Arc<dyn DiskHooks>,
    ) -> io::Result<Self> {
        let path = running_path(dir, game_id);
        let mut file = OpenOptions::new().read(true).write(true).open(&path)?;
        file.set_len(committed_len)?;
        file.seek(SeekFrom::Start(committed_len))?;
        file.sync_all()?;
        Ok(Self {
            game_id,
            dir: dir.to_path_buf(),
            file,
            committed_len,
            hooks,
        })
    }

    /// Appends one action's lines as a single synced unit. If writing or syncing fails, cuts the
    /// file back to the last committed unit before returning the error.
    pub fn append_unit(&mut self, lines: &[Line]) -> io::Result<()> {
        let buf = encode_unit(lines)?;
        let plan = self.hooks.plan_unit_write(self.game_id, &buf);
        self.file.seek(SeekFrom::Start(self.committed_len))?;
        let write_result = match plan {
            WritePlan::Normal => self
                .file
                .write_all(&buf)
                .and_then(|()| self.file.sync_all()),
            WritePlan::FailAfterBytes(n) => {
                let n = n.min(buf.len());
                if n > 0 {
                    let _ = self.file.write_all(&buf[..n]);
                }
                Err(io::Error::other("injected write failure"))
            }
            WritePlan::KillAfterBytes(n) => {
                let n = n.min(buf.len());
                if n > 0 {
                    let _ = self.file.write_all(&buf[..n]);
                    let _ = self.file.sync_all();
                }
                // Deliberately do NOT truncate: simulates an abrupt process kill mid-write.
                return Err(io::Error::other("injected kill during write"));
            }
        };
        if let Err(err) = write_result {
            let _ = self.file.set_len(self.committed_len);
            let _ = self.file.seek(SeekFrom::Start(self.committed_len));
            let _ = self.file.sync_all();
            return Err(err);
        }
        self.committed_len += buf.len() as u64;
        Ok(())
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn hooks(&self) -> &Arc<dyn DiskHooks> {
        &self.hooks
    }
}

/// Compresses `lines` to a temporary `.game.gz.tmp`, renames it to `record::file(dir, id)`, and
/// removes `.running` and `.seats.json`. Safe to re-run after a crash at any step.
pub fn finish_ending(
    dir: &Path,
    game_id: u64,
    lines: &[Line],
    hooks: &dyn DiskHooks,
) -> io::Result<()> {
    let gz_path = record::file(dir, game_id);
    let tmp_path = gz_tmp_path(dir, game_id);

    // Step 2: write compressed record to temp file and sync.
    {
        let file = File::create(&tmp_path)?;
        let mut zip = GzEncoder::new(file, Compression::default());
        for (i, line) in lines.iter().enumerate() {
            let text = serde_json::to_string(line)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            writeln!(zip, "{text}")?;
            if i == 0 {
                zip.flush()?;
                hooks.on_end_step(game_id, EndStep::DuringGzTmp)?;
            }
        }
        let file = zip.finish()?;
        file.sync_all()?;
    }
    hooks.on_end_step(game_id, EndStep::WroteGzTmp)?;

    // Step 3: atomic rename to final `.game.gz` and sync directory.
    fs::rename(&tmp_path, &gz_path)?;
    sync_dir(dir)?;
    hooks.on_end_step(game_id, EndStep::RenamedGz)?;

    // Step 4: remove `.running` and `.seats.json` and sync directory.
    let run = running_path(dir, game_id);
    if run.exists() {
        fs::remove_file(&run)?;
    }
    sync_dir(dir)?;
    hooks.on_end_step(game_id, EndStep::RemovedRunning)?;

    let seats = seats_path(dir, game_id);
    if seats.exists() {
        fs::remove_file(&seats)?;
    }
    sync_dir(dir)?;
    Ok(())
}

/// Removes any orphaned `.tmp` files left in `dir` after recovery.
pub fn clean_tmp_files(dir: &Path) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        if let Some(name) = name.to_str()
            && name.ends_with(".tmp")
        {
            let _ = fs::remove_file(entry.path());
        }
    }
    Ok(())
}
