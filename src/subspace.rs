//! Ready-made rules for the usual SubSpace matches.
//!
//! Each [`Mode`] has a [`Format`] for the [`engine`](crate::engine) and the
//! rules of a [`ladder`](crate::ladder). Take one, change what you like, or
//! describe your own with [`Mode::new`].
//!
//! ```
//! use match_engine::ladder::Ladder;
//! use match_engine::subspace;
//!
//! let duel = subspace::mode("eg-baseduel-4v4").unwrap();
//! assert_eq!(duel.format()?.sides().len(), 2);
//! let ladder = Ladder::new(duel.ladder_rules())?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! **What the rules are.** Duels use [`Glicko`](crate::skill::Glicko), which
//! places newcomers fastest there. Everything with teammates or many sides uses
//! [`OpenSkill`](crate::skill::OpenSkill). The margin counts where
//! there is one. These are choices, not results of live matches: once a ladder
//! has a few hundred, ask [`Ladder::review`](crate::ladder::Ladder::review).
//!
//! The names of zones and games belong to their communities. This library is
//! not theirs, and copies no settings from them.
#![forbid(unsafe_code)]

use crate::format::{Format, FormatError, SideSize};
use crate::ladder::LadderRules;
use crate::skill::{Mmr, Teammates};

/// A kind of match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mode {
    /// Short and without spaces, such as `svs-4v4`.
    pub key: String,
    /// For people.
    pub name: String,
    pub sides: usize,
    /// Fewest and most players of a side.
    pub least: usize,
    pub most: usize,
    /// What [`clearness`](crate::skill::clearness) should compare: lives left
    /// and lost, goals, rounds. Empty if there is nothing.
    pub margin: &'static str,
    /// Something each pilot did that wins matches, for
    /// [`Teammates`]. Empty if there is nothing.
    pub performance: &'static str,
}

impl Mode {
    /// Equal sides that start full. Anything else can be changed after it.
    pub fn new(key: &str, name: &str, sides: usize, players: usize) -> Self {
        Self {
            key: key.to_string(),
            name: name.to_string(),
            sides,
            least: players,
            most: players,
            margin: "",
            performance: "",
        }
    }

    /// The format with the name of the key.
    pub fn format(&self) -> Result<Format, FormatError> {
        let side = SideSize::between(self.least, self.most);
        Format::new(&self.key, &vec![side; self.sides], 0)
    }

    /// Ten placement matches, six ranks, and an MMR that fits the size.
    /// Teammates are compared once you report what they did, and not before.
    pub fn ladder_rules(&self) -> LadderRules {
        let is_duel = self.sides == 2 && self.most == 1;
        let mmr = if is_duel {
            Mmr::glicko()
        } else {
            Mmr::openskill()
        };
        let margin = if self.margin.is_empty() { 0.0 } else { 0.5 };
        let mut mmr = mmr.with_margin(margin);
        if !self.performance.is_empty() {
            mmr = mmr.with_teammates(Teammates::default());
        }
        LadderRules::new(mmr)
    }
}

/// Every mode that comes with the library.
pub fn modes() -> Vec<Mode> {
    let mut modes = Vec::new();
    let mut add = |key: &str, name: &str, sizes: &[usize], margin, performance| {
        for &size in sizes {
            modes.push(Mode {
                margin,
                performance: if size == 1 { "" } else { performance },
                ..Mode::new(
                    &format!("{key}-{size}v{size}"),
                    &format!("{name} {size}v{size}"),
                    2,
                    size,
                )
            });
        }
    };
    const LIVES: &str = "deaths of the two sides";
    const FOUGHT: &str = "kills and assists, with a little for time alive";
    const PLAYED: &str = "goals, assists, saves and steals, each for what it is worth";
    add("svs", "SVS", &[1, 2, 3, 4, 5], LIVES, FOUGHT);
    add(
        "tw-warbird",
        "Trench Wars Warbirds",
        &[1, 2, 4, 5],
        LIVES,
        FOUGHT,
    );
    add(
        "tw-javelin",
        "Trench Wars Javelins",
        &[1, 2, 4, 5],
        LIVES,
        FOUGHT,
    );
    add(
        "tw-basing",
        "Trench Wars Basing",
        &[5, 8],
        "time that each side held the flag",
        "",
    );
    add(
        "eg-baseduel",
        "Extreme Games Base Duel",
        &[1, 2, 4, 5, 10],
        "rounds won",
        FOUGHT,
    );
    add("eg-flags", "Extreme Games Flag Game", &[5, 10], "", "");
    add("pb", "Powerball", &[1, 2, 4, 5, 8, 16], "goals", PLAYED);
    add("hockey", "Hockey", &[2, 4, 6], "goals", PLAYED);
    modes.push(Mode {
        least: 4,
        margin: "goals",
        performance: PLAYED,
        ..Mode::new("hockey-pickup", "Hockey pick-up, 4 to 6 a side", 2, 6)
    });
    modes.push(Mode::new("ffa-8", "Free-for-all, 8 pilots", 8, 1));
    modes.push(Mode::new("ffa-16", "Free-for-all, 16 pilots", 16, 1));
    modes.push(Mode::new("koth-4x2", "King of the Hill, 4 pairs", 4, 2));
    modes
}

/// The mode with this key.
pub fn mode(key: &str) -> Option<Mode> {
    modes().into_iter().find(|m| m.key == key)
}
