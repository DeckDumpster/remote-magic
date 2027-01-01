//! Live server for sharing a [`table::Table`] across two to four browser pages over WebSockets,
//! with durable per-action disk saving and crash recovery.

mod opening;
pub mod protocol;
mod room;
mod seed;
mod server;
pub mod store;
mod ws;

pub use server::{
    Config, Server, StartedTable, StartupReport, default_addr, parse_listen_addr, validate_loopback,
};
