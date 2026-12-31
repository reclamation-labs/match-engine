//! Everything around an MMR: who has which skill, records, placement matches,
//! ranks, leaderboards, seasons, corrections and a way to save it all.
//!
//! A [`Ladder`] is for one kind of match. It keeps every match as plain facts
//! and works the skills out of them. So a wrong result can be taken back, the
//! rules can change and the past is worked out again, and
//! [`Ladder::review`] can tell which rules would have predicted your matches
//! best.
//!
//! ```
//! use match_engine::ladder::{Ladder, LadderRules, Pilot, Report};
//! use match_engine::ratings::Ranking;
//! use match_engine::skill::Mmr;
//!
//! let mut ladder = Ladder::new(LadderRules::new(Mmr::openskill()))?;
//! let sides = vec![vec![Pilot::new("anvil"), Pilot::new("basalt")],
//!                  vec![Pilot::new("cinder"), Pilot::new("dynamo")]];
//! let receipt = ladder.record(Report::new("match-1", 1_000, sides, Ranking::winner(0, 2)?))?;
//! assert_eq!(receipt.chances, [0.5, 0.5]);
//! assert!(ladder.standing("anvil").unwrap().skill.rating > 1500.0);
//!
//! // The referee was wrong.
//! ladder.take_back("match-1")?;
//! assert!(ladder.standing("anvil").is_none());
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! A call that fails changes nothing.
//!
//! Times are milliseconds since any moment you like, such as Unix time. The
//! ladder reads no clock.
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use crate::ratings::Ranking;
use crate::skill::{InvalidSkills, Mmr, Outcome, Seat, Skill};

const DAY_MS: f64 = 86_400_000.0;
const HEADER: &str = "ladder 1";

/// A name for everybody from a certain value on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rank {
    pub name: String,
    pub from: i32,
}

/// Which number orders the leaderboard and gives the rank.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Order {
    /// [`Skill::proven`]. A loss can raise it, because it also teaches something.
    #[default]
    Proven,
    /// [`Skill::matchmaking`]. A loss never raises it. Use placement matches
    /// with it, or a lucky newcomer leads.
    Rating,
}

/// The rules of a ladder.
#[derive(Debug, Clone)]
pub struct LadderRules {
    pub mmr: Mmr,
    /// Matches before a player has a rank and a place on the board. They count
    /// from the first one.
    pub placement_matches: u32,
    pub order: Order,
    /// The ranks, in any order. Empty: no ranks.
    pub ranks: Vec<Rank>,
}

impl LadderRules {
    /// Ten placement matches and [`Order::Proven`], with six ranks 200 points
    /// apart. [`Order::Rating`] for a system without uncertainty is the same.
    pub fn new(mmr: Mmr) -> Self {
        let names = ["Recruit", "Pilot", "Veteran", "Ace", "Elite", "Legend"];
        let middle = mmr.newcomer().rating.round() as i32;
        Self {
            mmr,
            placement_matches: 10,
            order: Order::Proven,
            ranks: names
                .iter()
                .zip([
                    i32::MIN,
                    middle - 400,
                    middle - 200,
                    middle,
                    middle + 200,
                    middle + 400,
                ])
                .map(|(name, from)| Rank {
                    name: name.to_string(),
                    from,
                })
                .collect(),
        }
    }

    /// The number that orders the board.
    pub fn value(&self, skill: &Skill) -> i32 {
        match self.order {
            Order::Proven => skill.proven(),
            Order::Rating => skill.matchmaking(),
        }
    }

    /// The rank of a player, or `None` during the placement matches.
    pub fn rank(&self, skill: &Skill) -> Option<&str> {
        if skill.matches < self.placement_matches {
            return None;
        }
        let value = self.value(skill);
        let reached = self.ranks.iter().filter(|r| r.from <= value);
        reached.max_by_key(|r| r.from).map(|r| r.name.as_str())
    }
}

/// A player in a [`Report`].
#[derive(Debug, Clone, PartialEq)]
pub struct Pilot {
    pub player: String,
    /// See [`Seat::share`].
    pub share: f64,
    /// See [`Seat::performance`].
    pub performance: Option<f64>,
}

impl Pilot {
    /// Played from the first to the last second.
    pub fn new(player: &str) -> Self {
        Self {
            player: player.to_string(),
            share: 1.0,
            performance: None,
        }
    }

    pub fn with_share(mut self, share: f64) -> Self {
        self.share = share;
        self
    }

    pub fn with_performance(mut self, performance: f64) -> Self {
        self.performance = Some(performance);
        self
    }
}

/// The facts of a finished match.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// Your name for the match. It counts once.
    pub id: String,
    pub at_ms: u64,
    pub sides: Vec<Vec<Pilot>>,
    pub outcome: Outcome,
}

impl Report {
    pub fn new(id: &str, at_ms: u64, sides: Vec<Vec<Pilot>>, ranking: Ranking) -> Self {
        Self {
            id: id.to_string(),
            at_ms,
            sides,
            outcome: Outcome::new(ranking),
        }
    }

    /// See [`Outcome::margin`].
    pub fn with_margin(mut self, margin: f64) -> Self {
        self.outcome.margin = margin;
        self
    }

    /// See [`Outcome::stake`].
    pub fn with_stake(mut self, stake: f64) -> Self {
        self.outcome.stake = stake;
        self
    }

    fn side_of(&self, player: &str) -> Option<usize> {
        let has = |side: &Vec<Pilot>| side.iter().any(|p| p.player == player);
        self.sides.iter().position(has)
    }

    /// 1 for the first place, 0 for any other, half of it for a shared first.
    fn result(&self, side: usize) -> Finish {
        let places = self.outcome.ranking.places();
        let first = places.iter().filter(|&&p| p == 1).count();
        match (places[side], first) {
            (1, 1) => Finish::Win,
            (1, _) => Finish::Draw,
            _ => Finish::Loss,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Finish {
    Win,
    Draw,
    Loss,
}

/// Wins, draws and losses. Sharing the first place is a draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Record {
    pub wins: u32,
    pub draws: u32,
    pub losses: u32,
}

impl Record {
    pub fn matches(&self) -> u32 {
        self.wins + self.draws + self.losses
    }

    fn add(&mut self, finish: Finish) {
        match finish {
            Finish::Win => self.wins += 1,
            Finish::Draw => self.draws += 1,
            Finish::Loss => self.losses += 1,
        }
    }
}

/// What a ladder knows about a player.
#[derive(Debug, Clone, PartialEq)]
pub struct Standing {
    pub skill: Skill,
    pub record: Record,
    /// Wins in a row, or losses if it is below zero.
    pub streak: i32,
    /// The best value on the board after the placement matches, this season.
    pub best: Option<i32>,
    /// The last rated match.
    pub last_ms: Option<u64>,
}

/// A line of a leaderboard.
#[derive(Debug, Clone, PartialEq)]
pub struct Rung<'a> {
    /// From 1. Players with the same value share it.
    pub place: usize,
    pub player: &'a str,
    pub value: i32,
    pub rank: Option<&'a str>,
    pub skill: Skill,
    /// All matches, or only those of the time that was asked for.
    pub record: Record,
}

/// What a match did to a player.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub player: String,
    pub before: Skill,
    pub after: Skill,
    pub rank_before: Option<String>,
    pub rank_after: Option<String>,
}

/// What [`Ladder::record`] did.
#[derive(Debug, Clone, PartialEq)]
pub struct Receipt {
    /// The chance of each side to win, as it was before.
    pub chances: Vec<f64>,
    pub sides: Vec<Vec<Change>>,
}

/// How two players did with and against each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Pair {
    pub together: Record,
    /// As the first of the two sees it.
    pub against: Record,
}

/// How well rules predict the matches of a ladder.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    pub matches: usize,
    /// The mean squared difference between chance and result. Lower is better,
    /// and 0.25 is what tossing a coin gives between two sides.
    pub loss: f64,
    /// The part of the matches with a winner in which the favorite won.
    pub favorite_won: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LadderError {
    /// Something in the report or the rules is outside what [`Mmr`] accepts, a
    /// name is not allowed, or a player is in it twice.
    Invalid,
    /// A match with this id has been counted.
    AlreadyCounted,
    /// No match has this id.
    UnknownMatch,
    /// The text cannot be read, from this line on.
    Unreadable { line: usize },
}

impl std::fmt::Display for LadderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid => write!(f, "the report or the rules are out of range"),
            Self::AlreadyCounted => write!(f, "this match has been counted already"),
            Self::UnknownMatch => write!(f, "no match has this id"),
            Self::Unreadable { line } => write!(f, "line {line} cannot be read"),
        }
    }
}

impl std::error::Error for LadderError {}

impl From<InvalidSkills> for LadderError {
    fn from(_: InvalidSkills) -> Self {
        Self::Invalid
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Event {
    Match(Report),
    Season {
        at_ms: u64,
        keep: f64,
    },
    Seed {
        at_ms: u64,
        player: String,
        skill: Skill,
    },
}

impl Event {
    fn at_ms(&self) -> u64 {
        match self {
            Self::Match(report) => report.at_ms,
            Self::Season { at_ms, .. } | Self::Seed { at_ms, .. } => *at_ms,
        }
    }
}

/// The ladder of one kind of match.
#[derive(Debug, Clone)]
pub struct Ladder {
    rules: LadderRules,
    /// Oldest first.
    events: Vec<Event>,
    ids: BTreeSet<String>,
    table: BTreeMap<String, Standing>,
}

impl Ladder {
    pub fn new(rules: LadderRules) -> Result<Self, LadderError> {
        rules.mmr.check()?;
        Ok(Self {
            rules,
            events: Vec::new(),
            ids: BTreeSet::new(),
            table: BTreeMap::new(),
        })
    }

    pub fn rules(&self) -> &LadderRules {
        &self.rules
    }

    /// Everybody who has a rated match or a seed.
    pub fn standings(&self) -> impl Iterator<Item = (&str, &Standing)> {
        self.table.iter().map(|(name, s)| (name.as_str(), s))
    }

    pub fn standing(&self, player: &str) -> Option<&Standing> {
        self.table.get(player)
    }

    /// The matches, oldest first.
    pub fn matches(&self) -> impl Iterator<Item = &Report> {
        self.events.iter().filter_map(|event| match event {
            Event::Match(report) => Some(report),
            _ => None,
        })
    }

    /// The skill a player has at this time, with the doubt that came back since
    /// the last match. Use it to form matches.
    pub fn skill(&self, player: &str, now_ms: u64) -> Skill {
        let mmr = &self.rules.mmr;
        let Some(standing) = self.table.get(player) else {
            return mmr.newcomer();
        };
        let away = standing
            .last_ms
            .map_or(0, |last| now_ms.saturating_sub(last));
        mmr.after_days_away(standing.skill, away as f64 / DAY_MS)
    }

    /// The chance of each side to win, if they played now.
    pub fn chances(&self, sides: &[Vec<Pilot>], now_ms: u64) -> Result<Vec<f64>, LadderError> {
        Ok(self.rules.mmr.chances(&self.seats(sides, now_ms))?)
    }

    /// Count a match. If it is older than the last one, everything since is
    /// worked out again.
    ///
    /// A match with a stake of 0 is kept, but moves nothing and is in nobody's
    /// record.
    pub fn record(&mut self, report: Report) -> Result<Receipt, LadderError> {
        self.check(&report)?;
        if self.ids.contains(&report.id) {
            return Err(LadderError::AlreadyCounted);
        }
        let place = self.events.partition_point(|e| e.at_ms() <= report.at_ms);
        let is_last = place == self.events.len();
        let receipt = if is_last {
            self.play(&report)?
        } else {
            // What it did at its place, before anything is changed for good.
            let mut then = Self::new(self.rules.clone())?;
            then.replay(&self.events[..place])?;
            then.play(&report)?
        };
        let id = report.id.clone();
        if is_last {
            self.events.push(Event::Match(report));
        } else {
            self.edit(|events| events.insert(place, Event::Match(report)))?;
        }
        self.ids.insert(id);
        Ok(receipt)
    }

    /// Take a match back, and work out everything since again.
    pub fn take_back(&mut self, id: &str) -> Result<Report, LadderError> {
        let at = self.position(id)?;
        let Event::Match(report) = self.events[at].clone() else {
            return Err(LadderError::UnknownMatch);
        };
        self.edit(|events| drop(events.remove(at)))?;
        self.ids.remove(id);
        Ok(report)
    }

    /// Replace the result of a match, and work out everything since again.
    pub fn correct(&mut self, id: &str, outcome: Outcome) -> Result<(), LadderError> {
        let at = self.position(id)?;
        let Event::Match(mut report) = self.events[at].clone() else {
            return Err(LadderError::UnknownMatch);
        };
        report.outcome = outcome;
        self.check(&report)?;
        self.edit(|events| events[at] = Event::Match(report))
    }

    /// Begin a season. Everybody moves towards the start and becomes a newcomer
    /// again as far as doubt goes, and records and placement matches begin
    /// again. With `keep` 1 the ratings stay, with 0 all begin alike, and 0.5
    /// is half the way.
    pub fn new_season(&mut self, at_ms: u64, keep: f64) -> Result<(), LadderError> {
        if !(0.0..=1.0).contains(&keep) {
            return Err(LadderError::Invalid);
        }
        self.insert(Event::Season { at_ms, keep })
    }

    /// Give a player a skill from somewhere else: an old ladder, another kind
    /// of match, or somebody who knows them. Replaces what they have.
    pub fn seed(&mut self, at_ms: u64, player: &str, skill: Skill) -> Result<(), LadderError> {
        // The rules check a skill when it plays.
        self.rules.mmr.win_chance(&[skill], &[skill])?;
        crate::validate_id(player).map_err(|_| LadderError::Invalid)?;
        let player = player.to_string();
        self.insert(Event::Seed {
            at_ms,
            player,
            skill,
        })
    }

    /// Change the rules and work out the past with them.
    pub fn set_rules(&mut self, rules: LadderRules) -> Result<(), LadderError> {
        let mut new = Self::new(rules)?;
        new.replay(&self.events)?;
        (self.rules, self.table) = (new.rules, new.table);
        Ok(())
    }

    /// The leaderboard: everybody who has finished the placement matches and
    /// played since `active_since_ms`.
    pub fn board(&self, active_since_ms: u64) -> Vec<Rung<'_>> {
        let seen = |s: &Standing| s.last_ms.is_some_and(|last| last >= active_since_ms);
        let placed = |s: &Standing| s.skill.matches >= self.rules.placement_matches;
        self.rungs(
            self.table
                .iter()
                .filter(|(_, s)| seen(s) && placed(s))
                .map(|(name, s)| (name, s, s.record)),
        )
    }

    /// The board of a month, a week or an evening: everybody with at least
    /// `least` rated matches from `from_ms` on and before `to_ms`, by the
    /// rating they have now, with the record of that time.
    pub fn board_between(&self, from_ms: u64, to_ms: u64, least: u32) -> Vec<Rung<'_>> {
        let mut records: BTreeMap<&str, Record> = BTreeMap::new();
        for report in self.matches() {
            if (from_ms..to_ms).contains(&report.at_ms) && report.outcome.stake > 0.0 {
                for (at, side) in report.sides.iter().enumerate() {
                    for pilot in side {
                        let record = records.entry(&pilot.player).or_default();
                        record.add(report.result(at));
                    }
                }
            }
        }
        self.rungs(self.table.iter().filter_map(|(name, s)| {
            let record = *records.get(name.as_str())?;
            (record.matches() >= least).then_some((name, s, record))
        }))
    }

    /// How two players did with and against each other in rated matches.
    pub fn pair(&self, one: &str, other: &str) -> Pair {
        let mut pair = Pair::default();
        for report in self.matches().filter(|r| r.outcome.stake > 0.0) {
            let (Some(a), Some(b)) = (report.side_of(one), report.side_of(other)) else {
                continue;
            };
            if a == b {
                pair.together.add(report.result(a));
            } else {
                let places = report.outcome.ranking.places();
                pair.against.add(match places[a].cmp(&places[b]) {
                    std::cmp::Ordering::Less => Finish::Win,
                    std::cmp::Ordering::Equal => Finish::Draw,
                    std::cmp::Ordering::Greater => Finish::Loss,
                });
            }
        }
        pair
    }

    /// How well other rules would have predicted the matches of this ladder.
    /// Each prediction knows only what came before it.
    ///
    /// The first `skip` rated matches are played but not judged, because all
    /// rules know nothing then. Compare rules on a few hundred matches or more:
    /// on a few, chance decides.
    pub fn review(&self, rules: &Mmr, skip: usize) -> Result<Fit, LadderError> {
        let mut other = Self::new(LadderRules::new(*rules))?;
        let (mut seen, mut judged) = (0, 0);
        let (mut loss, mut decided, mut right) = (0.0, 0.0, 0.0);
        for event in &self.events {
            if let Event::Match(report) = event
                && report.outcome.stake > 0.0
            {
                seen += 1;
                if seen > skip {
                    judged += 1;
                    let chances = other.chances(&report.sides, report.at_ms)?;
                    let places = report.outcome.ranking.places();
                    let first = places.iter().filter(|&&p| p == 1).count() as f64;
                    let won = |place: u32| if place == 1 { 1.0 / first } else { 0.0 };
                    // Halved, so that two sides count one match and not two.
                    loss += chances
                        .iter()
                        .zip(places)
                        .map(|(chance, &place)| (chance - won(place)).powi(2) / 2.0)
                        .sum::<f64>();
                    if first == 1.0 {
                        let best = chances.iter().copied().fold(0.0, f64::max);
                        let favorites = chances.iter().filter(|&&c| c == best).count() as f64;
                        decided += 1.0;
                        let winner = places.iter().position(|&p| p == 1);
                        if winner.is_some_and(|w| chances[w] == best) {
                            right += 1.0 / favorites;
                        }
                    }
                }
            }
            other.replay(std::slice::from_ref(event))?;
        }
        let part = |sum: f64, of: f64| if of > 0.0 { sum / of } else { 0.0 };
        Ok(Fit {
            matches: judged,
            loss: part(loss, judged as f64),
            favorite_won: part(right, decided),
        })
    }

    /// Everything but the rules, as lines of text. [`Ladder::from_text`] reads
    /// it again.
    pub fn to_text(&self) -> String {
        let mut text = format!("{HEADER}\n");
        for event in &self.events {
            text.push_str(&event.to_line());
            text.push('\n');
        }
        text
    }

    /// Read what [`Ladder::to_text`] wrote, and work it out with these rules.
    pub fn from_text(text: &str, rules: LadderRules) -> Result<Self, LadderError> {
        let mut ladder = Self::new(rules)?;
        let mut lines = text.lines().enumerate();
        if lines.next().is_none_or(|(_, line)| line != HEADER) {
            return Err(LadderError::Unreadable { line: 1 });
        }
        for (at, line) in lines {
            let wrong = LadderError::Unreadable { line: at + 1 };
            let event = Event::from_line(line).ok_or_else(|| wrong.clone())?;
            if ladder
                .events
                .last()
                .is_some_and(|e| e.at_ms() > event.at_ms())
            {
                return Err(wrong);
            }
            if let Event::Seed { skill, .. } = &event
                && ladder.rules.mmr.win_chance(&[*skill], &[*skill]).is_err()
            {
                return Err(wrong);
            }
            if let Event::Match(report) = &event
                && (ladder.check(report).is_err() || !ladder.ids.insert(report.id.clone()))
            {
                return Err(wrong);
            }
            ladder
                .replay(std::slice::from_ref(&event))
                .map_err(|_| wrong)?;
            ladder.events.push(event);
        }
        Ok(ladder)
    }

    fn position(&self, id: &str) -> Result<usize, LadderError> {
        let is_it = |event: &Event| matches!(event, Event::Match(r) if r.id == id);
        let found = self.events.iter().position(is_it);
        found.ok_or(LadderError::UnknownMatch)
    }

    fn insert(&mut self, event: Event) -> Result<(), LadderError> {
        let place = self.events.partition_point(|e| e.at_ms() <= event.at_ms());
        self.edit(|events| events.insert(place, event))
    }

    fn check(&self, report: &Report) -> Result<(), LadderError> {
        let mut names = BTreeSet::new();
        let fine = crate::validate_id(&report.id).is_ok()
            && report
                .sides
                .iter()
                .flatten()
                .all(|p| crate::validate_id(&p.player).is_ok() && names.insert(&p.player));
        if !fine {
            return Err(LadderError::Invalid);
        }
        let seats = self.seats(&report.sides, report.at_ms);
        self.rules.mmr.rate(&seats, &report.outcome)?;
        Ok(())
    }

    fn seats(&self, sides: &[Vec<Pilot>], at_ms: u64) -> Vec<Vec<Seat>> {
        let seat = |pilot: &Pilot| Seat {
            skill: self.skill(&pilot.player, at_ms),
            share: pilot.share,
            performance: pilot.performance,
        };
        sides
            .iter()
            .map(|side| side.iter().map(seat).collect())
            .collect()
    }

    /// Change the past and work it out again. If it cannot be worked out,
    /// nothing changes.
    fn edit(&mut self, change: impl FnOnce(&mut Vec<Event>)) -> Result<(), LadderError> {
        let mut events = self.events.clone();
        change(&mut events);
        let mut new = Self::new(self.rules.clone())?;
        new.replay(&events)?;
        (self.events, self.table) = (events, new.table);
        Ok(())
    }

    fn replay(&mut self, events: &[Event]) -> Result<(), LadderError> {
        for event in events {
            match event {
                Event::Match(report) => {
                    self.play(report)?;
                }
                Event::Season { keep, .. } => self.reset(*keep),
                Event::Seed {
                    at_ms,
                    player,
                    skill,
                } => {
                    let standing = Standing {
                        skill: *skill,
                        record: Record::default(),
                        streak: 0,
                        best: None,
                        last_ms: Some(*at_ms),
                    };
                    self.table.insert(player.clone(), standing);
                }
            }
        }
        Ok(())
    }

    fn reset(&mut self, keep: f64) {
        let start = self.rules.mmr.newcomer();
        for standing in self.table.values_mut() {
            let rating = start.rating + keep * (standing.skill.rating - start.rating);
            *standing = Standing {
                skill: Skill { rating, ..start },
                record: Record::default(),
                streak: 0,
                best: None,
                last_ms: standing.last_ms,
            };
        }
    }

    /// Move the skills and records by one match.
    fn play(&mut self, report: &Report) -> Result<Receipt, LadderError> {
        let seats = self.seats(&report.sides, report.at_ms);
        let mmr = &self.rules.mmr;
        let chances = mmr.chances(&seats)?;
        let after = mmr.rate(&seats, &report.outcome)?;
        let counts = report.outcome.stake > 0.0;
        let mut sides = Vec::with_capacity(seats.len());
        for (at, side) in report.sides.iter().enumerate() {
            let finish = report.result(at);
            let mut changes = Vec::with_capacity(side.len());
            for (pilot, (seat, &skill)) in side.iter().zip(seats[at].iter().zip(&after[at])) {
                let rank = |skill: &Skill| self.rules.rank(skill).map(str::to_string);
                changes.push(Change {
                    player: pilot.player.clone(),
                    before: seat.skill,
                    after: skill,
                    rank_before: rank(&seat.skill),
                    rank_after: rank(&skill),
                });
                if !counts {
                    continue;
                }
                let value = self.rules.value(&skill);
                let is_placed = skill.matches >= self.rules.placement_matches;
                let standing = self.table.entry(pilot.player.clone()).or_insert(Standing {
                    skill,
                    record: Record::default(),
                    streak: 0,
                    best: None,
                    last_ms: None,
                });
                standing.skill = skill;
                standing.record.add(finish);
                standing.streak = match finish {
                    Finish::Win => standing.streak.max(0) + 1,
                    Finish::Loss => standing.streak.min(0) - 1,
                    Finish::Draw => 0,
                };
                if is_placed {
                    standing.best = Some(standing.best.map_or(value, |best| best.max(value)));
                }
                standing.last_ms = Some(report.at_ms);
            }
            sides.push(changes);
        }
        Ok(Receipt { chances, sides })
    }

    fn rungs<'a>(
        &'a self,
        players: impl Iterator<Item = (&'a String, &'a Standing, Record)>,
    ) -> Vec<Rung<'a>> {
        let mut rungs: Vec<Rung<'a>> = players
            .map(|(name, standing, record)| Rung {
                place: 0,
                player: name,
                value: self.rules.value(&standing.skill),
                rank: self.rules.rank(&standing.skill),
                skill: standing.skill,
                record,
            })
            .collect();
        rungs.sort_by(|a, b| b.value.cmp(&a.value).then(a.player.cmp(b.player)));
        for at in 0..rungs.len() {
            rungs[at].place = match at.checked_sub(1).map(|up| &rungs[up]) {
                Some(up) if up.value == rungs[at].value => up.place,
                _ => at + 1,
            };
        }
        rungs
    }
}

impl Event {
    /// Fields between tabs, which no name can contain.
    fn to_line(&self) -> String {
        match self {
            Self::Season { at_ms, keep } => format!("season\t{at_ms}\t{keep}"),
            Self::Seed {
                at_ms,
                player,
                skill,
            } => format!(
                "seed\t{at_ms}\t{player}\t{}\t{}\t{}",
                skill.rating, skill.uncertainty, skill.matches
            ),
            Self::Match(report) => {
                let places: Vec<String> = report
                    .outcome
                    .ranking
                    .places()
                    .iter()
                    .map(u32::to_string)
                    .collect();
                let mut line = format!(
                    "match\t{}\t{}\t{}\t{}\t{}",
                    report.at_ms,
                    report.id,
                    places.join(","),
                    report.outcome.margin,
                    report.outcome.stake
                );
                for (at, side) in report.sides.iter().enumerate() {
                    for pilot in side {
                        let did = pilot.performance.map_or("-".to_string(), |p| p.to_string());
                        line += &format!("\t{at}\t{}\t{did}\t{}", pilot.share, pilot.player);
                    }
                }
                line
            }
        }
    }

    fn from_line(line: &str) -> Option<Self> {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields.as_slice() {
            ["season", at_ms, keep] => {
                let keep: f64 = keep.parse().ok()?;
                (0.0..=1.0).contains(&keep).then_some(())?;
                Some(Self::Season {
                    at_ms: at_ms.parse().ok()?,
                    keep,
                })
            }
            ["seed", at_ms, player, rating, uncertainty, matches] => {
                crate::validate_id(player).ok()?;
                Some(Self::Seed {
                    at_ms: at_ms.parse().ok()?,
                    player: player.to_string(),
                    skill: Skill {
                        rating: rating.parse().ok()?,
                        uncertainty: uncertainty.parse().ok()?,
                        matches: matches.parse().ok()?,
                    },
                })
            }
            ["match", at_ms, id, places, margin, stake, seats @ ..] if seats.len() % 4 == 0 => {
                let places: Option<Vec<u32>> = places.split(',').map(|p| p.parse().ok()).collect();
                let ranking = Ranking::from_places(&places?).ok()?;
                let mut sides = vec![Vec::new(); ranking.places().len()];
                for seat in seats.as_chunks::<4>().0 {
                    sides.get_mut(seat[0].parse::<usize>().ok()?)?.push(Pilot {
                        share: seat[1].parse().ok()?,
                        performance: match seat[2] {
                            "-" => None,
                            did => Some(did.parse().ok()?),
                        },
                        player: seat[3].to_string(),
                    });
                }
                let report = Report::new(id, at_ms.parse().ok()?, sides, ranking)
                    .with_margin(margin.parse().ok()?)
                    .with_stake(stake.parse().ok()?);
                Some(Self::Match(report))
            }
            _ => None,
        }
    }
}
