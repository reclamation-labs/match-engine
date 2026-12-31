//! MMR: what a player is worth in one kind of match, and how sure that is.
//!
//! [`Mmr`] holds the rules. Three rating systems come with it and all work for
//! 2 to 16 sides of 1 to 32 players, also of different sizes:
//!
//! | [`System`] | Good for |
//! | --- | --- |
//! | [`Elo`] | The simplest one to explain. One number, no uncertainty |
//! | [`Glicko`] | Duels and small teams. Finds newcomers fast, and doubt returns when somebody is away. A side is worth the average of its players |
//! | [`OpenSkill`] | Teams and free-for-all. The Weng-Lin method. A side is worth the sum of its players, so being outnumbered counts by itself |
//!
//! Or bring your own with [`System::Custom`]. Everything around the system is
//! the same for all of them: how clearly a match was won, players who came or
//! left in the middle, casual matches that count less, and how teammates did
//! compared with each other.
//!
//! All systems use the same points: 1500 is the usual start, and with [`Elo`]
//! and [`Glicko`] 400 points are odds of ten to one.
//!
//! ```
//! use match_engine::ratings::Ranking;
//! use match_engine::skill::{Mmr, Outcome, Seat, Skill};
//!
//! let mmr = Mmr::glicko();
//! let newcomer = mmr.newcomer();
//! let regular = Skill { rating: 1700.0, uncertainty: 60.0, matches: 80 };
//!
//! // Two against two. The first side is expected to lose, and wins.
//! let sides = [vec![newcomer, newcomer], vec![regular, newcomer]];
//! assert!(mmr.win_chance(&sides[0], &sides[1])? < 0.5);
//! let seats = sides.clone().map(|side| side.into_iter().map(Seat::from).collect());
//! let after = mmr.rate(&seats, &Outcome::new(Ranking::winner(0, 2)?))?;
//!
//! // The newcomer moves a long way, the regular hardly.
//! let lost = |before: Skill, after: Skill| before.rating - after.rating;
//! assert!(lost(newcomer, after[1][1]) > 5.0 * lost(regular, after[1][0]));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Keep one [`Skill`] for each player **and kind of match**: a good duelist is
//! not yet a good team player. [`ladder`](crate::ladder) does that, and
//! [`subspace`](crate::subspace) has rules for the usual SubSpace modes.
//!
//! The default numbers are starting points and not calibrated for any game.
//! [`Ladder::review`](crate::ladder::Ladder::review) tells which rules would
//! have predicted your own matches best.
#![forbid(unsafe_code)]

use crate::format::{MAX_SIDE_PLAYERS, MAX_SIDES, MIN_SIDES};
use crate::ratings::Ranking;

/// Points for odds of `e` to one: 400 points are odds of ten to one.
const SCALE: f64 = 400.0 / std::f64::consts::LN_10;
/// Seats in a side, with players who came in for others.
pub const MAX_SEATS: usize = 2 * MAX_SIDE_PLAYERS;

/// What a player is worth in one kind of match, and how sure that is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Skill {
    /// The best guess.
    pub rating: f64,
    /// One standard deviation: the true value is within twice this distance of
    /// the rating about 19 times out of 20, if the model fits the game. Zero
    /// with [`Elo`], which does not know.
    pub uncertainty: f64,
    /// Rated matches so far.
    pub matches: u32,
}

impl Skill {
    /// The rating for forming matches, in whole points.
    pub fn matchmaking(&self) -> i32 {
        self.rating.round() as i32
    }

    /// The rating for a leaderboard: what the player has very likely shown,
    /// which is the rating less twice the uncertainty. Newcomers start low and
    /// climb by playing, so one lucky evening does not lead the list.
    pub fn proven(&self) -> i32 {
        (self.rating - 2.0 * self.uncertainty).round() as i32
    }

    fn allowed(&self) -> bool {
        self.rating.abs() <= 1e6 && (0.0..=1e4).contains(&self.uncertainty)
    }
}

/// A player in a match.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seat {
    pub skill: Skill,
    /// The part of the match they played, above 0 and up to 1. A player who
    /// came in for the last quarter has 0.25, and the one before them 0.75.
    pub share: f64,
    /// How much they did, in any unit that is zero for nothing and twice as
    /// high for twice as much. Only compared with teammates, and only if
    /// [`Mmr::teammates`] is set.
    pub performance: Option<f64>,
}

impl From<Skill> for Seat {
    /// Played from the first to the last second.
    fn from(skill: Skill) -> Self {
        Self {
            skill,
            share: 1.0,
            performance: None,
        }
    }
}

/// How a match ended.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub ranking: Ranking,
    /// How clearly it was won, from 0 for the closest result to 1 for a rout.
    /// See [`clearness`]. Only counts if [`Mmr::margin`] is above zero.
    pub margin: f64,
    /// How much the match counts, from 0 to 1. A casual match may count half,
    /// and one against bots nothing.
    pub stake: f64,
}

impl Outcome {
    /// A match that counts in full, with nothing known about how clear it was.
    pub fn new(ranking: Ranking) -> Self {
        Self {
            ranking,
            margin: 0.0,
            stake: 1.0,
        }
    }

    pub fn with_margin(mut self, margin: f64) -> Self {
        self.margin = margin;
        self
    }

    pub fn with_stake(mut self, stake: f64) -> Self {
        self.stake = stake;
        self
    }
}

/// How clear a score is, for [`Outcome::margin`]: 6 to 5 is 0.17 and 6 to 0 is
/// 1. The order does not matter, and without points it is 0.
pub fn clearness(one: u32, other: u32) -> f64 {
    let (high, low) = (one.max(other), one.min(other));
    if high == 0 {
        0.0
    } else {
        f64::from(high - low) / f64::from(high)
    }
}

/// One rating number for everybody, moved by the difference between result and
/// expectation. A side is worth the average of its players.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Elo {
    pub start_rating: f64,
    /// Points at stake in a match of two sides.
    pub k: f64,
    /// Points at stake for a player with fewer than `newcomer_matches`.
    pub newcomer_k: f64,
    pub newcomer_matches: u32,
}

impl Default for Elo {
    /// 1500, with 32 points at stake and 64 in the first ten matches.
    fn default() -> Self {
        Self {
            start_rating: 1500.0,
            k: 32.0,
            newcomer_k: 64.0,
            newcomer_matches: 10,
        }
    }
}

/// Mark Glickman's Glicko, applied after every match and extended to teams.
///
/// For a duel it is exactly his formula. For teams, a side is worth the average
/// of its members, and a member's part in that average decides how much the
/// result says about them. Each pair of sides counts `1 / (sides - 1)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glicko {
    /// Rating of a new player.
    pub start_rating: f64,
    /// Uncertainty of a new player, and the most there can be.
    pub start_uncertainty: f64,
    /// Uncertainty never falls below this, so a regular can still improve.
    pub least_uncertainty: f64,
    /// How fast uncertainty returns while a player is away. After `d` days it
    /// is the root of `uncertainty² + d * growth_per_day²`.
    pub growth_per_day: f64,
    /// What each player more than the other side has is worth, in points added
    /// to the average of the larger side. Zero ignores the difference.
    pub extra_player: f64,
}

impl Default for Glicko {
    /// 1500 with an uncertainty of 300, never below 50, and back from 50 to 300
    /// after about nine months away. Extra players count nothing.
    fn default() -> Self {
        Self {
            start_rating: 1500.0,
            start_uncertainty: 300.0,
            least_uncertainty: 50.0,
            growth_per_day: 18.0,
            extra_player: 0.0,
        }
    }
}

/// Which of the Weng-Lin models [`OpenSkill`] uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WengLin {
    /// The whole order counts at once. The usual choice.
    #[default]
    PlackettLuce,
    /// Every pair of sides counts by itself. Moves further with many sides.
    BradleyTerry,
}

/// The method of Weng and Lin (2011), known from OpenSkill. A side is worth the
/// sum of its players, so a player more is a great advantage.
///
/// It gives the numbers of the usual OpenSkill libraries, in other units: their
/// `mu` 25 is 1500 here, and their `sigma` 25/3 is 300.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OpenSkill {
    pub model: WengLin,
    /// Rating of a new player.
    pub start_rating: f64,
    /// Uncertainty of a new player, and the most there can be.
    pub start_uncertainty: f64,
    /// How much one player's form changes from match to match: their `beta`.
    pub form: f64,
    /// Uncertainty added before every match, so that a regular can still
    /// improve: their `tau`.
    pub growth_per_match: f64,
    /// As in [`Glicko::growth_per_day`].
    pub growth_per_day: f64,
}

impl Default for OpenSkill {
    /// Plackett-Luce with the numbers of the usual libraries, and doubt that
    /// returns as with [`Glicko`].
    fn default() -> Self {
        Self {
            model: WengLin::PlackettLuce,
            start_rating: 1500.0,
            start_uncertainty: 300.0,
            form: 150.0,
            growth_per_match: 3.0,
            growth_per_day: 18.0,
        }
    }
}

/// Your own system: new skills in the shape of the seats, for a match that
/// counts in full. `matches` is counted by [`Mmr::rate`] and need not change.
///
/// It must give the same answer for the same input and have no side effects.
pub type CustomSystem = fn(&[Vec<Seat>], &Ranking) -> Result<Vec<Vec<Skill>>, InvalidSkills>;

/// What decides how a result moves the skills.
#[derive(Debug, Clone, Copy)]
pub enum System {
    Elo(Elo),
    Glicko(Glicko),
    OpenSkill(OpenSkill),
    /// `newcomer` is the skill of somebody who has not played yet. The chance
    /// to win is worked out as for [`Glicko`].
    Custom {
        newcomer: Skill,
        rate: CustomSystem,
    },
}

/// Comparing teammates. A team result says little about each player, and this
/// says more: who did more than their ratings promised gains from who did less.
///
/// Every pair of teammates is treated as a small duel. What one gains above
/// expectation is what the other lost, so nobody can climb for ever by doing
/// what everybody expects of them. **Players will chase whatever you measure.**
/// Use something that wins matches, and leave this out if you have nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Teammates {
    /// How much all comparisons of a player in a match weigh, where 1 is a duel.
    pub weight: f64,
    /// The difference in rating at which one is expected to do twice as much
    /// as the other.
    pub points_for_double: f64,
}

impl Default for Teammates {
    fn default() -> Self {
        Self {
            weight: 0.3,
            points_for_double: 300.0,
        }
    }
}

/// The rules of an MMR.
#[derive(Debug, Clone, Copy)]
pub struct Mmr {
    pub system: System,
    /// How much more a rout moves ratings than the closest result. With 0.5 it
    /// is up to half as much again. A favorite who wins clearly did what was
    /// expected, so for them the bonus shrinks. Zero ignores the margin.
    pub margin: f64,
    /// Compare teammates by [`Seat::performance`].
    pub teammates: Option<Teammates>,
}

/// Something is outside what [`Mmr`] accepts: 2 to 16 sides of 1 to 64 seats
/// that add up to at most 32 players, one place for each side, shares above 0
/// and up to 1, margins and stakes from 0 to 1, performances from 0, ratings
/// within a million points of zero and uncertainties from 0 to 10,000.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidSkills;

impl std::fmt::Display for InvalidSkills {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the sides, a skill, the outcome or the rules are out of range"
        )
    }
}

impl std::error::Error for InvalidSkills {}

impl Mmr {
    /// Any system, with nothing but the ranking counting.
    pub fn new(system: System) -> Self {
        Self {
            system,
            margin: 0.0,
            teammates: None,
        }
    }

    pub fn elo() -> Self {
        Self::new(System::Elo(Elo::default()))
    }

    pub fn glicko() -> Self {
        Self::new(System::Glicko(Glicko::default()))
    }

    pub fn openskill() -> Self {
        Self::new(System::OpenSkill(OpenSkill::default()))
    }

    pub fn with_margin(mut self, margin: f64) -> Self {
        self.margin = margin;
        self
    }

    pub fn with_teammates(mut self, teammates: Teammates) -> Self {
        self.teammates = Some(teammates);
        self
    }

    /// The skill of somebody who has not played yet.
    pub fn newcomer(&self) -> Skill {
        let (rating, uncertainty) = match self.system {
            System::Elo(s) => (s.start_rating, 0.0),
            System::Glicko(s) => (s.start_rating, s.start_uncertainty),
            System::OpenSkill(s) => (s.start_rating, s.start_uncertainty),
            System::Custom { newcomer, .. } => return newcomer,
        };
        Skill {
            rating,
            uncertainty,
            matches: 0,
        }
    }

    /// The skill after `days` without a match. Call it before a match is
    /// formed, with the days since the last one. The rating stays.
    pub fn after_days_away(&self, skill: Skill, days: f64) -> Skill {
        let growth = match self.system {
            System::Glicko(s) => s.growth_per_day,
            System::OpenSkill(s) => s.growth_per_day,
            System::Elo(_) | System::Custom { .. } => return skill,
        };
        let days = if days > 0.0 { days } else { 0.0 };
        let most = self.newcomer().uncertainty.max(skill.uncertainty);
        Skill {
            uncertainty: skill.uncertainty.hypot(growth * days.sqrt()).min(most),
            ..skill
        }
    }

    /// The chance that side `a` beats side `b`, a tie counting as half.
    pub fn win_chance(&self, a: &[Skill], b: &[Skill]) -> Result<f64, InvalidSkills> {
        let sides = [a, b].map(|side| side.iter().copied().map(Seat::from).collect());
        Ok(self.chances(&sides)?[0])
    }

    /// The chance of each side to be first.
    pub fn chances(&self, sides: &[Vec<Seat>]) -> Result<Vec<f64>, InvalidSkills> {
        self.check()?;
        check_sides(sides)?;
        // The strength of each side, in units of the logistic curve.
        let strengths: Vec<f64> = match self.system {
            System::OpenSkill(s) => {
                let sums: Vec<Side> = sides.iter().map(|side| s.sum(side)).collect();
                let c = s.spread(&sums) * (2.0 / sides.len() as f64).sqrt();
                sums.iter().map(|side| side.rating / c).collect()
            }
            _ => {
                let means: Vec<Side> = sides.iter().map(|side| average(side)).collect();
                let extra = self.extra_player();
                let count = means.len() as f64;
                let variance = 2.0 * means.iter().map(|m| m.variance).sum::<f64>() / count;
                let g = damping(variance);
                means
                    .iter()
                    .map(|m| g * (m.rating + extra * m.players) / SCALE)
                    .collect()
            }
        };
        Ok(softmax(&strengths))
    }

    /// New skills for everybody in a match, in the same order.
    ///
    /// Bring the skills up to date with [`Mmr::after_days_away`] first.
    pub fn rate(
        &self,
        sides: &[Vec<Seat>],
        outcome: &Outcome,
    ) -> Result<Vec<Vec<Skill>>, InvalidSkills> {
        self.check()?;
        check_sides(sides)?;
        let part = 0.0..=1.0;
        if outcome.ranking.places().len() != sides.len()
            || !part.contains(&outcome.margin)
            || !part.contains(&outcome.stake)
        {
            return Err(InvalidSkills);
        }
        let full = match self.system {
            System::Elo(s) => s.rate(sides, &outcome.ranking),
            System::Glicko(s) => s.rate(sides, &outcome.ranking),
            System::OpenSkill(s) => s.rate(sides, &outcome.ranking),
            System::Custom { rate, .. } => {
                let after = rate(sides, &outcome.ranking)?;
                let fits = after.len() == sides.len()
                    && after.iter().zip(sides).all(|(a, b)| a.len() == b.len())
                    && after.iter().flatten().all(Skill::allowed);
                if !fits {
                    return Err(InvalidSkills);
                }
                after
            }
        };
        let clear = self.margin_factor(sides, outcome)?;
        let mut after: Vec<Vec<Skill>> = sides
            .iter()
            .zip(&full)
            .map(|(before, after)| {
                before
                    .iter()
                    .zip(after)
                    .map(|(seat, after)| {
                        let old = seat.skill;
                        let to = |from: f64, to: f64, part: f64| from + part * (to - from);
                        Skill {
                            rating: to(old.rating, after.rating, outcome.stake * clear),
                            uncertainty: to(old.uncertainty, after.uncertainty, outcome.stake),
                            matches: old.matches.saturating_add(u32::from(outcome.stake > 0.0)),
                        }
                    })
                    .collect()
            })
            .collect();
        if let Some(rule) = self.teammates {
            for (before, after) in sides.iter().zip(&mut after) {
                self.compare_teammates(rule, before, after, outcome.stake);
            }
        }
        Ok(after)
    }

    /// Between 1 and `1 + margin`. A favorite wins clearly more often, and
    /// without the correction they would be paid twice for the same thing.
    fn margin_factor(&self, sides: &[Vec<Seat>], outcome: &Outcome) -> Result<f64, InvalidSkills> {
        if self.margin == 0.0 || outcome.margin == 0.0 {
            return Ok(1.0);
        }
        let first: f64 = self
            .chances(sides)?
            .iter()
            .zip(outcome.ranking.places())
            .filter(|&(_, &place)| place == 1)
            .map(|(chance, _)| chance)
            .sum();
        // 1 for everybody but a favorite, and 0 for one who cannot lose.
        let surprise = (2.0 * (1.0 - first)).min(1.0);
        Ok(1.0 + self.margin * outcome.margin * surprise)
    }

    fn compare_teammates(&self, rule: Teammates, before: &[Seat], after: &mut [Skill], stake: f64) {
        let measured: Vec<(usize, f64)> = before
            .iter()
            .enumerate()
            .filter_map(|(at, seat)| Some((at, seat.performance? / seat.share)))
            .collect();
        if measured.len() < 2 || stake == 0.0 {
            return;
        }
        // Twice as much is worth `points_for_double`.
        let power = rule.points_for_double / (SCALE * std::f64::consts::LN_2);
        for &(at, own) in &measured {
            let seat = before[at];
            let (mut pull, mut information) = (0.0, 0.0);
            for &(other, theirs) in measured.iter().filter(|&&(other, _)| other != at) {
                let mate = before[other];
                let score = match (own > 0.0, theirs > 0.0) {
                    (false, false) => 0.5,
                    (true, false) => 1.0,
                    (false, true) => 0.0,
                    (true, true) => 1.0 / (1.0 + (theirs / own).powf(power)),
                };
                let g = damping(mate.skill.uncertainty.powi(2));
                let gap = seat.skill.rating - mate.skill.rating;
                let expected = 1.0 / (1.0 + (-g * gap / SCALE).exp());
                let weight =
                    rule.weight * seat.share.min(mate.share) * stake / (measured.len() - 1) as f64;
                pull += weight * g / SCALE * (score - expected);
                information += weight * (g / SCALE).powi(2) * expected * (1.0 - expected);
            }
            let skill = &mut after[at];
            if let System::Elo(elo) = self.system {
                skill.rating += elo.stake_of(seat.skill) * SCALE * pull;
            } else if skill.uncertainty > 0.0 {
                let variance = 1.0 / (skill.uncertainty.powi(-2) + information);
                skill.rating += variance * pull;
                skill.uncertainty = variance.sqrt().max(self.floor().min(skill.uncertainty));
            }
        }
    }

    fn floor(&self) -> f64 {
        match self.system {
            System::Glicko(s) => s.least_uncertainty,
            _ => 0.0,
        }
    }

    fn extra_player(&self) -> f64 {
        match self.system {
            System::Glicko(s) => s.extra_player,
            _ => 0.0,
        }
    }

    pub(crate) fn check(&self) -> Result<(), InvalidSkills> {
        let growth = |g: f64| (0.0..=1e4).contains(&g);
        let numbers = self.newcomer().allowed()
            && (0.0..=10.0).contains(&self.margin)
            && self.teammates.is_none_or(|t| {
                (0.0..=10.0).contains(&t.weight) && (1.0..=1e4).contains(&t.points_for_double)
            })
            && match self.system {
                System::Elo(s) => growth(s.k) && growth(s.newcomer_k),
                System::Glicko(s) => {
                    s.least_uncertainty > 0.0
                        && s.least_uncertainty <= s.start_uncertainty
                        && growth(s.growth_per_day)
                        && s.extra_player.abs() <= 1e4
                }
                System::OpenSkill(s) => {
                    s.start_uncertainty > 0.0
                        && s.form > 0.0
                        && growth(s.form)
                        && growth(s.growth_per_match)
                        && growth(s.growth_per_day)
                }
                System::Custom { .. } => true,
            };
        if numbers { Ok(()) } else { Err(InvalidSkills) }
    }
}

/// A side as its opponents see it.
#[derive(Clone, Copy)]
struct Side {
    rating: f64,
    variance: f64,
    /// Players on the field at a time.
    players: f64,
}

fn average(side: &[Seat]) -> Side {
    let players: f64 = side.iter().map(|s| s.share).sum();
    let mean = |of: &dyn Fn(&Seat) -> f64| side.iter().map(of).sum::<f64>();
    Side {
        rating: mean(&|s| s.share * s.skill.rating) / players,
        variance: mean(&|s| (s.share * s.skill.uncertainty).powi(2)) / players.powi(2),
        players,
    }
}

fn check_sides(sides: &[Vec<Seat>]) -> Result<(), InvalidSkills> {
    let fits = (MIN_SIDES..=MAX_SIDES).contains(&sides.len())
        && sides.iter().all(|side| {
            (1..=MAX_SEATS).contains(&side.len())
                && side.iter().map(|s| s.share).sum::<f64>() <= MAX_SIDE_PLAYERS as f64 + 1e-6
                && side.iter().all(|seat| {
                    seat.skill.allowed()
                        && seat.share > 0.0
                        && seat.share <= 1.0
                        && seat.performance.is_none_or(|p| (0.0..=1e9).contains(&p))
                })
        });
    if fits { Ok(()) } else { Err(InvalidSkills) }
}

fn score(own: u32, other: u32) -> f64 {
    match own.cmp(&other) {
        std::cmp::Ordering::Less => 1.0,
        std::cmp::Ordering::Equal => 0.5,
        std::cmp::Ordering::Greater => 0.0,
    }
}

impl Elo {
    fn stake_of(&self, skill: Skill) -> f64 {
        if skill.matches < self.newcomer_matches {
            self.newcomer_k
        } else {
            self.k
        }
    }

    fn rate(&self, sides: &[Vec<Seat>], ranking: &Ranking) -> Vec<Vec<Skill>> {
        let seen: Vec<Side> = sides.iter().map(|s| average(s)).collect();
        let places = ranking.places();
        let weight = 1.0 / (sides.len() - 1) as f64;
        let gain = |a: usize| -> f64 {
            let others = (0..sides.len()).filter(|&b| b != a);
            let one = |b: usize| {
                score(places[a], places[b]) - chance(seen[a].rating - seen[b].rating, 0.0)
            };
            weight * others.map(one).sum::<f64>()
        };
        let moved = |(a, side): (usize, &Vec<Seat>)| {
            let gain = gain(a);
            side.iter()
                .map(|seat| Skill {
                    rating: seat.skill.rating + seat.share * self.stake_of(seat.skill) * gain,
                    ..seat.skill
                })
                .collect()
        };
        sides.iter().enumerate().map(moved).collect()
    }
}

impl Glicko {
    fn rate(&self, sides: &[Vec<Seat>], ranking: &Ranking) -> Vec<Vec<Skill>> {
        let seen: Vec<Side> = sides.iter().map(|s| average(s)).collect();
        let places = ranking.places();
        let weight = 1.0 / (sides.len() - 1) as f64;
        let one = |a: usize, seat: &Seat| {
            let member = seat.skill;
            // The member's part in the average of the side.
            let part = seat.share / seen[a].players;
            let (mut pull, mut information) = (0.0, 0.0);
            for b in (0..sides.len()).filter(|&b| b != a) {
                // Everybody's uncertainty but the member's own blurs what the
                // result says about them.
                let own = (part * member.uncertainty).powi(2);
                let others = (seen[a].variance - own).max(0.0) + seen[b].variance;
                let gap = seen[a].rating - seen[b].rating
                    + self.extra_player * (seen[a].players - seen[b].players);
                let expected = chance(gap, others);
                let slope = damping(others) * part / SCALE;
                pull += weight * slope * (score(places[a], places[b]) - expected);
                information += weight * slope * slope * expected * (1.0 - expected);
            }
            let before = member.uncertainty.max(1e-6);
            let variance = 1.0 / (before.powi(-2) + information);
            Skill {
                rating: member.rating + variance * pull,
                // A member who came in below the floor stays there.
                uncertainty: variance
                    .sqrt()
                    .max(self.least_uncertainty.min(member.uncertainty)),
                ..member
            }
        };
        sides
            .iter()
            .enumerate()
            .map(|(a, side)| side.iter().map(|seat| one(a, seat)).collect())
            .collect()
    }
}

impl OpenSkill {
    /// A side as the sum of its players.
    fn sum(&self, side: &[Seat]) -> Side {
        Side {
            // Counted from nothing, not from the start: a player more is worth
            // what a player is worth, as in the usual libraries.
            rating: side.iter().map(|s| s.share * self.strength(s.skill)).sum(),
            variance: side
                .iter()
                .map(|s| s.share.powi(2) * self.variance(s.skill))
                .sum(),
            players: side.iter().map(|s| s.share).sum(),
        }
    }

    /// Their `mu`, in points: a new player has three uncertainties.
    fn strength(&self, skill: Skill) -> f64 {
        skill.rating - self.start_rating + 3.0 * self.start_uncertainty
    }

    fn variance(&self, skill: Skill) -> f64 {
        skill.uncertainty.powi(2) + self.growth_per_match.powi(2)
    }

    /// Their `c`.
    fn spread(&self, sides: &[Side]) -> f64 {
        sides
            .iter()
            .map(|s| s.variance + self.form.powi(2))
            .sum::<f64>()
            .sqrt()
    }

    fn rate(&self, sides: &[Vec<Seat>], ranking: &Ranking) -> Vec<Vec<Skill>> {
        let seen: Vec<Side> = sides.iter().map(|s| self.sum(s)).collect();
        let places = ranking.places();
        let moves = match self.model {
            WengLin::PlackettLuce => self.plackett_luce(&seen, places),
            WengLin::BradleyTerry => self.bradley_terry(&seen, places),
        };
        let one = |seat: &Seat, (pull, shrink): (f64, f64)| {
            let variance = self.variance(seat.skill);
            let left = (1.0 - seat.share.powi(2) * variance * shrink).max(1e-4);
            Skill {
                rating: seat.skill.rating + seat.share * variance * pull,
                uncertainty: (variance * left)
                    .sqrt()
                    .min(self.start_uncertainty.max(seat.skill.uncertainty)),
                ..seat.skill
            }
        };
        sides
            .iter()
            .zip(moves)
            .map(|(side, change)| side.iter().map(|seat| one(seat, change)).collect())
            .collect()
    }

    /// For each side, what a rating gains and what an uncertainty loses, both
    /// for each point of variance. Algorithm 4 of the paper.
    fn plackett_luce(&self, seen: &[Side], places: &[u32]) -> Vec<(f64, f64)> {
        let c = self.spread(seen);
        let top = seen.iter().map(|s| s.rating).fold(f64::MIN, f64::max);
        // Only the ratios count, so the largest is made 1 and nothing overflows.
        let weights: Vec<f64> = seen.iter().map(|s| ((s.rating - top) / c).exp()).collect();
        let behind = |q: usize| -> f64 {
            let rest = (0..seen.len()).filter(|&s| places[s] >= places[q]);
            rest.map(|s| weights[s]).sum()
        };
        let sums: Vec<f64> = (0..seen.len()).map(behind).collect();
        let ties = |q: usize| places.iter().filter(|&&p| p == places[q]).count() as f64;
        (0..seen.len())
            .map(|i| {
                let (mut omega, mut delta) = (0.0, 0.0);
                for q in (0..seen.len()).filter(|&q| places[q] <= places[i]) {
                    let p = if sums[q] > 0.0 {
                        weights[i] / sums[q]
                    } else {
                        0.0
                    };
                    omega += (f64::from(u8::from(i == q)) - p) / ties(q);
                    delta += p * (1.0 - p) / ties(q);
                }
                let gamma = seen[i].variance.sqrt() / c;
                (omega / c, gamma * delta / c.powi(2))
            })
            .collect()
    }

    /// The same by Algorithm 1 of the paper.
    fn bradley_terry(&self, seen: &[Side], places: &[u32]) -> Vec<(f64, f64)> {
        (0..seen.len())
            .map(|i| {
                let (mut omega, mut delta) = (0.0, 0.0);
                for q in (0..seen.len()).filter(|&q| q != i) {
                    let c = self.spread(&[seen[i], seen[q]]);
                    let p = 1.0 / (1.0 + ((seen[q].rating - seen[i].rating) / c).exp());
                    omega += (score(places[i], places[q]) - p) / c;
                    delta += seen[i].variance.sqrt() / c * p * (1.0 - p) / c.powi(2);
                }
                (omega, delta)
            })
            .collect()
    }
}

/// How much uncertainty draws an expectation towards one half. Glickman's `g`.
fn damping(variance: f64) -> f64 {
    let pi = std::f64::consts::PI;
    1.0 / (1.0 + 3.0 * variance / (pi * SCALE).powi(2)).sqrt()
}

fn chance(gap: f64, variance: f64) -> f64 {
    1.0 / (1.0 + (-damping(variance) * gap / SCALE).exp())
}

fn softmax(strengths: &[f64]) -> Vec<f64> {
    let top = strengths.iter().copied().fold(f64::MIN, f64::max);
    let weights: Vec<f64> = strengths.iter().map(|s| (s - top).exp()).collect();
    let sum: f64 = weights.iter().sum();
    weights.iter().map(|w| w / sum).collect()
}
