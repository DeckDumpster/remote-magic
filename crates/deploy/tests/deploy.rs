//! A deploy against a stand-in for the host: its name, systemctl, podman and curl. The stand-in
//! runs whatever program the installed unit names, and one that says `broken` does not answer.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use play_deploy::{Host, deploy};
use tempfile::TempDir;

struct Fake {
    home: PathBuf,
    name: &'static str,
    user: &'static str,
    /// The units as `daemon-reload` last read them.
    loaded: Vec<(String, String)>,
    /// Each running service and the unit text it was started from.
    running: Vec<(String, String)>,
    said: Vec<String>,
    keys: u8,
}

impl Fake {
    fn new(home: &Path) -> Self {
        Self {
            home: home.into(),
            name: "ubuntu-mini-0",
            user: "ryangantt",
            loaded: Vec::new(),
            running: Vec::new(),
            said: Vec::new(),
            keys: 0,
        }
    }

    fn units(&self) -> PathBuf {
        self.home.join(".config/containers/systemd")
    }

    fn unit_of(&self, service: &str) -> Option<String> {
        let name = format!("{}.container", service.strip_suffix(".service")?);
        let found = self.loaded.iter().find(|(n, _)| *n == name);
        found.map(|(_, text)| text.clone())
    }

    fn running(&self, service: &str) -> Option<&str> {
        let found = self.running.iter().find(|(n, _)| n == service);
        found.map(|(_, text)| text.as_str())
    }

    /// What the running `play` was started from.
    fn program(&self) -> String {
        let unit = self.running("play.service").expect("play is not running");
        let mount = unit
            .lines()
            .find_map(|l| l.strip_suffix(":/usr/local/bin/play:ro"));
        fs::read_to_string(mount.unwrap().strip_prefix("Volume=").unwrap()).unwrap()
    }

    fn restarts(&self) -> usize {
        self.said.iter().filter(|s| s.contains(" restart ")).count()
    }
}

impl Host for Fake {
    fn run(&mut self, program: &str, args: &[&str]) -> Result<String, String> {
        self.said.push(format!("{program} {}", args.join(" ")));
        match (program, args) {
            ("hostname", _) => return Ok(format!("{}\n", self.name)),
            ("id", _) => return Ok(format!("{}\n", self.user)),
            ("podman", _) => {}
            ("systemctl", ["--user", "daemon-reload"]) => {
                self.loaded = match fs::read_dir(self.units()) {
                    Ok(dir) => dir
                        .map(|e| {
                            let path = e.unwrap().path();
                            let name = path.file_name().unwrap().to_string_lossy().into_owned();
                            (name, fs::read_to_string(path).unwrap())
                        })
                        .collect(),
                    Err(_) => Vec::new(),
                };
            }
            ("systemctl", ["--user", verb, service]) => {
                if *verb == "start" && self.running(service).is_some() {
                    return Ok(String::new());
                }
                self.running.retain(|(n, _)| n != service);
                if *verb != "stop" {
                    let unit = self.unit_of(service).ok_or("no such unit")?;
                    self.running.push((service.to_string(), unit));
                }
            }
            ("curl", _) => {
                assert_eq!(args.last(), Some(&"http://127.0.0.1:8795/healthz"));
                if self.running("play.service").is_none() || self.program() == "broken" {
                    return Err("curl: no answer".into());
                }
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
}

const SETTINGS: &str = "PLAY_OIDC_ISSUER=https://id.gantt.pub
PLAY_OIDC_CLIENT_ID=an-id
PLAY_OIDC_CLIENT_SECRET=a-secret
PLAY_OIDC_REDIRECT_URL=https://play.dumpster.cards/auth/callback
PLAY_OIDC_REQUIRED_GROUP=magic-users
";

struct Site {
    home: TempDir,
    host: Fake,
}

impl Site {
    fn new() -> Self {
        let home = TempDir::new().unwrap();
        let config = home.path().join(".config/play");
        fs::create_dir_all(&config).unwrap();
        fs::write(config.join("play.env"), SETTINGS).unwrap();
        fs::write(config.join("cloudflared.env"), "TUNNEL_TOKEN=a-token\n").unwrap();
        let host = Fake::new(home.path());
        Self { home, host }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.home.path().join(rel)
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.path(rel)).unwrap()
    }

    fn unit(&self, name: &str) -> String {
        self.read(&format!(".config/containers/systemd/{name}"))
    }

    fn deploy(&mut self, program: &str) -> Result<String, String> {
        self.run(program, None)
    }

    fn run(&mut self, program: &str, number: Option<u64>) -> Result<String, String> {
        let binary = self.path("built");
        fs::write(&binary, program).unwrap();
        deploy(&mut self.host, self.home.path(), &binary, number)
    }
}

#[test]
fn the_units_listen_on_loopback_keep_the_games_and_restart_and_start_at_boot() {
    let mut site = Site::new();
    site.deploy("one").unwrap();

    let play = site.unit("play.container");
    assert!(
        play.contains("\nPublishPort=127.0.0.1:8795:8080\n"),
        "{play}"
    );
    assert_eq!(play.matches("PublishPort=").count(), 1);
    assert!(play.contains("\nVolume=play-data.volume:/data\n"), "{play}");
    assert!(
        site.unit("play-data.volume")
            .contains("VolumeName=play-data")
    );
    let tunnel = site.unit("cloudflared-play.container");
    for unit in [&play, &tunnel] {
        assert!(unit.contains("\nRestart=always\n"), "{unit}");
        assert!(unit.contains("\nStartLimitIntervalSec=0\n"), "{unit}");
        assert!(unit.contains("\nWantedBy=default.target\n"), "{unit}");
        assert!(!unit.contains('@') || unit.contains("@sha256:"), "{unit}");
        assert!(!unit.contains("a-secret") && !unit.contains("a-token"));
    }
    assert_eq!(site.host.program(), "one");
    assert!(site.host.running("cloudflared-play.service").is_some());
}

#[test]
fn another_host_or_user_is_refused_before_anything_is_touched() {
    for (name, user, said) in [
        ("laptop", "ryangantt", "refusing to run on 'laptop'"),
        ("ubuntu-mini-0", "root", "run as user ryangantt"),
    ] {
        let mut site = Site::new();
        (site.host.name, site.host.user) = (name, user);
        let refused = site.deploy("one").unwrap_err();
        assert!(refused.contains(said), "{refused}");
        assert!(!site.path(".config/containers").exists());
        assert!(!site.path(".local").exists());
        assert_eq!(site.read(".config/play/play.env"), SETTINGS);
    }
}

#[test]
fn the_same_thing_again_restarts_nothing_and_keeps_the_cookie_key_and_the_games() {
    let mut site = Site::new();
    site.deploy("one").unwrap();
    let env = site.read(".config/play/play.env");
    let key = format!("PLAY_OIDC_COOKIE_KEY={}\n", "01".repeat(32));
    assert_eq!(env, format!("{SETTINGS}{key}"));
    let volume = site.unit("play-data.volume");
    let restarts = site.host.restarts();

    assert_eq!(site.deploy("one").unwrap(), "nothing changed");
    assert_eq!(site.host.restarts(), restarts);
    assert_eq!(site.read(".config/play/play.env"), env);

    site.deploy("two").unwrap();
    assert_eq!(site.host.program(), "two");
    // Only play: the tunnel is as it was.
    assert_eq!(site.host.restarts(), restarts + 1);
    assert_eq!(site.read(".config/play/play.env"), env);
    assert_eq!(site.unit("play-data.volume"), volume);
    assert!(site.host.said.iter().all(|s| !s.contains("volume")));
    let kept = fs::read_dir(site.path(".local/lib/play")).unwrap().count();
    assert_eq!(kept, 1, "old programs are cleared away");
}

#[test]
fn a_changed_setting_is_deployed() {
    let mut site = Site::new();
    site.deploy("one").unwrap();
    let env = site.path(".config/play/cloudflared.env");
    fs::write(&env, "TUNNEL_TOKEN=another\n").unwrap();
    assert!(site.deploy("one").unwrap().starts_with("deployed"));
    let unit = site.host.running("cloudflared-play.service").unwrap();
    let named = unit
        .lines()
        .find_map(|l| l.strip_prefix("EnvironmentFile="));
    let named = Path::new(named.unwrap());
    assert_eq!(fs::read_to_string(named).unwrap(), "TUNNEL_TOKEN=another\n");
    for file in [&env, named] {
        let mode = fs::metadata(file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "{}", file.display());
    }
}

#[test]
fn a_version_that_does_not_answer_is_rolled_back() {
    let mut site = Site::new();
    site.deploy("one").unwrap();
    let was = site.unit("play.container");

    let failed = site.deploy("broken").unwrap_err();
    assert!(failed.contains("the old one is running again"), "{failed}");
    assert_eq!(site.host.program(), "one");
    assert_eq!(site.unit("play.container"), was);
    // It is tried again, not taken for deployed.
    assert!(site.deploy("broken").is_err());
}

#[test]
fn a_first_version_that_does_not_answer_is_stopped_and_gets_no_tunnel() {
    let mut site = Site::new();
    let failed = site.deploy("broken").unwrap_err();
    assert!(failed.contains("no older one"), "{failed}");
    assert!(site.host.running.is_empty());
    assert!(
        !site
            .path(".config/containers/systemd/play.container")
            .exists()
    );
}

#[test]
fn each_missing_setting_is_named_and_nothing_starts() {
    let mut site = Site::new();
    fs::remove_file(site.path(".config/play/play.env")).unwrap();
    fs::remove_file(site.path(".config/play/cloudflared.env")).unwrap();
    let failed = site.deploy("one").unwrap_err();
    for name in [
        "PLAY_OIDC_ISSUER",
        "PLAY_OIDC_CLIENT_ID",
        "PLAY_OIDC_CLIENT_SECRET",
        "PLAY_OIDC_REDIRECT_URL",
        "PLAY_OIDC_REQUIRED_GROUP",
        "TUNNEL_TOKEN",
    ] {
        assert!(failed.contains(name), "{name}: {failed}");
    }
    assert!(site.host.running.is_empty());
}

#[test]
fn a_run_that_finishes_late_does_not_put_an_older_version_back() {
    let mut site = Site::new();
    site.run("two", Some(8)).unwrap();
    let said = site.run("one", Some(7)).unwrap();
    assert!(said.contains("run 8 is deployed"), "{said}");
    assert_eq!(site.host.program(), "two");
    // The same run again is not late.
    assert_eq!(site.run("two", Some(8)).unwrap(), "nothing changed");
}
