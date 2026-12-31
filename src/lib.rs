//! Matchmaking and match coordination for multiplayer games.
//!
//! Start with [`engine`]: one [`Engine`](engine::Engine) takes players from a
//! queue to a settled result, for any kind of match that a
//! [`Format`](format::Format) can describe.
//!
//! The parts can also be used alone:
//!
//! - [`mod@format`] describes a kind of match;
//! - [`formation`] decides who plays whom, now or a little later;
//! - [`conduct`] keeps track of broken commitments;
//! - [`ratings`] changes ratings after a result;
//! - [`skill`] is an MMR: Elo, Glicko, OpenSkill or your own, for any teams;
//! - [`ladder`] keeps players, records, ranks, seasons and leaderboards;
//! - [`teams`] makes two even teams out of whoever is there;
//! - [`subspace`] has ready-made rules for the usual SubSpace matches.
//!
//! The library has no dependencies, reads no clock, uses no randomness and
//! does no input or output. The same calls give the same answers, except that
//! an MMR may differ in the last digits between platforms.
#![forbid(unsafe_code)]

pub mod conduct;
pub mod engine;
pub mod format;
pub mod formation;
pub mod ladder;
pub mod ratings;
pub mod skill;
pub mod subspace;
pub mod teams;

mod search;

struct InvalidId;

/// Every id and name: 1 to 64 bytes of UTF-8 without control characters.
fn validate_id(id: &str) -> Result<(), InvalidId> {
    if id.is_empty() || id.len() > 64 || id.chars().any(char::is_control) {
        return Err(InvalidId);
    }
    Ok(())
}

/// Compiles and runs the quick start of the README.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

/// Compiles and runs the examples of the MMR guide.
#[cfg(doctest)]
#[doc = include_str!("../docs/mmr.md")]
struct MmrGuide;
