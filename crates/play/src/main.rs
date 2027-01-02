//! Binary entrypoint for `crates/play`.
//!
//! Settings (command-line flags override environment variables):
//! - `--addr` / `PLAY_ADDR`: listen IP address (default `127.0.0.1`; beyond this machine only with
//!   sign-in)
//! - `--port` / `PLAY_PORT`: listen TCP port (default `8080`; `0` lets the OS pick a port)
//! - `--dir`  / `PLAY_DIR`:  folder for saved games (default `.runtime`)
//!
//! `PLAY_DECKDUMPSTER_URL` is the address of the deckdumpster the page reads a player's decks from.
//! Unset or empty: that part of the page is not shown.
//!
//! `PLAY_DRAFTING=off` turns drafting off: its addresses are `404` and its files are left alone.
//! Unset, empty or `on`, it is on.
//!
//! `PLAY_OIDC_*` are `dumpster-kit-oidc`'s sign-in settings. None of them set: no sign-in.

use std::env;
use std::path::PathBuf;
use std::process;

use play::{Config, Server, SignIn, parse_listen_addr};
use tokio::signal::unix::{SignalKind, signal};

#[tokio::main]
async fn main() {
    if let Err(err) = run().await {
        eprintln!("play: {err}");
        process::exit(1);
    }
}

async fn run() -> Result<(), String> {
    let mut host = env::var("PLAY_ADDR").unwrap_or_else(|_| "127.0.0.1".into());
    let mut port: u16 = match env::var("PLAY_PORT") {
        Ok(v) => v.parse().map_err(|_| format!("invalid PLAY_PORT: {v}"))?,
        Err(_) => 8080,
    };
    let mut dir = PathBuf::from(env::var("PLAY_DIR").unwrap_or_else(|_| ".runtime".into()));

    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--addr" => {
                host = args.next().ok_or("--addr requires a value")?;
            }
            "--port" => {
                let v = args.next().ok_or("--port requires a value")?;
                port = v.parse().map_err(|_| format!("invalid --port: {v}"))?;
            }
            "--dir" => {
                dir = PathBuf::from(args.next().ok_or("--dir requires a value")?);
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }

    let addr = parse_listen_addr(&host, port)?;
    let (server, report) = Server::open(Config {
        dir,
        sign_in: SignIn::from_env().await?,
        deckdumpster: deckdumpster(env::var("PLAY_DECKDUMPSTER_URL").unwrap_or_default())?,
        drafting: drafting(env::var("PLAY_DRAFTING").unwrap_or_default())?,
        ..Config::default()
    })?;
    let listener = server.bind(addr).await?;
    let local = listener.local_addr().map_err(|e| e.to_string())?;
    // Listened for before saying so. A container's first process that does not is not stopped by
    // these at all, and is killed only after a wait.
    let mut terminate = signal(SignalKind::terminate()).map_err(|e| e.to_string())?;
    let mut interrupt = signal(SignalKind::interrupt()).map_err(|e| e.to_string())?;
    println!(
        "listening on http://{local} (loaded {} tables)",
        report.loaded_tables
    );
    tokio::select! {
        served = server.serve(listener) => served,
        // At once, without waiting for a card lookup: a save survives being cut off.
        _ = terminate.recv() => process::exit(0),
        _ = interrupt.recv() => process::exit(0),
    }
}

fn drafting(set: String) -> Result<bool, String> {
    match set.trim() {
        "" | "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(format!("PLAY_DRAFTING is neither on nor off: {set}")),
    }
}

fn deckdumpster(set: String) -> Result<Option<String>, String> {
    let address = set.trim().trim_end_matches('/');
    if address.is_empty() {
        return Ok(None);
    }
    if !address.starts_with("http://") && !address.starts_with("https://") {
        return Err(format!("PLAY_DECKDUMPSTER_URL is not a web address: {set}"));
    }
    Ok(Some(address.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drafting_is_on_unless_set_off_and_any_other_word_is_refused() {
        for on in ["", "on", " on "] {
            assert_eq!(drafting(on.into()), Ok(true), "{on:?}");
        }
        assert_eq!(drafting("off".into()), Ok(false));
        assert!(drafting("false".into()).is_err());
    }
}
