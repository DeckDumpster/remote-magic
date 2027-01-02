//! The rules of drafting from a cube: for each kind of draft a state, a move by a seat, and what a
//! seat may see. No clock, network, files or page is in it, and chance comes in as a seed.

pub mod booster;
pub mod chance;
pub mod packs;

/// A place at the draft, from 0. The host's is 0.
pub type Seat = u8;
