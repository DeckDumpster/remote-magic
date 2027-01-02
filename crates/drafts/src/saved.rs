//! Drafts on disk: one file each, `drafts/{number:05}.json`, which holds all there is of it.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use draft::{Seat, booster, packs};
use serde::{Deserialize, Serialize};

use crate::cube::Cube;

/// The version this program writes. It reads every version up to this one.
pub const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct File {
    pub version: u32,
    /// What the draft's link names it by.
    pub id: String,
    /// When a seat was last taken, left or freed, or a move made, in seconds since 1970.
    pub touched: u64,
    /// When the draft was started, in seconds since 1970. A file saved before this was kept has
    /// none, and reads as 0.
    #[serde(default)]
    pub made: u64,
    pub cube: Cube,
    pub seats: Vec<SeatRecord>,
    pub draft: Draft,
    /// The id of the draft the host started again from this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

/// The rules' state, of whichever kind of draft it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Draft {
    Packs(packs::Draft),
    Booster(booster::Draft),
}

impl Draft {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Packs(_) => "packs",
            Self::Booster(d) if d.settings().picks == 2 => "pick2",
            Self::Booster(_) => "booster",
        }
    }

    pub fn players(&self) -> u8 {
        match self {
            Self::Packs(d) => d.settings().seats,
            Self::Booster(d) => d.settings().seats,
        }
    }

    pub fn is_started(&self) -> bool {
        match self {
            Self::Packs(d) => d.is_started(),
            Self::Booster(d) => d.is_started(),
        }
    }

    pub fn is_over(&self) -> bool {
        match self {
            Self::Packs(d) => d.is_over(),
            Self::Booster(d) => d.is_over(),
        }
    }

    pub fn has_moved(&self, seat: Seat) -> bool {
        match self {
            Self::Packs(d) => d.has_moved(seat),
            Self::Booster(d) => d.has_moved(seat),
        }
    }

    pub fn waiting(&self) -> Vec<Seat> {
        match self {
            Self::Packs(d) => d.waiting(),
            Self::Booster(d) => d.waiting(),
        }
    }

    pub fn fill(&mut self) {
        match self {
            Self::Packs(d) => d.fill(),
            Self::Booster(d) => d.fill(),
        }
    }

    pub fn vacate(&mut self) {
        match self {
            Self::Packs(d) => d.vacate(),
            Self::Booster(d) => d.vacate(),
        }
    }

    pub fn is_sound(&self, cube: &Cube) -> bool {
        match self {
            Self::Packs(d) => d.is_sound(),
            Self::Booster(d) => d.is_sound(cube.cards.len()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeatRecord {
    pub seat: Seat,
    pub name: String,
    /// Who holds the seat, as for a table.
    pub person: String,
    /// With sign-in, the browsers that show this seat.
    pub browsers: Vec<String>,
}

pub fn folder(dir: &Path) -> PathBuf {
    dir.join("drafts")
}

fn path(dir: &Path, number: u64) -> PathBuf {
    folder(dir).join(format!("{number:05}.json"))
}

/// Every draft's file under the data folder `dir`, by its number.
pub fn paths(dir: &Path) -> io::Result<Vec<(u64, PathBuf)>> {
    let entries = match fs::read_dir(folder(dir)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut found = Vec::new();
    for entry in entries {
        let path = entry?.path();
        let name = path.file_name().and_then(|name| name.to_str());
        let number = name.and_then(|name| name.strip_suffix(".json"));
        if let Some(number) = number.and_then(|n| n.parse().ok()) {
            found.push((number, path));
        }
    }
    found.sort();
    Ok(found)
}

/// Reads one draft, changing nothing.
pub fn read(path: &Path) -> Result<File, String> {
    #[derive(Deserialize)]
    struct Versioned {
        version: u32,
    }
    let said = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let bytes = fs::read(path).map_err(|e| said(&e))?;
    let Versioned { version } = serde_json::from_slice(&bytes).map_err(|e| said(&e))?;
    if version > VERSION {
        return Err(said(&format!(
            "version {version} is newer than this program"
        )));
    }
    let file: File = serde_json::from_slice(&bytes).map_err(|e| said(&e))?;
    let players = file.draft.players();
    if !file.draft.is_sound(&file.cube) || file.seats.iter().any(|s| s.seat >= players) {
        return Err(said(&"no draft can stand like this"));
    }
    Ok(file)
}

pub(crate) fn write(dir: &Path, number: u64, file: &File) -> io::Result<()> {
    let folder = folder(dir);
    if !folder.is_dir() {
        fs::create_dir_all(&folder)?;
        sync_dir(dir)?;
    }
    let bytes =
        serde_json::to_vec(file).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    replace(&path(dir, number), &bytes)
}

pub(crate) fn remove(dir: &Path, number: u64) -> io::Result<()> {
    fs::remove_file(path(dir, number))?;
    sync_dir(&folder(dir))
}

/// Writes `bytes` to `path` so that it holds either what it did or all of them: a temporary file
/// beside it, synced, renamed over it, and the folder synced.
pub fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    {
        let mut file = fs::File::create(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    fs::rename(&temporary, path)?;
    sync_dir(path.parent().unwrap_or(Path::new(".")))
}

pub fn sync_dir(dir: &Path) -> io::Result<()> {
    fs::File::open(dir)?.sync_all()
}
