//! Backups against stand-ins for the host: podman's volume, a bucket that `aws` fills and reads,
//! Pushover behind `curl`, and a clock the test sets. The games are the server's own files, and a
//! restored one is played on over a real socket.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use play::protocol::{ClientMsg, ServerMsg};
use play::store::{self, DiskHooks, EndStep, Journal, NoopHooks, SeatRecord, SeatsFile, WritePlan};
use play::{BROWSER_COOKIE, Config, Server, StartedTable, parse_listen_addr};
use play_deploy::Host;
use play_deploy::backup::{self, Source};
use record::{Player, State};
use table::{Action, PlayerChange, Table};
use tempfile::TempDir;
use tungstenite::client::IntoClientRequest;

struct Fake {
    volume: PathBuf,
    bucket: PathBuf,
    now: u64,
    upload_fails: bool,
    push_fails: bool,
    uploads: usize,
    /// What each push was told to send.
    pushes: Vec<String>,
    keys: u8,
}

fn after<'a>(args: &[&'a str], flag: &str) -> &'a str {
    args[args.iter().position(|a| *a == flag).unwrap() + 1]
}

impl Host for Fake {
    fn run(&mut self, program: &str, args: &[&str]) -> Result<String, String> {
        match (program, args) {
            ("podman", ["volume", "inspect", "play-data", ..]) => {
                return Ok(format!("{}\n", self.volume.display()));
            }
            ("aws", ["s3api", "put-object", ..]) => {
                assert_eq!(after(args, "--bucket"), "a-bucket");
                if self.upload_fails {
                    return Err("aws: no network".into());
                }
                let object = self.bucket.join(after(args, "--key"));
                assert!(!object.exists(), "a name is never used twice");
                fs::copy(after(args, "--body"), object).unwrap();
                self.uploads += 1;
            }
            ("aws", ["s3api", "list-objects-v2", ..]) => {
                let newest = self.objects().pop();
                return Ok(serde_json::to_string(&newest).unwrap());
            }
            ("aws", ["s3api", "get-object", .., file, "--no-cli-pager"]) => {
                fs::copy(self.bucket.join(after(args, "--key")), file).unwrap();
            }
            ("curl", _) => {
                assert!(!args.join(" ").contains("secret-"), "{args:?}");
                if self.push_fails {
                    return Err("curl: no answer".into());
                }
                self.pushes
                    .push(fs::read_to_string(after(args, "-K")).unwrap());
            }
            _ => panic!("no stand-in for {program} {args:?}"),
        }
        Ok(String::new())
    }

    fn pause(&mut self, _: Duration) {}

    fn random(&mut self) -> Result<[u8; 32], String> {
        self.keys += 1;
        Ok([self.keys; 32])
    }

    fn now(&self) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(self.now)
    }
}

impl Fake {
    fn objects(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.bucket)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

struct Site {
    dir: TempDir,
    host: Fake,
}

impl Site {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        for name in ["home/.config/pkdump", "volume/cards", "bucket"] {
            fs::create_dir_all(dir.path().join(name)).unwrap();
        }
        fs::write(
            dir.path().join("home/.config/pkdump/alerts.env"),
            "PUSHOVER_TOKEN=secret-token\nexport PUSHOVER_USER=\"secret-user\"\n",
        )
        .unwrap();
        fs::write(dir.path().join("volume/cards/answer.json"), "{}").unwrap();
        fs::write(dir.path().join("volume/healthz.tmp"), "ok").unwrap();
        let host = Fake {
            volume: dir.path().join("volume"),
            bucket: dir.path().join("bucket"),
            now: 1_798_761_600,
            upload_fails: false,
            push_fails: false,
            uploads: 0,
            pushes: Vec::new(),
            keys: 0,
        };
        Self { dir, host }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }

    fn backup(&mut self) -> Result<String, String> {
        let home = self.path("home");
        backup::run(&mut self.host, &home, "a-bucket")
    }

    fn check(&mut self) -> Result<String, String> {
        let home = self.path("home");
        backup::check(&mut self.host, &home)
    }

    /// The newest copy, restored into `into` and held against the volume.
    fn drill(&mut self, into: &str) -> Result<String, String> {
        let (into, volume) = (self.path(into), self.path("volume"));
        let source = Source::Newest("a-bucket".into());
        backup::drill(&mut self.host, &source, &into, Some(&volume))
    }
}

/// A draft's file, as the server writes one.
const DRAFT: &str = include_str!("../../drafts/tests/version-1.json");

fn draft(dir: &Path, number: u64, text: &str) {
    fs::create_dir_all(dir.join("drafts")).unwrap();
    fs::write(dir.join(format!("drafts/{number:05}.json")), text).unwrap();
}

/// A new game of two players in `dir`, written as the server writes one.
fn start(dir: &Path) -> StartedTable {
    let mut state = State::default();
    for (seat, name) in [(0, "Ann"), (1, "Cloud")] {
        let player = Player {
            name: name.into(),
            life: 40,
            out: false,
            counters: BTreeMap::new(),
            mana: BTreeMap::new(),
            facts: BTreeMap::new(),
        };
        state.players.insert(seat, player);
    }
    state.moment.active = Some(0);
    let config = Config {
        dir: dir.to_path_buf(),
        seed: Some(fs::read_dir(dir).unwrap().count() as u64),
        ..Config::default()
    };
    let (server, _) = Server::open(config).unwrap();
    server.create_started(state).unwrap()
}

/// The running game `id` as its table and the open file its actions go to.
fn resume(dir: &Path, id: u64, hooks: Arc<dyn DiskHooks>) -> (Table, Journal) {
    let loaded = store::read_running(&store::running_path(dir, id)).unwrap();
    let journal = Journal::open_existing(dir, id, loaded.valid_len, hooks).unwrap();
    (Table::from_lines(loaded.lines, 1).unwrap(), journal)
}

fn life(delta: i32) -> Action {
    Action::Player(PlayerChange::Life { seat: 1, delta })
}

/// Saves the end of game `id`, which is the first step of ending it.
fn save_end(dir: &Path, id: u64) -> Table {
    let (mut table, mut journal) = resume(dir, id, Arc::new(NoopHooks));
    table
        .end_if_saved(0, "won", |lines| journal.append_unit(lines))
        .unwrap();
    table
}

fn end(dir: &Path, id: u64) {
    let table = save_end(dir, id);
    store::finish_ending(dir, id, table.lines(), &NoopHooks).unwrap();
}

fn not_started(dir: &Path, id: u64) {
    let seats = SeatsFile {
        id,
        join_id: "waiting".into(),
        life: 40,
        seats: vec![SeatRecord {
            browsers: Vec::new(),
            chosen_name: false,
            joined: 0,
            seated: 1,
            seat: 0,
            name: "Ann".into(),
            person: "someone".into(),
            starter: false,
            deck: None,
        }],
        open_at: None,
        removed: Vec::new(),
        draft: None,
    };
    store::write_seats(dir, &seats).unwrap();
}

/// Serves `dir` and takes 3 life from seat 1 of `game`, from seat 0.
async fn play_on(dir: &Path, game: &StartedTable) {
    let config = Config {
        dir: dir.to_path_buf(),
        ..Config::default()
    };
    let (server, report) = Server::open(config).unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let listener = server
        .bind(parse_listen_addr("127.0.0.1", 0).unwrap())
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    let serving = tokio::spawn(server.serve(listener));
    let url = format!("ws://{addr}/api/tables/{}/ws", game.join_id);
    let mut request = url.into_client_request().unwrap();
    let cookie = format!("{BROWSER_COOKIE}={}", game.seats[0].1);
    request
        .headers_mut()
        .insert("cookie", cookie.parse().unwrap());
    tokio::task::spawn_blocking(move || {
        let (mut socket, _) = tungstenite::connect(request).unwrap();
        let mut next = move |send: Option<ClientMsg>| {
            if let Some(msg) = send {
                let text = serde_json::to_string(&msg).unwrap();
                socket.send(text.into()).unwrap();
            }
            let text = socket.read().unwrap().into_text().unwrap();
            serde_json::from_str::<ServerMsg>(&text).unwrap()
        };
        let ServerMsg::Snapshot { seq, .. } = next(None) else {
            panic!("no snapshot");
        };
        let act = ClientMsg::Act {
            id: 1,
            last_seq: seq,
            action: life(-3),
        };
        let mut said = next(Some(act));
        loop {
            if let ServerMsg::Reply { ok, reason, .. } = said {
                assert!(ok, "{reason:?}");
                break;
            }
            said = next(None);
        }
    })
    .await
    .unwrap();
    serving.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_drill_restores_the_same_games_and_the_running_one_goes_on() {
    let mut site = Site::new();
    let volume = site.path("volume");
    let running = start(&volume);
    let (mut table, mut journal) = resume(&volume, running.id, Arc::new(NoopHooks));
    table
        .act_if_saved(0, life(-5), |lines| journal.append_unit(lines))
        .unwrap()
        .unwrap();
    let finished = start(&volume);
    end(&volume, finished.id);
    not_started(&volume, 3);
    draft(&volume, 1, DRAFT);
    site.backup().unwrap();

    let said = site.drill("restored").unwrap();
    assert!(
        said.contains("1 running, 1 finished, 1 not started, 1 drafts"),
        "{said}"
    );
    let restored = site.path("restored");
    let mut names: Vec<String> = fs::read_dir(&restored)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "00001.running",
            "00001.seats.json",
            "00002.game.gz",
            "00003.seats.json",
            "drafts"
        ]
    );
    let record = |dir: &Path| record::load(&record::file(dir, finished.id)).unwrap();
    assert_eq!(record(&restored), record(&volume));

    play_on(&restored, &running).await;
    let (table, _) = resume(&restored, running.id, Arc::new(NoopHooks));
    assert_eq!(table.state().players[&1].life, 32);
}

#[test]
fn a_drill_fails_on_a_draft_that_is_missing_differs_or_is_damaged() {
    let mut site = Site::new();
    let volume = site.path("volume");
    draft(&volume, 1, DRAFT);
    site.backup().unwrap();

    draft(&volume, 1, &DRAFT.replace("\"Bo\"", "\"Cy\""));
    draft(&volume, 2, DRAFT);
    let failed = site.drill("behind").unwrap_err();
    assert!(failed.contains("draft 00001 differs"), "{failed}");
    assert!(failed.contains("draft 00002 is missing"), "{failed}");

    draft(&volume, 2, "not a draft");
    site.host.now += 1;
    site.backup().unwrap();
    let source = Source::Newest("a-bucket".into());
    let into = site.path("damaged");
    let failed = backup::drill(&mut site.host, &source, &into, None).unwrap_err();
    assert!(failed.contains("skips damaged games or drafts"), "{failed}");
}

#[test]
fn a_drill_fails_on_a_game_that_is_missing_differs_or_is_damaged() {
    let mut site = Site::new();
    let volume = site.path("volume");
    let game = start(&volume);
    site.backup().unwrap();

    let (mut table, mut journal) = resume(&volume, game.id, Arc::new(NoopHooks));
    table
        .act_if_saved(0, life(-1), |lines| journal.append_unit(lines))
        .unwrap()
        .unwrap();
    not_started(&volume, 2);
    let failed = site.drill("behind").unwrap_err();
    assert!(failed.contains("game 00001 differs"), "{failed}");
    assert!(
        failed.contains("game 00002 (not started) is missing"),
        "{failed}"
    );

    fs::write(volume.join("00002.seats.json"), "not a seats file").unwrap();
    site.backup().unwrap();
    // Without a reference, the server's own word is enough to fail.
    let source = Source::Newest("a-bucket".into());
    let into = site.path("damaged");
    let failed = backup::drill(&mut site.host, &source, &into, None).unwrap_err();
    assert!(failed.contains("skips damaged games"), "{failed}");

    let failed = backup::drill(&mut site.host, &source, &volume, None).unwrap_err();
    assert!(failed.contains("is not empty"), "{failed}");
}

/// Dies part way through saving an action.
struct CutOff;

impl DiskHooks for CutOff {
    fn plan_unit_write(&self, _: u64, unit: &[u8]) -> WritePlan {
        WritePlan::KillAfterBytes(unit.len() / 2)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_of_a_game_cut_off_mid_save_restores_to_one_that_goes_on() {
    let mut site = Site::new();
    let volume = site.path("volume");
    let game = start(&volume);
    let (mut table, mut journal) = resume(&volume, game.id, Arc::new(CutOff));
    let saved = table.act_if_saved(0, life(-5), |lines| journal.append_unit(lines));
    assert!(saved.is_err());
    site.backup().unwrap();

    site.drill("restored").unwrap();
    let restored = site.path("restored");
    play_on(&restored, &game).await;
    let (table, _) = resume(&restored, game.id, Arc::new(NoopHooks));
    assert_eq!(table.state().players[&1].life, 37);
}

struct DieAt(EndStep);

impl DiskHooks for DieAt {
    fn on_end_step(&self, _: u64, step: EndStep) -> io::Result<()> {
        match step == self.0 {
            true => Err(io::Error::other("killed")),
            false => Ok(()),
        }
    }
}

#[test]
fn a_copy_taken_at_any_step_of_ending_restores_the_finished_game() {
    for step in [
        EndStep::WroteEndLine,
        EndStep::DuringGzTmp,
        EndStep::WroteGzTmp,
        EndStep::RenamedGz,
        EndStep::RemovedRunning,
    ] {
        let mut site = Site::new();
        let volume = site.path("volume");
        let game = start(&volume);
        let table = save_end(&volume, game.id);
        if step != EndStep::WroteEndLine {
            store::finish_ending(&volume, game.id, table.lines(), &DieAt(step)).unwrap_err();
        }
        site.backup().unwrap();
        let said = site.drill("restored").unwrap();
        assert!(said.contains("0 running, 1 finished"), "{step:?}: {said}");
        let restored = record::load(&record::file(&site.path("restored"), game.id));
        assert_eq!(restored.unwrap(), table.lines(), "{step:?}");
    }
}

#[test]
fn a_game_that_ends_while_it_is_being_copied_is_in_the_copy() {
    for after in [".running", ".seats.json"] {
        let site = Site::new();
        let volume = site.path("volume");
        let game = start(&volume);
        let files = backup::copy_games(&volume, &mut |kind| {
            if kind == after {
                end(&volume, game.id);
            }
        });
        let names: Vec<String> = files.unwrap().into_keys().collect();
        assert_eq!(names, ["00001.game.gz"], "ended after {after}");
    }
    // Gone before it could be read: its record is found after.
    let site = Site::new();
    let volume = site.path("volume");
    let game = start(&volume);
    let table = save_end(&volume, game.id);
    let die = DieAt(EndStep::RenamedGz);
    store::finish_ending(&volume, game.id, table.lines(), &die).unwrap_err();
    fs::remove_file(store::running_path(&volume, game.id)).unwrap();
    let files = backup::copy_games(&volume, &mut |_| {}).unwrap();
    assert!(files.keys().eq(["00001.game.gz"]));
}

#[test]
fn nothing_is_uploaded_until_a_game_changes() {
    let mut site = Site::new();
    let volume = site.path("volume");
    site.backup().unwrap();
    assert_eq!(site.host.uploads, 1);
    site.host.now += 7200;
    let said = site.backup().unwrap();
    assert!(said.contains("no game has changed"), "{said}");
    assert_eq!(site.host.uploads, 1);
    // A good run all the same.
    site.check().unwrap();

    not_started(&volume, 1);
    site.backup().unwrap();
    assert_eq!(site.host.uploads, 2);
    let names = site.host.objects();
    assert!(names[0].starts_with("play-20270101T000000Z-"), "{names:?}");
    assert!(names[1].starts_with("play-20270101T020000Z-"), "{names:?}");
}

#[test]
fn an_old_or_missing_good_run_alarms_once_and_recovers_once() {
    let mut site = Site::new();
    site.host.upload_fails = true;
    site.backup().unwrap_err();
    site.check().unwrap_err();
    site.check().unwrap_err();
    assert_eq!(site.host.pushes.len(), 1);
    let alarm = &site.host.pushes[0];
    for field in [
        "form-string = \"token=secret-token\"",
        "form-string = \"user=secret-user\"",
        "ALARM",
        "ever succeeded",
    ] {
        assert!(alarm.contains(field), "{field}: {alarm}");
    }

    site.host.upload_fails = false;
    site.backup().unwrap();
    site.check().unwrap();
    site.check().unwrap();
    assert_eq!(site.host.pushes.len(), 2);
    assert!(site.host.pushes[1].contains("RECOVERED"));

    // An hour on, with every upload failing since, it is old.
    site.host.upload_fails = true;
    not_started(&site.path("volume"), 1);
    site.host.now += 3600;
    site.backup().unwrap_err();
    site.check().unwrap();
    site.host.now += 60;
    let failed = site.check().unwrap_err();
    assert!(failed.contains("61 minutes old"), "{failed}");
    site.check().unwrap_err();
    assert_eq!(site.host.pushes.len(), 3);
}

#[test]
fn a_push_that_fails_is_tried_again_at_the_next_check() {
    let mut site = Site::new();
    site.host.push_fails = true;
    site.check().unwrap_err();
    site.host.push_fails = false;
    site.check().unwrap_err();
    assert_eq!(site.host.pushes.len(), 1);

    site.backup().unwrap();
    site.host.push_fails = true;
    site.check().unwrap_err();
    site.host.push_fails = false;
    site.check().unwrap();
    assert!(site.host.pushes[1].contains("RECOVERED"));

    // With no credentials it reaches nobody, and says so instead of counting it as sent.
    fs::remove_file(site.path("home/.config/pkdump/alerts.env")).unwrap();
    site.host.now += 7200;
    let failed = site.check().unwrap_err();
    assert!(failed.contains("reached nobody"), "{failed}");
    assert!(!site.path("home/.local/state/play/alarm").exists());
}

#[test]
fn the_drill_takes_a_file_as_well_as_the_newest() {
    let mut site = Site::new();
    not_started(&site.path("volume"), 1);
    site.backup().unwrap();
    let object = site.path("bucket").join(&site.host.objects()[0]);
    let into = site.path("restored");
    let said = backup::drill(&mut site.host, &Source::File(object), &into, None);
    assert!(said.unwrap().contains("1 not started"));
}
