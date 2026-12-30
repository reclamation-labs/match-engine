//! Results and what they do to ratings, for 2 to 16 sides of any size.
//!
//! # The rule
//!
//! Both built-in models treat a match as a set of duels between sides. Every
//! pair of sides exchanges a whole number of points: what one side's members
//! gain, the other side's members lose. With `n` sides each pair is worth
//! `1 / (n - 1)` of a two-sided match, so a match of many sides moves ratings
//! about as far as a duel does. Each pair is rounded on its own, so the total
//! can be somewhat more or less than in a duel. Every member of a side gets the
//! same change, the sum of its exchanges.
//!
//! - [`fixed_step`]: the better placed side of a pair gains the step's share,
//!   rounded to the nearest point and never less than one, unless the step is
//!   zero. A small step therefore adds up to more than itself when there are
//!   many sides. A tie changes nothing.
//! - [`elo`]: the change is `32 / (n - 1) * (score - expected)`, rounded to the
//!   nearest point. The score is 1, one half or 0. The expected score comes
//!   from the difference between the side averages, 400 points being odds of
//!   ten to one.
//!
//! It follows that the changes of the sides add up to zero, that swapping two
//! sides swaps their changes, and that points are neither made nor lost when
//! all sides are the same size, unless a rating reaches the limit of `i32`.
//!
//! **Unequal sides.** The models compare averages and know nothing about being
//! outnumbered. A lone player and a team with the same average are expected to
//! be equal. The members of both sides move by the same amount, so the total of
//! all ratings changes when the sides differ in size. Leave such formats
//! unrated or supply a model of your own if that matters.
//!
//! These are simple, transparent baselines. They are not calibrated for any
//! game and do not estimate how certain a rating is.
#![forbid(unsafe_code)]

use crate::format::{MAX_SIDE_PLAYERS, MAX_SIDES, MIN_SIDES};

/// Points at stake for each player in a two-sided [`elo`] match.
pub const ELO_K: u32 = 32;

/// The order in which the sides of a match finished, with ties allowed.
///
/// Only the order counts: places 1, 1, 3 and places 1, 1, 2 are the same
/// ranking, and are equal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ranking {
    places: Vec<u32>,
}

/// A ranking needs 2 to 16 sides, and a winner who is one of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidRanking;

impl std::fmt::Display for InvalidRanking {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "a ranking needs 2 to 16 sides and a winner among them")
    }
}

impl std::error::Error for InvalidRanking {}

impl Ranking {
    /// One place for each side, in the order of the sides. The lowest number is
    /// best and equal numbers are ties.
    pub fn from_places(places: &[u32]) -> Result<Self, InvalidRanking> {
        if !(MIN_SIDES..=MAX_SIDES).contains(&places.len()) {
            return Err(InvalidRanking);
        }
        let mut distinct = places.to_vec();
        distinct.sort_unstable();
        distinct.dedup();
        Ok(Self {
            places: places
                .iter()
                .map(|place| distinct.partition_point(|d| d < place) as u32 + 1)
                .collect(),
        })
    }

    /// The side at index `winner` first, all others tied behind it.
    pub fn winner(winner: usize, sides: usize) -> Result<Self, InvalidRanking> {
        if winner >= sides || sides > MAX_SIDES {
            return Err(InvalidRanking);
        }
        let places: Vec<u32> = (0..sides).map(|s| 1 + u32::from(s != winner)).collect();
        Self::from_places(&places)
    }

    /// All sides tied.
    pub fn draw(sides: usize) -> Result<Self, InvalidRanking> {
        Self::from_places(&vec![1; sides.min(MAX_SIDES + 1)])
    }

    /// The place of each side, from 1, without gaps.
    pub fn places(&self) -> &[u32] {
        &self.places
    }
}

/// A rating model could not work out new ratings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RatingModelFailure;

/// A rating function: the ratings of each side's players and the ranking go
/// in, new ratings in the same shape come out.
///
/// It must give the same answer for the same input, finish quickly and have no
/// side effects. The engine cannot check that.
pub type RatingModel = fn(&[Vec<i32>], &Ranking) -> Result<Vec<Vec<i32>>, RatingModelFailure>;

/// Move ratings by a fixed step. See the [module documentation](self).
pub fn fixed_step(
    sides: &[Vec<i32>],
    ranking: &Ranking,
    step: u32,
) -> Result<Vec<Vec<i32>>, RatingModelFailure> {
    let share = match sides.len().saturating_sub(1) as u64 {
        0 => return Err(RatingModelFailure),
        _ if step == 0 => 0,
        others => ((u64::from(step) + others / 2) / others).max(1) as i64,
    };
    exchange(sides, ranking, |a, b| match a.1.cmp(&b.1) {
        std::cmp::Ordering::Less => share,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => -share,
    })
}

/// Move ratings by the difference between the result and what the averages
/// predicted. See the [module documentation](self).
pub fn elo(sides: &[Vec<i32>], ranking: &Ranking) -> Result<Vec<Vec<i32>>, RatingModelFailure> {
    let stake = f64::from(ELO_K) / (sides.len().max(2) - 1) as f64;
    exchange(sides, ranking, |a, b| {
        let gap = average_gap(a.0, b.0);
        // Rounded as the stronger side sees it, so that swapping the sides
        // swaps the result even on a rounding boundary.
        let (ahead, sign) = if gap >= 0.0 {
            (a.1.cmp(&b.1), 1)
        } else {
            (b.1.cmp(&a.1), -1)
        };
        let upset = weaker_expectation(gap.abs());
        let change = match ahead {
            std::cmp::Ordering::Less => upset,
            std::cmp::Ordering::Equal => upset - 0.5,
            std::cmp::Ordering::Greater => upset - 1.0,
        };
        sign * (stake * change).round() as i64
    })
}

/// Expected score of side `a` against side `b`, from their average ratings.
/// Each side needs 1 to 32 players; the sizes may differ.
pub fn expected_score(a: &[i32], b: &[i32]) -> Result<f64, RatingModelFailure> {
    if !side_allowed(a) || !side_allowed(b) {
        return Err(RatingModelFailure);
    }
    let gap = average_gap(a, b);
    let lower = weaker_expectation(gap.abs());
    Ok(if gap >= 0.0 { 1.0 - lower } else { lower })
}

fn side_allowed(side: &[i32]) -> bool {
    (1..=MAX_SIDE_PLAYERS).contains(&side.len())
}

fn average_gap(a: &[i32], b: &[i32]) -> f64 {
    let sum = |side: &[i32]| side.iter().map(|&r| i64::from(r)).sum::<i64>();
    let (na, nb) = (a.len() as i64, b.len() as i64);
    (sum(a) * nb - sum(b) * na) as f64 / (na * nb) as f64
}

fn weaker_expectation(gap: f64) -> f64 {
    // The exponent is never positive, so extreme ratings cannot overflow.
    let odds = 10_f64.powf(-gap / 400.0);
    odds / (1.0 + odds)
}

/// Add up what each side gains from every other. `gain` gets the ratings and
/// place of two sides and must change sign when they are swapped.
fn exchange(
    sides: &[Vec<i32>],
    ranking: &Ranking,
    gain: impl Fn((&[i32], u32), (&[i32], u32)) -> i64,
) -> Result<Vec<Vec<i32>>, RatingModelFailure> {
    if sides.len() != ranking.places.len() || !sides.iter().all(|s| side_allowed(s)) {
        return Err(RatingModelFailure);
    }
    let mut changes = vec![0i64; sides.len()];
    for a in 0..sides.len() {
        for b in a + 1..sides.len() {
            let points = gain(
                (&sides[a], ranking.places[a]),
                (&sides[b], ranking.places[b]),
            );
            changes[a] += points;
            changes[b] -= points;
        }
    }
    Ok(sides
        .iter()
        .zip(changes)
        .map(|(side, change)| {
            side.iter()
                .map(|&r| {
                    (i64::from(r) + change).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
                })
                .collect()
        })
        .collect())
}
