//! Match formats as data.
//!
//! A [`Format`] names a kind of match and states its shape: how many sides,
//! how small and how large each side may be, how far apart the side sizes may
//! drift, and optionally how uneven the ratings may be. It is checked once,
//! when it is created, and cannot change afterwards. A new kind of match needs
//! a new `Format` value, not new engine code.
//!
//! ```
//! use match_engine::format::{Format, RelaxingLimit, SideSize};
//!
//! // Ten a side, able to start at seven a side, always equal numbers.
//! let ball_game = Format::equal_sides("ball-game", 2, 7, 10)?;
//! assert_eq!((ball_game.smallest_match(), ball_game.largest_match()), (14, 20));
//!
//! // One player against three to five.
//! let uneven = Format::new(
//!     "uneven-event",
//!     &[SideSize::exactly(1), SideSize::between(3, 5)],
//!     4,
//! )?
//! // Averages within 50 points at first, 10 more each second, never over 300.
//! .with_balance_limit(RelaxingLimit::new(50, 10, 300)?);
//! assert_eq!(uneven.largest_match(), 6);
//! # Ok::<(), match_engine::format::FormatError>(())
//! ```
#![forbid(unsafe_code)]

use crate::validate_id;

/// Fewest sides in a format.
pub const MIN_SIDES: usize = 2;
/// Most sides in a format.
pub const MAX_SIDES: usize = 16;
/// Most players on one side.
pub const MAX_SIDE_PLAYERS: usize = 32;
/// Most players in one match, counted with every side at its largest.
pub const MAX_MATCH_PLAYERS: usize = 64;

/// Patience of a format that does not set its own: two minutes.
pub const DEFAULT_PATIENCE_MS: u64 = 120_000;

/// Why a format was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatError {
    /// The name is empty, longer than 64 bytes, or has a control character.
    InvalidName,
    /// The number of sides is outside 2 to 16.
    SideCount { sides: usize },
    /// A side allows no players, more than 32, or a minimum above its maximum.
    SideSize { side: usize },
    /// The sides at their largest hold more than 64 players.
    TooManyPlayers { players: usize },
    /// No choice of side sizes satisfies the allowed size difference.
    ImpossibleSizes { smallest_possible_difference: usize },
    /// A relaxing limit has a ceiling below its starting value.
    CeilingBelowStart,
}

impl std::fmt::Display for FormatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidName => write!(f, "format name must be 1 to 64 bytes, no control codes"),
            Self::SideCount { sides } => write!(f, "{sides} sides; a format has 2 to 16"),
            Self::SideSize { side } => write!(f, "side {side} must allow 1 to 32 players"),
            Self::TooManyPlayers { players } => write!(f, "{players} players; at most 64"),
            Self::ImpossibleSizes {
                smallest_possible_difference,
            } => write!(
                f,
                "side sizes always differ by at least {smallest_possible_difference}"
            ),
            Self::CeilingBelowStart => write!(f, "limit ceiling is below its starting value"),
        }
    }
}

impl std::error::Error for FormatError {}

/// Smallest and largest number of players on one side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SideSize {
    /// Fewest players this side can start with.
    pub min: usize,
    /// Most players this side can hold.
    pub max: usize,
}

impl SideSize {
    /// A side that always has `players` players.
    pub const fn exactly(players: usize) -> Self {
        Self::between(players, players)
    }

    /// A side that may start with any number from `min` to `max`.
    pub const fn between(min: usize, max: usize) -> Self {
        Self { min, max }
    }
}

/// A limit in rating points that loosens as players wait.
///
/// It starts at `start`, grows by `points_per_sec` for each second waited
/// (whole points, rounded down) and never passes `ceiling`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelaxingLimit {
    start: u32,
    points_per_sec: u32,
    ceiling: u32,
}

impl RelaxingLimit {
    /// Refuses a ceiling below the start. A rate of zero never relaxes.
    pub fn new(start: u32, points_per_sec: u32, ceiling: u32) -> Result<Self, FormatError> {
        if ceiling < start {
            return Err(FormatError::CeilingBelowStart);
        }
        Ok(Self {
            start,
            points_per_sec,
            ceiling,
        })
    }

    /// A limit that never changes.
    pub const fn fixed(points: u32) -> Self {
        Self {
            start: points,
            points_per_sec: 0,
            ceiling: points,
        }
    }

    /// The limit in force after waiting `waited_ms`.
    pub fn after(&self, waited_ms: u64) -> u32 {
        let gained = u128::from(self.points_per_sec) * u128::from(waited_ms) / 1000;
        let limit = u128::from(self.start) + gained;
        limit.min(u128::from(self.ceiling)) as u32
    }

    /// Shortest wait after which the limit is at least `points`, or `None`
    /// when it never gets there.
    pub(crate) fn wait_until_allows(&self, points: u64) -> Option<u64> {
        if points <= u64::from(self.start) {
            return Some(0);
        }
        if points > u64::from(self.ceiling) || self.points_per_sec == 0 {
            return None;
        }
        Some(((points - u64::from(self.start)) * 1000).div_ceil(u64::from(self.points_per_sec)))
    }
}

/// A validated, immutable description of a kind of match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Format {
    name: String,
    sides: Vec<SideSize>,
    max_size_difference: usize,
    balance_limit: Option<RelaxingLimit>,
    spread_limit: Option<RelaxingLimit>,
    patience_ms: Option<u64>,
}

impl Format {
    /// Create a format with no rating limits and the default patience.
    ///
    /// `max_size_difference` is the largest allowed difference between the
    /// biggest and the smallest side of one match; zero means equal sides.
    pub fn new(
        name: &str,
        sides: &[SideSize],
        max_size_difference: usize,
    ) -> Result<Self, FormatError> {
        validate_id(name).map_err(|_| FormatError::InvalidName)?;
        if !(MIN_SIDES..=MAX_SIDES).contains(&sides.len()) {
            return Err(FormatError::SideCount { sides: sides.len() });
        }
        if let Some(side) = sides
            .iter()
            .position(|s| s.min == 0 || s.max > MAX_SIDE_PLAYERS || s.min > s.max)
        {
            return Err(FormatError::SideSize { side });
        }
        let players = sides.iter().map(|s| s.max).sum();
        if players > MAX_MATCH_PLAYERS {
            return Err(FormatError::TooManyPlayers { players });
        }
        let format = Self {
            name: name.to_string(),
            sides: sides.to_vec(),
            max_size_difference,
            balance_limit: None,
            spread_limit: None,
            patience_ms: Some(DEFAULT_PATIENCE_MS),
        };
        // Sizes can be chosen exactly when the largest minimum and the
        // smallest maximum are no further apart than the allowed difference.
        let smallest_possible_difference = format
            .largest_minimum()
            .saturating_sub(format.smallest_maximum());
        if smallest_possible_difference > max_size_difference {
            return Err(FormatError::ImpossibleSizes {
                smallest_possible_difference,
            });
        }
        Ok(format)
    }

    /// Create a format of `sides` alike sides that always have equal numbers,
    /// from `min` to `max` players each.
    pub fn equal_sides(
        name: &str,
        sides: usize,
        min: usize,
        max: usize,
    ) -> Result<Self, FormatError> {
        if !(MIN_SIDES..=MAX_SIDES).contains(&sides) {
            return Err(FormatError::SideCount { sides });
        }
        Self::new(name, &vec![SideSize::between(min, max); sides], 0)
    }

    /// Limit the gap between the strongest and weakest side averages.
    pub fn with_balance_limit(mut self, limit: RelaxingLimit) -> Self {
        self.balance_limit = Some(limit);
        self
    }

    /// Limit the difference between the highest and lowest rated player.
    pub fn with_spread_limit(mut self, limit: RelaxingLimit) -> Self {
        self.spread_limit = Some(limit);
        self
    }

    /// Set how long a group waits before serving it comes before a fuller
    /// match. Zero always serves the longest wait first.
    pub fn with_patience_ms(mut self, patience_ms: u64) -> Self {
        self.patience_ms = Some(patience_ms);
        self
    }

    /// Always prefer the fuller match, however long others have waited.
    ///
    /// With this, a group that only fits smaller matches can wait forever while
    /// fuller ones keep forming without it.
    pub fn without_patience(mut self) -> Self {
        self.patience_ms = None;
        self
    }

    /// The name given at creation.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The sides, in the order given at creation.
    pub fn sides(&self) -> &[SideSize] {
        &self.sides
    }

    /// Largest allowed difference between side sizes.
    pub fn max_size_difference(&self) -> usize {
        self.max_size_difference
    }

    /// The balance limit, if there is one.
    pub fn balance_limit(&self) -> Option<RelaxingLimit> {
        self.balance_limit
    }

    /// The spread limit, if there is one.
    pub fn spread_limit(&self) -> Option<RelaxingLimit> {
        self.spread_limit
    }

    /// The patience time, or `None` when it is turned off.
    pub fn patience_ms(&self) -> Option<u64> {
        self.patience_ms
    }

    /// Whether a group that has waited this long comes before a fuller match.
    pub(crate) fn out_of_patience(&self, waited_ms: u64) -> bool {
        self.patience_ms.is_some_and(|p| waited_ms >= p)
    }

    /// Fewest players with which a match can start.
    pub fn smallest_match(&self) -> usize {
        self.reachable_sides().iter().map(|s| s.min).sum()
    }

    /// Most players a match can have. This can be below the sum of the side
    /// maximums when the allowed size difference keeps a side from filling.
    pub fn largest_match(&self) -> usize {
        self.reachable_sides().iter().map(|s| s.max).sum()
    }

    /// The largest group that fits whole on some side.
    pub fn largest_group(&self) -> usize {
        self.reachable_sides()
            .iter()
            .map(|s| s.max)
            .max()
            .unwrap_or(0)
    }

    fn largest_minimum(&self) -> usize {
        self.sides.iter().map(|s| s.min).max().unwrap_or(0)
    }

    fn smallest_maximum(&self) -> usize {
        self.sides.iter().map(|s| s.max).min().unwrap_or(0)
    }

    /// Side sizes narrowed to those the allowed difference can ever reach.
    pub(crate) fn reachable_sides(&self) -> Vec<SideSize> {
        let floor = self
            .largest_minimum()
            .saturating_sub(self.max_size_difference);
        let roof = self
            .smallest_maximum()
            .saturating_add(self.max_size_difference);
        self.sides
            .iter()
            .map(|s| SideSize::between(s.min.max(floor), s.max.min(roof)))
            .collect()
    }

    /// Every number of players a match can have, largest first.
    pub(crate) fn match_sizes(&self) -> Vec<usize> {
        let mut possible = [false; MAX_MATCH_PLAYERS + 1];
        for smallest_side in 1..=MAX_SIDE_PLAYERS {
            let roof = smallest_side.saturating_add(self.max_size_difference);
            let (mut low, mut high, mut valid) = (0, 0, true);
            for side in &self.sides {
                let (min, max) = (side.min.max(smallest_side), side.max.min(roof));
                valid &= min <= max;
                low += min;
                high += max;
            }
            if valid {
                possible[low..=high].fill(true);
            }
        }
        (0..=MAX_MATCH_PLAYERS)
            .rev()
            .filter(|&n| possible[n])
            .collect()
    }
}
