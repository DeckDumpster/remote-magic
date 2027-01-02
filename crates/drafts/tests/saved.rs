//! Files as earlier versions of this program wrote them, which it must go on reading.

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use drafts::{Drafts, Host};
use tempfile::TempDir;

struct Then;

impl Host for Then {
    fn now(&self) -> Duration {
        Duration::from_secs(1_798_761_600)
    }

    fn seed(&self) -> u64 {
        1
    }

    fn token(&self) -> String {
        "a-token".into()
    }
}

#[test]
fn a_file_of_the_first_version_loads() {
    let dir = TempDir::new().unwrap();
    fs::create_dir(dir.path().join("drafts")).unwrap();
    let file = dir.path().join("drafts/00001.json");
    fs::write(&file, include_str!("version-1.json")).unwrap();
    let drafts = Drafts::open(dir.path().to_path_buf(), Arc::new(Then));
    assert_eq!(drafts.errors(), [] as [String; 0]);
    assert_eq!(drafts.count(), 1);
}
