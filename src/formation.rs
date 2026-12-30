//! Forming matches of any [`Format`], alone or with a look ahead.
//!
//! A [`Group`] is one or more players who stay together; a solo player is a
//! group of one. [`form_match`] looks at the groups waiting for one format and
//! returns the preferred match, or the reason there is none. [`Planner`] does
//! the same for several formats at once and may advise a short, limited hold
//! when a better match is expected.
//!
//! Nothing here reads a clock, keeps a queue or reserves a player. The caller
//! supplies milliseconds on one clock of its own and acts on the answer.
//!
//! # Preference
//!
//! Among acceptable matches: more players, then the longest single wait, then
//! the smallest gap between side averages, then the smallest rating spread,
//! then the order of joining and id. Rating limits relax with the wait of the
//! longest-waiting group in the match.
//!
//! Once a group has waited for the format's patience time, the first two swap:
//! the longest-waiting group that can be placed is served, in the fullest match
//! that has it. Groups that cannot be placed are passed by.
//!
//! # Work
//!
//! Each search has a [`SearchLimit`]. If every relevant arrangement fits in about
//! a quarter of it, the answer is proven and marked [`SearchMethod::Complete`].
//! Otherwise a bounded search uses the rest and the answer is marked
//! [`SearchMethod::Bounded`]: any match it returns obeys every rule, but a
//! better one, or one at all, may have been missed.
//!
//! ```
//! use match_engine::format::Format;
//! use match_engine::formation::{Group, Outcome, SearchLimit, form_match};
//!
//! let duel = Format::equal_sides("duel", 2, 1, 1)?;
//! let waiting = [
//!     Group::solo("pilot-a", 1500, 0)?,
//!     Group::solo("pilot-b", 1900, 1_000)?,
//!     Group::solo("pilot-c", 1520, 2_000)?,
//! ];
//! let formation = form_match(&duel, &waiting, 5_000, SearchLimit::default())?;
//! let Outcome::Match(found) = formation.outcome else { panic!() };
//! assert_eq!(found.sides[0].players, ["pilot-a"]);
//! assert_eq!(found.sides[1].players, ["pilot-c"]);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
#![forbid(unsafe_code)]

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use crate::format::Format;
use crate::search::{Candidate, Gap, Searched, Unit, search};
use crate::validate_id;

/// Most players in one group. Groups above a format's side size are accepted
/// so that they can be reported as too large.
pub const MAX_GROUP_PLAYERS: usize = 64;
/// Most waiting groups, and separately most expected groups, in one call.
pub const MAX_GROUPS: usize = 1024;
/// Most formats in one [`Planner`].
pub const MAX_FORMATS: usize = 16;
/// Most distinct arrival times one look ahead examines, earliest first.
pub const MAX_ARRIVAL_TIMES: usize = 8;

/// Why a request was refused. Nothing changes when one is returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormationError {
    /// An id is empty, longer than 64 bytes, or has a control character.
    InvalidId,
    /// A group has no members or more than 64.
    GroupSize { players: usize },
    /// Two waiting groups, or two expected groups, share an id.
    DuplicateGroup(String),
    /// A player appears twice among waiting, or twice among expected, players.
    DuplicatePlayer(String),
    /// A waiting group joined after the supplied time.
    JoinedInFuture(String),
    /// More than 1024 waiting or expected groups.
    TooManyGroups,
    /// A search limit outside 1 to 100,000,000.
    InvalidSearchLimit,
    /// A planner needs 1 to 16 formats.
    FormatCount { formats: usize },
    /// Two formats of one planner share a name.
    DuplicateFormat(String),
    /// An entry names no format.
    NoFormat(String),
    /// An entry names a format the planner does not have.
    UnknownFormat { group: String, format: String },
    /// The supplied time is earlier than in the previous call.
    TimeWentBack { previous_ms: u64 },
}

impl std::fmt::Display for FormationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidId => write!(f, "ids must be 1 to 64 bytes, no control codes"),
            Self::GroupSize { players } => write!(f, "a group of {players}; 1 to 64 allowed"),
            Self::DuplicateGroup(id) => write!(f, "group {id} appears twice"),
            Self::DuplicatePlayer(id) => write!(f, "player {id} appears twice"),
            Self::JoinedInFuture(id) => write!(f, "group {id} joined after the supplied time"),
            Self::TooManyGroups => write!(f, "more than {MAX_GROUPS} groups"),
            Self::InvalidSearchLimit => write!(f, "search limit must be 1 to {}", SearchLimit::MAX),
            Self::FormatCount { formats } => write!(f, "{formats} formats; 1 to 16 allowed"),
            Self::DuplicateFormat(name) => write!(f, "format {name} appears twice"),
            Self::NoFormat(id) => write!(f, "group {id} waits for no format"),
            Self::UnknownFormat { group, format } => {
                write!(f, "group {group} waits for unknown format {format}")
            }
            Self::TimeWentBack { previous_ms } => {
                write!(f, "time is earlier than the previous {previous_ms} ms")
            }
        }
    }
}

impl std::error::Error for FormationError {}

/// One player and their rating.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Player {
    pub id: String,
    pub rating: i32,
}

impl Player {
    pub fn new(id: &str, rating: i32) -> Self {
        Self {
            id: id.to_string(),
            rating,
        }
    }
}

/// Players who are placed on one side together, or not at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    id: String,
    members: Vec<Player>,
    joined_ms: u64,
    bonus: u32,
}

impl Group {
    /// A group that joined at `joined_ms`. Its waiting time counts from then,
    /// whenever its members may have arrived on their own.
    pub fn new(id: &str, members: Vec<Player>, joined_ms: u64) -> Result<Self, FormationError> {
        if members.is_empty() || members.len() > MAX_GROUP_PLAYERS {
            return Err(FormationError::GroupSize {
                players: members.len(),
            });
        }
        let mut seen = BTreeSet::new();
        for name in std::iter::once(id).chain(members.iter().map(|m| m.id.as_str())) {
            validate_id(name).map_err(|_| FormationError::InvalidId)?;
        }
        for member in &members {
            if !seen.insert(member.id.as_str()) {
                return Err(FormationError::DuplicatePlayer(member.id.clone()));
            }
        }
        Ok(Self {
            id: id.to_string(),
            members,
            joined_ms,
            bonus: 0,
        })
    }

    /// A group of one, with the player's id as the group id.
    pub fn solo(player: &str, rating: i32, joined_ms: u64) -> Result<Self, FormationError> {
        Self::new(player, vec![Player::new(player, rating)], joined_ms)
    }

    /// Count every member as `points` stronger when sides are balanced, for
    /// the advantage of playing together. The rating spread is not affected.
    pub fn with_bonus(mut self, points: u32) -> Self {
        self.bonus = points;
        self
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn members(&self) -> &[Player] {
        &self.members
    }

    pub fn joined_ms(&self) -> u64 {
        self.joined_ms
    }

    pub fn bonus(&self) -> u32 {
        self.bonus
    }

    pub(crate) fn set_joined_ms(&mut self, joined_ms: u64) {
        self.joined_ms = joined_ms;
    }

    /// Change a member's rating. Returns whether it was different.
    pub(crate) fn set_rating(&mut self, player: &str, rating: i32) -> bool {
        match self.members.iter_mut().find(|m| m.id == player) {
            Some(member) if member.rating != rating => {
                member.rating = rating;
                true
            }
            _ => false,
        }
    }

    fn unit(&self) -> Unit {
        let ratings = || self.members.iter().map(|m| i64::from(m.rating));
        Unit {
            size: self.members.len(),
            strength: ratings().sum::<i64>() + i64::from(self.bonus) * self.members.len() as i64,
            lowest: ratings().min().unwrap_or(0),
            highest: ratings().max().unwrap_or(0),
            joined_ms: self.joined_ms,
        }
    }
}

/// Most steps one search may take. A step is one arrangement examined or one
/// comparable unit of preparation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchLimit(u64);

impl SearchLimit {
    /// The largest limit that can be set.
    pub const MAX: u64 = 100_000_000;

    /// Refuses zero and anything above [`SearchLimit::MAX`].
    pub fn new(steps: u64) -> Result<Self, FormationError> {
        if !(1..=Self::MAX).contains(&steps) {
            return Err(FormationError::InvalidSearchLimit);
        }
        Ok(Self(steps))
    }

    pub fn steps(&self) -> u64 {
        self.0
    }
}

impl Default for SearchLimit {
    /// 200,000 steps.
    fn default() -> Self {
        Self(200_000)
    }
}

/// How an answer was reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchMethod {
    /// Proven: the preferred match, or proof that none is acceptable.
    Complete,
    /// The limit was too small for a proof. The match, if any, obeys every
    /// rule but need not be the preferred one.
    Bounded,
}

/// The work behind one answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchReport {
    pub method: SearchMethod,
    /// Partial and whole arrangements examined.
    pub arrangements: u64,
    /// Steps used, arrangements included. Never above `limit`.
    pub steps: u64,
    pub limit: u64,
}

/// An exact difference between two side averages, in rating points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AverageGap {
    numerator: u64,
    denominator: u64,
}

impl AverageGap {
    fn new(gap: Gap) -> Self {
        let (points, over) = (gap.points.unsigned_abs(), gap.over.unsigned_abs().max(1));
        let (mut a, mut b) = (points, over);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        Self {
            numerator: points / a.max(1),
            denominator: over / a.max(1),
        }
    }

    /// The gap as a reduced fraction.
    pub fn fraction(&self) -> (u64, u64) {
        (self.numerator, self.denominator)
    }

    /// The gap in whole points, rounded up.
    pub fn points_rounded_up(&self) -> u64 {
        self.numerator.div_ceil(self.denominator)
    }

    /// Whether this gap is smaller than `other` by at least `margin` points.
    fn improves_on(&self, other: &Self, margin: u32) -> bool {
        let (new, old) = (
            i128::from(self.numerator) * i128::from(other.denominator),
            i128::from(other.numerator) * i128::from(self.denominator),
        );
        let over = i128::from(self.denominator) * i128::from(other.denominator);
        old > new && old - new >= i128::from(margin) * over
    }
}

impl Ord for AverageGap {
    fn cmp(&self, other: &Self) -> Ordering {
        (u128::from(self.numerator) * u128::from(other.denominator))
            .cmp(&(u128::from(other.numerator) * u128::from(self.denominator)))
    }
}

impl PartialOrd for AverageGap {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl std::fmt::Display for AverageGap {
    /// Points with two decimals, rounded down.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let whole = self.numerator / self.denominator;
        let hundredths = self.numerator % self.denominator * 100 / self.denominator;
        write!(f, "{whole}.{hundredths:02}")
    }
}

/// One side of a match, longest-waiting group first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormedSide {
    pub groups: Vec<String>,
    pub players: Vec<String>,
    /// Sum of the ratings with group bonuses, as used for balance.
    pub strength: i64,
}

/// A match that obeys every rule of its format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormedMatch {
    pub format: String,
    /// In the order of the format's sides. Sides with the same rules are
    /// ordered by their longest-waiting group.
    pub sides: Vec<FormedSide>,
    pub players: usize,
    /// Wait of the longest-waiting group in the match.
    pub longest_wait_ms: u64,
    /// The longest-waiting group has waited for the format's patience time, so
    /// serving it came before a fuller match without it.
    pub out_of_patience: bool,
    /// Gap between the strongest and weakest side averages.
    pub balance_gap: AverageGap,
    /// The balance limit this match was held to, if the format has one.
    pub balance_limit: Option<u32>,
    /// Difference between the highest and lowest rated player.
    pub rating_spread: u32,
    /// The spread limit this match was held to, if the format has one.
    pub spread_limit: Option<u32>,
    /// Earliest time at which these groups had all joined and the limits
    /// allowed this match.
    pub possible_since_ms: u64,
}

impl FormedMatch {
    /// Ids of every group in the match.
    pub fn group_ids(&self) -> impl Iterator<Item = &str> {
        self.sides
            .iter()
            .flat_map(|s| s.groups.iter().map(String::as_str))
    }

    /// The index of the side a player is on.
    pub fn side_of(&self, player: &str) -> Option<usize> {
        self.sides
            .iter()
            .position(|side| side.players.iter().any(|p| p == player))
    }

    /// Ids of every player in the match.
    pub fn player_ids(&self) -> impl Iterator<Item = &str> {
        self.sides
            .iter()
            .flat_map(|s| s.players.iter().map(String::as_str))
    }
}

/// Why there is no match to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoMatchReason {
    /// Fewer players than the smallest match. Players in groups too large for
    /// the format are not counted.
    NotEnoughPlayers { waiting: usize, needed: usize },
    /// Enough players, but whole groups cannot fill the sides.
    GroupsDoNotFit,
    /// The sides can be filled, but every way breaks a rating limit.
    OutsideLimits,
    /// Nothing acceptable was found before the search limit. One may exist.
    SearchLimitReached,
    /// A match was possible, but `format` is starting with some of its players.
    PlayersTaken { format: String },
}

/// A match, or why not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Match(FormedMatch),
    NoMatch(NoMatchReason),
}

/// The answer of [`form_match`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Formation {
    pub outcome: Outcome,
    /// Groups that can never play this format because no side holds them,
    /// sorted by id.
    pub too_large: Vec<String>,
    pub search: SearchReport,
}

/// Find the preferred match for one format among the waiting groups.
///
/// The order of `waiting` never matters. Every group is taken to be waiting
/// for this format.
pub fn form_match(
    format: &Format,
    waiting: &[Group],
    now_ms: u64,
    limit: SearchLimit,
) -> Result<Formation, FormationError> {
    let queue = in_queue_order(waiting.iter())?;
    refuse_future(&queue, now_ms)?;
    let (queue, too_large) = split_too_large(format, &queue);
    let (result, _) = run_search(format, &queue, now_ms, limit.steps());
    Ok(Formation {
        outcome: match result.found {
            Ok(found) => Outcome::Match(found),
            Err(reason) => Outcome::NoMatch(reason),
        },
        too_large,
        search: result.report,
    })
}

/// Check ids and sort by joining time, then id.
fn in_queue_order<'a>(
    groups: impl Iterator<Item = &'a Group>,
) -> Result<Vec<&'a Group>, FormationError> {
    let mut queue: Vec<&Group> = groups.take(MAX_GROUPS + 1).collect();
    if queue.len() > MAX_GROUPS {
        return Err(FormationError::TooManyGroups);
    }
    queue.sort_by(|a, b| (a.joined_ms, &a.id).cmp(&(b.joined_ms, &b.id)));
    let mut groups = BTreeSet::new();
    let mut players = BTreeSet::new();
    for group in &queue {
        if !groups.insert(group.id.as_str()) {
            return Err(FormationError::DuplicateGroup(group.id.clone()));
        }
        for member in &group.members {
            if !players.insert(member.id.as_str()) {
                return Err(FormationError::DuplicatePlayer(member.id.clone()));
            }
        }
    }
    Ok(queue)
}

fn refuse_future(queue: &[&Group], now_ms: u64) -> Result<(), FormationError> {
    // Sorted by joining time, so the last group is the newest.
    match queue.last() {
        Some(group) if group.joined_ms > now_ms => {
            Err(FormationError::JoinedInFuture(group.id.clone()))
        }
        _ => Ok(()),
    }
}

fn split_too_large<'a>(format: &Format, queue: &[&'a Group]) -> (Vec<&'a Group>, Vec<String>) {
    let largest = format.largest_group();
    let (fitting, large): (Vec<&Group>, Vec<&Group>) =
        queue.iter().partition(|g| g.members.len() <= largest);
    let mut large: Vec<String> = large.iter().map(|g| g.id.clone()).collect();
    large.sort_unstable();
    (fitting, large)
}

/// A search result in public terms.
#[derive(Clone)]
struct Answer {
    found: Result<FormedMatch, NoMatchReason>,
    report: SearchReport,
}

/// Search groups already in queue order and small enough for the format. Also
/// returns the joining time of the longest-waiting group in the match.
fn run_search(format: &Format, queue: &[&Group], now_ms: u64, limit: u64) -> (Answer, u64) {
    let waiting: usize = queue.iter().map(|g| g.members.len()).sum();
    let needed = format.smallest_match();
    if waiting < needed {
        let answer = Answer {
            found: Err(NoMatchReason::NotEnoughPlayers { waiting, needed }),
            report: SearchReport {
                method: SearchMethod::Complete,
                arrangements: 0,
                steps: 0,
                limit,
            },
        };
        return (answer, u64::MAX);
    }
    let units: Vec<Unit> = queue.iter().map(|g| g.unit()).collect();
    let searched = search(format, &units, now_ms, limit);
    let report = SearchReport {
        method: if searched.complete {
            SearchMethod::Complete
        } else {
            SearchMethod::Bounded
        },
        arrangements: searched.arrangements,
        steps: searched.steps,
        limit,
    };
    let Searched { best, fits, .. } = searched;
    let Some(best) = best else {
        let reason = match (report.method, fits) {
            (SearchMethod::Complete, Some(false)) => NoMatchReason::GroupsDoNotFit,
            (SearchMethod::Complete, Some(true)) => NoMatchReason::OutsideLimits,
            _ => NoMatchReason::SearchLimitReached,
        };
        let answer = Answer {
            found: Err(reason),
            report,
        };
        return (answer, u64::MAX);
    };
    let (found, joined) = describe(format, queue, &units, &best, now_ms);
    let answer = Answer {
        found: Ok(found),
        report,
    };
    (answer, joined)
}

fn describe(
    format: &Format,
    queue: &[&Group],
    units: &[Unit],
    best: &Candidate,
    now_ms: u64,
) -> (FormedMatch, u64) {
    let sides: Vec<FormedSide> = best
        .sides
        .iter()
        .map(|side| FormedSide {
            groups: side.iter().map(|&i| queue[i].id.clone()).collect(),
            players: side
                .iter()
                .flat_map(|&i| queue[i].members.iter().map(|m| m.id.clone()))
                .collect(),
            strength: side.iter().map(|&i| units[i].strength).sum(),
        })
        .collect();
    let joined = || best.sides.iter().flatten().map(|&i| units[i].joined_ms);
    let first = joined().min().unwrap_or(now_ms);
    let last = joined().max().unwrap_or(now_ms);
    let waited = now_ms.saturating_sub(first);
    let balance_gap = AverageGap::new(best.gap);
    let rating_spread = u32::try_from(best.spread).unwrap_or(u32::MAX);
    // The match is acceptable now, so each wait exists and is no longer than
    // the wait so far.
    let relaxed = [
        format
            .balance_limit()
            .and_then(|l| l.wait_until_allows(balance_gap.points_rounded_up())),
        format
            .spread_limit()
            .and_then(|l| l.wait_until_allows(u64::from(rating_spread))),
    ];
    let relaxed = relaxed.into_iter().flatten().max().unwrap_or(0);
    let found = FormedMatch {
        format: format.name().to_string(),
        players: sides.iter().map(|s| s.players.len()).sum(),
        sides,
        longest_wait_ms: waited,
        out_of_patience: format.out_of_patience(waited),
        balance_gap,
        balance_limit: format.balance_limit().map(|l| l.after(waited)),
        rating_spread,
        spread_limit: format.spread_limit().map(|l| l.after(waited)),
        possible_since_ms: last.max(first.saturating_add(relaxed)),
    };
    (found, first)
}

// ---------------------------------------------------------------------------
// Looking ahead
// ---------------------------------------------------------------------------

/// A group and the formats it is willing to play.
///
/// In the list of expected groups, the group's joining time is the time it is
/// expected to arrive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub group: Group,
    /// Names of one or more of the planner's formats.
    pub formats: Vec<String>,
}

impl Entry {
    pub fn new(group: Group, formats: &[&str]) -> Self {
        Self {
            group,
            formats: formats.iter().map(|f| f.to_string()).collect(),
        }
    }
}

/// When a match that could start may be held for a better one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HoldPolicy {
    /// Longest hold, from the moment the format first had a possible match.
    pub max_hold_ms: u64,
    /// Points by which the balance gap must shrink to justify a hold when the
    /// expected match is not fuller. It must always shrink by something.
    pub min_balance_gain: u32,
}

/// When players waiting for a nearly full larger format are kept from smaller
/// ones. A format is larger when its largest match has more players.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeepPolicy {
    /// The larger format counts as nearly full when it misses at most this
    /// many players for its smallest match.
    pub max_missing: usize,
    /// Longest time players are kept, both from the moment the larger format
    /// became nearly full and from the moment the smaller one had a match.
    pub max_keep_ms: u64,
}

/// What a [`Planner`] may do besides starting matches. The default is nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LookAhead {
    pub hold: Option<HoldPolicy>,
    pub keep: Option<KeepPolicy>,
}

impl LookAhead {
    /// No holding and no keeping.
    pub const OFF: Self = Self {
        hold: None,
        keep: None,
    };
}

/// Why a match should start now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartReason {
    /// The planner has no [`HoldPolicy`].
    LookAheadOff,
    /// The match serves a group that has waited for the patience time. Such a
    /// match is never held.
    OutOfPatience,
    /// Nobody is expected for this format.
    NobodyExpected,
    /// The players expected in time do not improve the match enough.
    NoBetterMatchExpected,
    /// The hold limit has passed, or passes before anyone arrives.
    HoldLimitReached,
}

/// Why a format should wait.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HoldReason {
    /// The expected match has more players.
    FullerMatch { players: usize },
    /// The expected match is better balanced.
    BetterBalance { expected_gap: AverageGap },
    /// A match was possible, but some of its players are being kept for the
    /// larger or held match of `format`.
    KeptFor { format: String },
}

/// What to do about one format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Start this match now.
    Start {
        found: FormedMatch,
        reason: StartReason,
    },
    /// Wait, and ask again at `until_ms` or when the queue changes. That can be
    /// before the expected players arrive, when somebody runs out of patience
    /// first.
    Hold {
        until_ms: u64,
        reason: HoldReason,
        /// The match that could start now. `None` with
        /// [`HoldReason::KeptFor`], whose players belong to the other format.
        possible_now: Option<FormedMatch>,
    },
    /// Nothing can start.
    NoMatch(NoMatchReason),
}

/// The decision for one format, with what a host needs to explain it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatDecision {
    pub format: String,
    pub decision: Decision,
    /// Waiting groups that can never play this format, sorted by id.
    pub too_large: Vec<String>,
    /// The search for a match that can start now, among every group waiting for
    /// this format.
    pub search: SearchReport,
}

/// The work behind one plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WorkReport {
    pub searches: u32,
    pub arrangements: u64,
    pub steps: u64,
    /// Sum of the limits of the searches that ran. Never below `steps`.
    pub limit: u64,
}

/// One decision for each format. No player is in more than one of the matches
/// it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Sorted by format name.
    pub decisions: Vec<FormatDecision>,
    pub work: WorkReport,
    /// Indexes of the decisions to start, most preferred first.
    start_order: Vec<usize>,
}

impl Plan {
    /// The decision for one format.
    pub fn decision(&self, format: &str) -> Option<&Decision> {
        self.decisions
            .iter()
            .find(|d| d.format == format)
            .map(|d| &d.decision)
    }

    /// Matches to start now, most preferred first. A host that cannot start all
    /// of them must take them in this order, or a group can be passed over
    /// again and again.
    pub fn starts(&self) -> impl Iterator<Item = &FormedMatch> {
        self.start_order
            .iter()
            .filter_map(|&at| match &self.decisions[at].decision {
                Decision::Start { found, .. } => Some(found),
                _ => None,
            })
    }
}

/// Decides for several formats at once, with an optional look ahead.
///
/// The planner keeps no queue. Its only memory is, for each format, the time
/// since when a match has been possible and the time since when it has been
/// nearly full, plus the last time it was given. Those times are what stops a
/// changing queue, or expected players who never come, from extending a hold.
/// Keep one planner for as long as the queue it serves; replacing it forgets
/// them.
///
/// The possible-since time is cleared only when a complete search proves that
/// no match is possible, or when a start leaves too few players. After starting
/// matches, call [`Planner::decide`] again with the remaining groups until
/// nothing starts. That also finds a second match of the same format.
#[derive(Debug, Clone)]
pub struct Planner {
    formats: Vec<Format>,
    look_ahead: LookAhead,
    limit: SearchLimit,
    now_ms: u64,
    possible_since: BTreeMap<usize, u64>,
    nearly_full_since: BTreeMap<usize, u64>,
}

/// Who has a claim on a waiting group during one plan.
#[derive(Clone, Copy)]
enum Claim {
    Started(usize),
    Kept { by: usize, until_ms: u64 },
}

/// Everything known about one format during one plan.
struct Desk<'a> {
    /// Groups waiting for this format that fit it.
    queue: Vec<&'a Group>,
    expected: Vec<&'a Group>,
    too_large: Vec<String>,
    /// Best match when nobody is kept or claimed.
    full: Answer,
    decision: Option<Decision>,
}

impl Planner {
    /// `limit` applies to each search. A plan runs at most one search for each
    /// format, one for each format again after each match it settles, and one
    /// limit's worth of look ahead for each match it settles.
    pub fn new(
        formats: Vec<Format>,
        look_ahead: LookAhead,
        limit: SearchLimit,
    ) -> Result<Self, FormationError> {
        if formats.is_empty() || formats.len() > MAX_FORMATS {
            return Err(FormationError::FormatCount {
                formats: formats.len(),
            });
        }
        let mut planner = Self::without_formats(look_ahead, limit);
        for format in formats {
            planner.add_format(format)?;
        }
        Ok(planner)
    }

    pub(crate) fn without_formats(look_ahead: LookAhead, limit: SearchLimit) -> Self {
        Self {
            formats: Vec::new(),
            look_ahead,
            limit,
            now_ms: 0,
            possible_since: BTreeMap::new(),
            nearly_full_since: BTreeMap::new(),
        }
    }

    /// Add a format without forgetting what is known about the others.
    pub fn add_format(&mut self, format: Format) -> Result<(), FormationError> {
        if self.formats.len() >= MAX_FORMATS {
            return Err(FormationError::FormatCount {
                formats: self.formats.len() + 1,
            });
        }
        let at = match self
            .formats
            .binary_search_by(|f| f.name().cmp(format.name()))
        {
            Ok(_) => {
                return Err(FormationError::DuplicateFormat(format.name().to_string()));
            }
            Err(at) => at,
        };
        self.formats.insert(at, format);
        // The two clocks are kept by position in the sorted list.
        for clock in [&mut self.possible_since, &mut self.nearly_full_since] {
            *clock = std::mem::take(clock)
                .into_iter()
                .map(|(index, since)| (index + usize::from(index >= at), since))
                .collect();
        }
        Ok(())
    }

    /// The formats, sorted by name.
    pub fn formats(&self) -> &[Format] {
        &self.formats
    }

    /// Since when a match of this format has been possible without a break.
    pub fn possible_since(&self, format: &str) -> Option<u64> {
        let index = self.formats.iter().position(|f| f.name() == format)?;
        self.possible_since.get(&index).copied()
    }

    /// Decide what each format should do now.
    ///
    /// Matches are settled one at a time in the order of preference in the
    /// [module documentation](self), across all formats, and then by format
    /// name. An expected entry is ignored when its time has passed or when one
    /// of its players, or its id, is already waiting.
    pub fn decide(
        &mut self,
        waiting: &[Entry],
        expected: &[Entry],
        now_ms: u64,
    ) -> Result<Plan, FormationError> {
        let plan = self.decide_only(waiting, expected, now_ms, usize::MAX)?;
        // Drop the memory of formats that a start has left short of players.
        let started: BTreeSet<&str> = plan.starts().flat_map(FormedMatch::group_ids).collect();
        for (index, format) in self.formats.iter().enumerate() {
            let left: usize = waiting
                .iter()
                .filter(|e| e.formats.iter().any(|f| f == format.name()))
                .filter(|e| !started.contains(e.group.id()))
                .map(|e| e.group.members.len())
                .filter(|&members| members <= format.largest_group())
                .sum();
            if left < format.smallest_match() {
                self.possible_since.remove(&index);
            }
        }
        Ok(plan)
    }

    /// [`Planner::decide`] without the belief that every start will happen. The
    /// caller must decide again after starting a match.
    ///
    /// The caller uses only the first `wanted` starts of the plan. Without look
    /// ahead the plan ends there and says nothing useful about the formats not
    /// settled yet. With zero it is always complete.
    pub(crate) fn decide_only(
        &mut self,
        waiting: &[Entry],
        expected: &[Entry],
        now_ms: u64,
        wanted: usize,
    ) -> Result<Plan, FormationError> {
        if now_ms < self.now_ms {
            return Err(FormationError::TimeWentBack {
                previous_ms: self.now_ms,
            });
        }
        let queue = in_queue_order(waiting.iter().map(|e| &e.group))?;
        refuse_future(&queue, now_ms)?;
        let coming = in_queue_order(expected.iter().map(|e| &e.group))?;
        let waiting_for = self.requests(waiting)?;
        let expected_for = self.requests(expected)?;
        // Everything is valid from here on, so the memory may change.
        self.now_ms = now_ms;

        let here: BTreeSet<&str> = queue.iter().map(|g| g.id.as_str()).collect();
        let players_here: BTreeSet<&str> = queue
            .iter()
            .flat_map(|g| g.members.iter().map(|m| m.id.as_str()))
            .collect();
        let still_coming: Vec<&Group> = coming
            .into_iter()
            .filter(|g| {
                g.joined_ms > now_ms
                    && !here.contains(g.id.as_str())
                    && !g
                        .members
                        .iter()
                        .any(|m| players_here.contains(m.id.as_str()))
            })
            .collect();

        let mut work = WorkReport::default();
        let mut desks = Vec::with_capacity(self.formats.len());
        for (index, format) in self.formats.iter().enumerate() {
            let own: Vec<&Group> = chosen(&queue, &waiting_for, index);
            let (own, too_large) = split_too_large(format, &own);
            let coming = chosen(&still_coming, &expected_for, index);
            let (coming, _) = split_too_large(format, &coming);
            let (full, _) = counted_search(format, &own, now_ms, self.limit.steps(), &mut work);
            desks.push(Desk {
                queue: own,
                expected: coming,
                too_large,
                full,
                decision: None,
            });
        }
        self.update_clocks(&desks);
        let mut claims = self.keep_for_larger(&desks);
        let start_order = self.settle(&mut desks, &mut claims, &mut work, wanted);
        self.explain_the_rest(&mut desks, &claims);

        let decisions = desks
            .into_iter()
            .zip(&self.formats)
            .map(|(desk, format)| FormatDecision {
                format: format.name().to_string(),
                decision: desk.decision.unwrap_or(Decision::NoMatch(
                    NoMatchReason::NotEnoughPlayers {
                        waiting: 0,
                        needed: format.smallest_match(),
                    },
                )),
                too_large: desk.too_large,
                search: desk.full.report,
            })
            .collect();
        Ok(Plan {
            decisions,
            work,
            start_order,
        })
    }

    /// Map each group id to the formats it asked for.
    fn requests<'a>(
        &self,
        entries: &'a [Entry],
    ) -> Result<BTreeMap<&'a str, BTreeSet<usize>>, FormationError> {
        let mut requests = BTreeMap::new();
        for entry in entries {
            if entry.formats.is_empty() {
                return Err(FormationError::NoFormat(entry.group.id.clone()));
            }
            let mut indexes = BTreeSet::new();
            for name in &entry.formats {
                let index = self
                    .formats
                    .binary_search_by(|f| f.name().cmp(name))
                    .map_err(|_| FormationError::UnknownFormat {
                        group: entry.group.id.clone(),
                        format: name.clone(),
                    })?;
                indexes.insert(index);
            }
            requests.insert(entry.group.id.as_str(), indexes);
        }
        Ok(requests)
    }

    fn update_clocks(&mut self, desks: &[Desk]) {
        for (index, desk) in desks.iter().enumerate() {
            match &desk.full.found {
                Ok(found) => {
                    let since = self.possible_since.entry(index).or_insert(u64::MAX);
                    *since = (*since).min(found.possible_since_ms);
                }
                Err(_) if desk.full.report.method == SearchMethod::Complete => {
                    self.possible_since.remove(&index);
                }
                // Not finding a match is no proof that there is none.
                Err(_) => {}
            }
            let missing = match desk.full.found {
                Err(NoMatchReason::NotEnoughPlayers { waiting, needed }) => needed - waiting,
                _ => 0,
            };
            let near = self.look_ahead.keep.map_or(0, |k| k.max_missing);
            if (1..=near).contains(&missing) {
                self.nearly_full_since.entry(index).or_insert(self.now_ms);
            } else {
                self.nearly_full_since.remove(&index);
            }
        }
    }

    /// Reserve the players of nearly full formats against smaller ones.
    fn keep_for_larger<'a>(&self, desks: &[Desk<'a>]) -> Claims<'a> {
        let mut claims = Claims::default();
        let Some(keep) = self.look_ahead.keep else {
            return claims;
        };
        for (&larger, &near_since) in &self.nearly_full_since {
            for (smaller, format) in self.formats.iter().enumerate() {
                if format.largest_match() >= self.formats[larger].largest_match() {
                    continue;
                }
                // Nobody is kept from a match that serves a group out of
                // patience, however often the larger format is nearly full.
                if matches!(&desks[smaller].full.found, Ok(found) if found.out_of_patience) {
                    continue;
                }
                let since = self
                    .possible_since
                    .get(&smaller)
                    .map_or(near_since, |&s| s.min(near_since));
                let until_ms = since
                    .saturating_add(keep.max_keep_ms)
                    .min(self.next_out_of_patience(smaller, &desks[smaller]));
                if until_ms <= self.now_ms {
                    continue;
                }
                for group in &desks[larger].queue {
                    let claim = claims
                        .kept
                        .entry((smaller, group.id.as_str()))
                        .or_insert((larger, until_ms));
                    if until_ms > claim.1 {
                        *claim = (larger, until_ms);
                    }
                }
            }
        }
        claims
    }

    /// When the next group waiting for a format runs out of patience. The host
    /// must ask again then, because the preference changes.
    fn next_out_of_patience(&self, index: usize, desk: &Desk) -> u64 {
        let Some(patience) = self.formats[index].patience_ms() else {
            return u64::MAX;
        };
        desk.queue
            .iter()
            .map(|g| g.joined_ms.saturating_add(patience))
            .find(|&at| at > self.now_ms)
            .unwrap_or(u64::MAX)
    }

    /// Settle matches one at a time, the preferred one across formats first.
    /// Returns the formats that start, in that order. Without look ahead it
    /// stops after `wanted` starts; with it, every match settled can change how
    /// long later holds may last.
    fn settle<'a>(
        &mut self,
        desks: &mut [Desk<'a>],
        claims: &mut Claims<'a>,
        work: &mut WorkReport,
        wanted: usize,
    ) -> Vec<usize> {
        let mut start_order = Vec::new();
        let mut offers: Vec<Option<(FormedMatch, u64)>> = Vec::new();
        for (index, desk) in desks.iter().enumerate() {
            offers.push(self.offer(index, desk, claims, work));
        }
        loop {
            let mut next: Option<usize> = None;
            for (index, offer) in offers.iter().enumerate() {
                let better = match (offer, next.and_then(|n| offers[n].as_ref())) {
                    (Some(offer), Some(best)) => preferred(offer, best),
                    (Some(_), None) => true,
                    (None, _) => false,
                };
                if better {
                    next = Some(index);
                }
            }
            let Some(index) = next else {
                return start_order;
            };
            let Some((found, _)) = offers[index].take() else {
                return start_order;
            };
            let settled = self.start_or_hold(index, found, desks, claims, work);
            for (group, claim) in settled.claims {
                claims.taken.insert(group, claim);
            }
            if matches!(settled.decision, Decision::Start { .. }) {
                start_order.push(index);
            }
            desks[index].decision = Some(settled.decision);
            if self.look_ahead == LookAhead::OFF && start_order.len() == wanted {
                return start_order;
            }
            for (other, offer) in offers.iter_mut().enumerate() {
                let lost = offer.as_ref().is_some_and(|(found, _)| {
                    found.group_ids().any(|id| claims.taken.contains_key(id))
                });
                if lost {
                    *offer = self.offer(other, &desks[other], claims, work);
                }
            }
        }
    }

    /// The best match for a format from the groups nobody has claimed.
    fn offer(
        &self,
        index: usize,
        desk: &Desk,
        claims: &Claims,
        work: &mut WorkReport,
    ) -> Option<(FormedMatch, u64)> {
        let free = claims.free(index, &desk.queue);
        // The best of all groups is also the best of any part that has it.
        if let Ok(found) = &desk.full.found
            && found.group_ids().all(|id| claims.on(index, id).is_none())
        {
            return Some((found.clone(), self.now_ms - found.longest_wait_ms));
        }
        if free.len() == desk.queue.len() {
            return None;
        }
        let format = &self.formats[index];
        let (answer, joined) = counted_search(format, &free, self.now_ms, self.limit.steps(), work);
        answer.found.ok().map(|found| (found, joined))
    }

    fn start_or_hold<'a>(
        &mut self,
        index: usize,
        found: FormedMatch,
        desks: &[Desk<'a>],
        claims: &Claims,
        work: &mut WorkReport,
    ) -> Settled<'a> {
        // A bounded search of every group can miss what a smaller one finds.
        let since = self.possible_since.entry(index).or_insert(u64::MAX);
        *since = (*since).min(found.possible_since_ms);
        let desk = &desks[index];
        let chosen: BTreeSet<&str> = found.group_ids().collect();
        let mut held: BTreeSet<&'a str> = desk
            .queue
            .iter()
            .map(|g| g.id.as_str())
            .filter(|id| chosen.contains(id))
            .collect();
        let reason = match self.look_ahead.hold {
            None => StartReason::LookAheadOff,
            Some(_) if found.out_of_patience => StartReason::OutOfPatience,
            Some(_) if desk.expected.is_empty() => StartReason::NobodyExpected,
            Some(policy) => {
                match self.better_later(index, &found, policy, &mut held, desks, claims, work) {
                    Ok((until_ms, reason)) => {
                        let claim = Claim::Kept {
                            by: index,
                            until_ms,
                        };
                        return Settled {
                            claims: held.into_iter().map(|id| (id, claim)).collect(),
                            decision: Decision::Hold {
                                until_ms,
                                reason,
                                possible_now: Some(found),
                            },
                        };
                    }
                    Err(reason) => reason,
                }
            }
        };
        Settled {
            claims: held
                .into_iter()
                .map(|id| (id, Claim::Started(index)))
                .collect(),
            decision: Decision::Start { found, reason },
        }
    }

    /// The first arrival that makes a hold worthwhile. On success `held` also
    /// has the other waiting groups the expected match needs.
    #[allow(clippy::too_many_arguments)]
    fn better_later<'a>(
        &self,
        index: usize,
        now: &FormedMatch,
        policy: HoldPolicy,
        held: &mut BTreeSet<&'a str>,
        desks: &[Desk<'a>],
        claims: &Claims,
        work: &mut WorkReport,
    ) -> Result<(u64, HoldReason), StartReason> {
        let desk = &desks[index];
        // Later than its patience time, this match would start as it is.
        let joined = self.now_ms - now.longest_wait_ms;
        let patience = self.formats[index].patience_ms().unwrap_or(u64::MAX);
        let deadline = self
            .hold_deadline(index, policy, held, desks)
            .min(joined.saturating_add(patience));
        let mut times: Vec<u64> = desk
            .expected
            .iter()
            .map(|g| g.joined_ms)
            .filter(|&at| at <= deadline)
            .collect();
        times.dedup();
        times.truncate(MAX_ARRIVAL_TIMES);
        if deadline <= self.now_ms || times.is_empty() {
            return Err(StartReason::HoldLimitReached);
        }
        let share = (self.limit.steps() / times.len() as u64).max(1);
        let free = claims.free(index, &desk.queue);
        for at in times {
            // Expected groups all join after the waiting ones, so this stays
            // in queue order.
            let mut later = free.clone();
            later.extend(desk.expected.iter().filter(|g| g.joined_ms <= at));
            let (answer, _) = counted_search(&self.formats[index], &later, at, share, work);
            let Ok(then) = answer.found else { continue };
            let Some(reason) = improvement(now, &then, policy, (self.now_ms, at)) else {
                continue;
            };
            let used: BTreeSet<&str> = then.group_ids().collect();
            if !desk.expected.iter().any(|g| used.contains(g.id.as_str())) {
                continue;
            }
            let mut both = held.clone();
            both.extend(
                free.iter()
                    .map(|g| g.id.as_str())
                    .filter(|id| used.contains(id)),
            );
            if at <= self.hold_deadline(index, policy, &both, desks) {
                // A group of any format concerned may run out of patience before
                // the arrival; the choice must be made again then.
                let until_ms = (0..desks.len())
                    .filter(|&other| self.concerns(index, other, &both, desks))
                    .map(|other| self.next_out_of_patience(other, &desks[other]))
                    .fold(at, u64::min);
                *held = both;
                return Ok((until_ms, reason));
            }
        }
        Err(StartReason::NoBetterMatchExpected)
    }

    /// Latest time to which `held` groups may be held: the hold limit of this
    /// format, and of every other format in which one of them is waiting.
    fn hold_deadline(
        &self,
        index: usize,
        policy: HoldPolicy,
        held: &BTreeSet<&str>,
        desks: &[Desk],
    ) -> u64 {
        self.possible_since
            .iter()
            .filter(|&(&other, _)| self.concerns(index, other, held, desks))
            .map(|(_, since)| since.saturating_add(policy.max_hold_ms))
            .min()
            .unwrap_or(self.now_ms)
    }

    /// Whether holding these groups for `index` affects the format `other`.
    fn concerns(&self, index: usize, other: usize, held: &BTreeSet<&str>, desks: &[Desk]) -> bool {
        other == index
            || desks[other]
                .queue
                .iter()
                .any(|g| held.contains(g.id.as_str()))
    }

    /// Give a reason to every format that got no match of its own.
    fn explain_the_rest(&self, desks: &mut [Desk], claims: &Claims) {
        for (index, desk) in desks.iter_mut().enumerate() {
            if desk.decision.is_some() {
                continue;
            }
            desk.decision = Some(match &desk.full.found {
                Err(reason) => Decision::NoMatch(reason.clone()),
                Ok(found) => {
                    let mut waits: Option<(u64, usize)> = None;
                    let mut taken = None;
                    for id in found.group_ids() {
                        match claims.on(index, id) {
                            Some(Claim::Started(by)) => taken = taken.or(Some(by)),
                            Some(Claim::Kept { by, until_ms }) => {
                                let wait = (until_ms, by);
                                waits = Some(waits.map_or(wait, |w| w.min(wait)));
                            }
                            None => {}
                        }
                    }
                    let name = |i: usize| self.formats[i].name().to_string();
                    match (taken, waits) {
                        (Some(by), _) => {
                            Decision::NoMatch(NoMatchReason::PlayersTaken { format: name(by) })
                        }
                        (None, Some((until_ms, by))) => Decision::Hold {
                            until_ms,
                            reason: HoldReason::KeptFor { format: name(by) },
                            possible_now: None,
                        },
                        (None, None) => Decision::NoMatch(NoMatchReason::SearchLimitReached),
                    }
                }
            });
        }
    }
}

struct Settled<'a> {
    decision: Decision,
    claims: Vec<(&'a str, Claim)>,
}

/// Groups that are not free for every format.
#[derive(Default)]
struct Claims<'a> {
    /// In a match that starts or is held: gone for every other format.
    taken: BTreeMap<&'a str, Claim>,
    /// Kept from one smaller format: `(format, group)` to `(keeper, until)`.
    kept: BTreeMap<(usize, &'a str), (usize, u64)>,
}

impl Claims<'_> {
    fn on(&self, format: usize, group: &str) -> Option<Claim> {
        self.taken.get(group).copied().or_else(|| {
            self.kept
                .get(&(format, group))
                .map(|&(by, until_ms)| Claim::Kept { by, until_ms })
        })
    }

    fn free<'g>(&self, format: usize, queue: &[&'g Group]) -> Vec<&'g Group> {
        queue
            .iter()
            .copied()
            .filter(|g| self.on(format, &g.id).is_none())
            .collect()
    }
}

/// Groups that asked for the format at `index`, keeping their order.
fn chosen<'a>(
    queue: &[&'a Group],
    requests: &BTreeMap<&str, BTreeSet<usize>>,
    index: usize,
) -> Vec<&'a Group> {
    queue
        .iter()
        .copied()
        .filter(|g| {
            requests
                .get(g.id.as_str())
                .is_some_and(|r| r.contains(&index))
        })
        .collect()
}

fn counted_search(
    format: &Format,
    queue: &[&Group],
    now_ms: u64,
    limit: u64,
    work: &mut WorkReport,
) -> (Answer, u64) {
    let (answer, joined) = run_search(format, queue, now_ms, limit);
    work.searches += 1;
    work.arrangements += answer.report.arrangements;
    work.steps += answer.report.steps;
    work.limit += limit;
    (answer, joined)
}

/// The order of preference between matches of different formats.
fn preferred(offer: &(FormedMatch, u64), best: &(FormedMatch, u64)) -> bool {
    let (a, b) = (&offer.0, &best.0);
    let size = b.players.cmp(&a.players);
    let wait = offer.1.cmp(&best.1);
    let first = match (a.out_of_patience, b.out_of_patience) {
        (true, true) => wait.then(size),
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => size.then(wait),
    };
    first
        .then(a.balance_gap.cmp(&b.balance_gap))
        .then(a.rating_spread.cmp(&b.rating_spread))
        .then_with(|| a.format.cmp(&b.format))
        == Ordering::Less
}

/// Why `then` is worth waiting for, if it is. The times are now and then.
fn improvement(
    now: &FormedMatch,
    then: &FormedMatch,
    policy: HoldPolicy,
    (now_ms, then_ms): (u64, u64),
) -> Option<HoldReason> {
    if then.players > now.players {
        return Some(HoldReason::FullerMatch {
            players: then.players,
        });
    }
    // The longest wait must still be served, as in any other choice.
    let serves = then_ms - then.longest_wait_ms <= now_ms - now.longest_wait_ms;
    (then.players == now.players
        && serves
        && then
            .balance_gap
            .improves_on(&now.balance_gap, policy.min_balance_gain))
    .then_some(HoldReason::BetterBalance {
        expected_gap: then.balance_gap,
    })
}
