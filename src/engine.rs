//! One engine from the queue to the result, for every format.
//!
//! An [`Engine`] owns the queue, the matches, the places they are played in,
//! the standing of players who broke commitments, and an ordered list of
//! events. The host owns everything else: who the players are, the game itself,
//! storage, and the clock.
//!
//! # A match, step by step
//!
//! 1. [`Engine::register`] adds a format and its settings.
//! 2. [`Engine::join`] puts a player or a group in the queue.
//! 3. [`Engine::form_matches`] starts ready checks for as many matches as the
//!    host has room for.
//! 4. [`Engine::answer`] records what each player says. When everyone has
//!    accepted, the match is ready.
//! 5. [`Engine::start`] hands out the match's only [`HostCapability`].
//! 6. [`Engine::report_result`] settles the match, once.
//! 7. [`Engine::confirm_clear`] gives the place back.
//!
//! Time passes only in [`Engine::advance_to`], which also ends ready checks and
//! start times that have run out. A deadline is not part of the time allowed: a
//! check that ends at 10,000 ms is over at 10,000 ms.
//!
//! # What to rely on
//!
//! - A player is absent, in the queue or in one match, never two of these.
//! - A call that returns an error has changed nothing.
//! - Every change is an [`Event`]. A call that changes nothing adds none.
//! - Finished matches and events are kept only up to the limits in
//!   [`EngineOptions`].
//!
//! The engine trusts its caller. Check who a player or a server is before
//! calling, and do not pass calls on from the network unchecked.
//!
//! ```
//! use match_engine::engine::{Engine, EngineOptions, FormatSettings, JoinRequest, Room};
//! use match_engine::conduct::ReadyAnswer;
//! use match_engine::format::Format;
//! use match_engine::ratings::Ranking;
//!
//! let mut engine = Engine::new("my-zone-run-1", EngineOptions::default())?;
//! engine.register(FormatSettings::new(Format::equal_sides("duel", 2, 1, 1)?))?;
//! engine.join(JoinRequest::solo("pilot-a", 1500, &["duel"]))?;
//! engine.join(JoinRequest::solo("pilot-b", 1540, &["duel"]))?;
//!
//! let round = engine.form_matches(Room::Matches(1), &[])?;
//! let duel = &round.formed[0];
//! engine.answer(duel, "pilot-a", ReadyAnswer::Accepted)?;
//! engine.answer(duel, "pilot-b", ReadyAnswer::Accepted)?;
//!
//! let capability = engine.start(duel)?;
//! engine.advance_to(90_000)?;
//! engine.report_result(&capability, &Ranking::winner(0, 2)?)?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use crate::conduct::{
    ConductError, ConductLedger, ConductPolicy, GroupAfter, ReadyAnswer, RenegKind, Standing,
    after_failed_ready_check,
};
use crate::format::Format;
use crate::formation::{
    Entry, FormatDecision, FormationError, FormedMatch, Group, LookAhead, MAX_GROUPS, Planner,
    Player, SearchLimit, WorkReport,
};
use crate::ratings::{Ranking, RatingModel, elo, fixed_step};
use crate::validate_id;

/// Why a call was refused. Nothing has changed when one is returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    /// An id or name is empty, longer than 64 bytes, or has a control character.
    InvalidId,
    /// The supplied time is earlier than the engine's.
    TimeWentBack { now_ms: u64 },
    /// The ready time and the start time must be above zero.
    ZeroTimeLimit,
    /// The format's rating model has not been registered.
    UnknownRatingModel { version: u32 },
    /// A rating model with this version already exists.
    DuplicateRatingModel { version: u32 },
    /// A format, a group or a request for matches was refused.
    Formation(FormationError),
    /// A joining time in the future.
    WaitingSinceFuture,
    /// This player is in the queue already.
    AlreadyQueued { player: String },
    /// This player is in a match.
    InMatch { player: String, reference: MatchRef },
    /// This player is not in the queue.
    NotQueued { player: String },
    /// A group with this id is in the queue or in a match.
    DuplicateGroup { group: String },
    /// These players may not queue until the given times.
    Blocked { players: Vec<(String, u64)> },
    /// The group fits no side of any format it asked for.
    GroupTooLarge { players: usize },
    /// The queue and the matches together hold 1,024 groups.
    Full,
    /// The host offered a place that a match still holds.
    PlaceTaken { place: Place, reference: MatchRef },
    /// The host offered a place twice in one call.
    DuplicatePlace { place: Place },
    /// The reference or capability is from another run of the engine.
    WrongInstance,
    /// This engine never had such a match.
    UnknownMatch,
    /// The match ended so long ago that it is no longer in the history.
    ForgottenMatch,
    /// The match is not in a state that allows this.
    WrongState { state: MatchState },
    /// The player is not in this match.
    NotInMatch { player: String },
    /// [`ReadyAnswer::Undecided`] is not something a player can say.
    NotAnAnswer,
    /// The ranking has another number of sides than the match.
    WrongNumberOfSides { expected: usize, given: usize },
    /// A different result has been recorded.
    ResultConflict { recorded: Ranking },
    /// The rating model reported a failure.
    RatingModelFailed,
    /// The rating model's answer has the wrong shape.
    InvalidRatingOutput,
    /// The place of a match can be cleared only after the match has ended.
    MatchNotEnded,
    /// The match was formed without a place.
    NoPlace,
    /// No event with this number has been emitted yet.
    UnknownEvent { newest: u64 },
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidId => write!(f, "ids must be 1 to 64 bytes, no control codes"),
            Self::TimeWentBack { now_ms } => write!(f, "time is already {now_ms} ms"),
            Self::ZeroTimeLimit => write!(f, "ready and start times must be above zero"),
            Self::UnknownRatingModel { version } => write!(f, "no rating model {version}"),
            Self::DuplicateRatingModel { version } => {
                write!(f, "rating model {version} already exists")
            }
            Self::Formation(error) => error.fmt(f),
            Self::WaitingSinceFuture => write!(f, "waiting time starts in the future"),
            Self::AlreadyQueued { player } => write!(f, "player {player} is already queued"),
            Self::InMatch { player, reference } => {
                write!(f, "player {player} is in match {}", reference.number)
            }
            Self::NotQueued { player } => write!(f, "player {player} is not queued"),
            Self::DuplicateGroup { group } => write!(f, "group {group} already exists"),
            Self::Blocked { players } => {
                write!(f, "blocked:")?;
                for (player, until) in players {
                    write!(f, " {player} until {until} ms")?;
                }
                Ok(())
            }
            Self::GroupTooLarge { players } => {
                write!(f, "a group of {players} fits none of the formats")
            }
            Self::Full => write!(f, "the engine already has {MAX_GROUPS} groups"),
            Self::PlaceTaken { place, reference } => {
                write!(
                    f,
                    "place {place} still belongs to match {}",
                    reference.number
                )
            }
            Self::DuplicatePlace { place } => write!(f, "place {place} was offered twice"),
            Self::WrongInstance => write!(f, "from another run of the engine"),
            Self::UnknownMatch => write!(f, "no such match"),
            Self::ForgottenMatch => write!(f, "the match is no longer in the history"),
            Self::WrongState { state } => write!(f, "not possible while the match is {state:?}"),
            Self::NotInMatch { player } => write!(f, "player {player} is not in this match"),
            Self::NotAnAnswer => write!(f, "undecided is not an answer"),
            Self::WrongNumberOfSides { expected, given } => {
                write!(f, "a ranking of {given} sides for a match of {expected}")
            }
            Self::ResultConflict { .. } => write!(f, "a different result has been recorded"),
            Self::RatingModelFailed => write!(f, "the rating model failed"),
            Self::InvalidRatingOutput => write!(f, "the rating model gave the wrong shape"),
            Self::MatchNotEnded => write!(f, "the match has not ended"),
            Self::NoPlace => write!(f, "the match has no place"),
            Self::UnknownEvent { newest } => write!(f, "the newest event is {newest}"),
        }
    }
}

impl std::error::Error for EngineError {}

impl From<FormationError> for EngineError {
    fn from(error: FormationError) -> Self {
        match error {
            FormationError::InvalidId => Self::InvalidId,
            other => Self::Formation(other),
        }
    }
}

/// Names a match outside the engine. A lookup key, not a permission.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MatchRef {
    /// The name the host gave this run of the engine.
    pub instance: String,
    /// Counts up from 1 within a run.
    pub number: u64,
}

/// Somewhere a match can be played. The host decides what the three parts mean
/// and makes sure that different places do not disturb each other.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Place {
    pub server: String,
    pub arena: String,
    pub slot: String,
}

impl Place {
    pub fn new(server: &str, arena: &str, slot: &str) -> Self {
        Self {
            server: server.to_string(),
            arena: arena.to_string(),
            slot: slot.to_string(),
        }
    }
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}/{}", self.server, self.arena, self.slot)
    }
}

/// How many matches the host can take on now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Room<'a> {
    /// Up to this many matches. The host finds places for them itself.
    Matches(usize),
    /// One match in each of these free places, best match first.
    Places(&'a [Place]),
}

/// What a result does to ratings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RatingPolicy {
    /// Nothing.
    Unrated,
    /// [`fixed_step`] with this many points.
    FixedStep { step: u32 },
    /// [`elo`].
    Elo,
    /// The host's own function, added with [`Engine::register_rating_model`].
    Custom { version: u32 },
}

/// What happens to the players when a match has been played, or is cancelled
/// after it started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterMatch {
    /// They are absent until they join again.
    Leave,
    /// Whole groups go back to the queue for the formats they had asked for,
    /// with new ratings and a waiting time that starts now. A group with a
    /// member who left early does not.
    Requeue,
}

/// A format and the way its matches are run. Fixed once registered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatSettings {
    format: Format,
    ready_ms: u64,
    start_ms: u64,
    rating: RatingPolicy,
    after_match: AfterMatch,
}

impl FormatSettings {
    /// Fifteen seconds to accept, one minute to start, unrated, and players
    /// leave after the match.
    pub fn new(format: Format) -> Self {
        Self {
            format,
            ready_ms: 15_000,
            start_ms: 60_000,
            rating: RatingPolicy::Unrated,
            after_match: AfterMatch::Leave,
        }
    }

    /// Time to accept, from when the match is formed.
    pub fn with_ready_ms(mut self, ready_ms: u64) -> Self {
        self.ready_ms = ready_ms;
        self
    }

    /// Time for the host to start, from when the last player accepted.
    pub fn with_start_ms(mut self, start_ms: u64) -> Self {
        self.start_ms = start_ms;
        self
    }

    pub fn with_rating(mut self, rating: RatingPolicy) -> Self {
        self.rating = rating;
        self
    }

    pub fn with_after_match(mut self, after_match: AfterMatch) -> Self {
        self.after_match = after_match;
        self
    }

    pub fn format(&self) -> &Format {
        &self.format
    }

    pub fn ready_ms(&self) -> u64 {
        self.ready_ms
    }

    pub fn start_ms(&self) -> u64 {
        self.start_ms
    }

    pub fn rating(&self) -> RatingPolicy {
        self.rating
    }

    pub fn after_match(&self) -> AfterMatch {
        self.after_match
    }
}

/// Settings for the whole engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineOptions {
    /// Holding and keeping. Off by default.
    pub look_ahead: LookAhead,
    /// Limit for each search.
    pub search_limit: SearchLimit,
    /// What broken commitments cost. Nothing by default.
    pub conduct: ConductPolicy,
    /// Ended matches to remember. 1,000 by default.
    pub max_ended_matches: usize,
    /// Unread events to keep. 10,000 by default.
    pub max_events: usize,
}

impl Default for EngineOptions {
    fn default() -> Self {
        Self {
            look_ahead: LookAhead::OFF,
            search_limit: SearchLimit::default(),
            conduct: ConductPolicy::default(),
            max_ended_matches: 1_000,
            max_events: 10_000,
        }
    }
}

/// A player or a group who wants to play.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinRequest {
    id: String,
    players: Vec<Player>,
    formats: Vec<String>,
    bonus: u32,
    waiting_since_ms: Option<u64>,
}

impl JoinRequest {
    /// One player, for one or more formats.
    pub fn solo(player: &str, rating: i32, formats: &[&str]) -> Self {
        Self::group(player, vec![Player::new(player, rating)], formats)
    }

    /// Players who want to be on the same side.
    ///
    /// A solo player queues as a group named after the player, so group ids and
    /// the ids of solo players must differ. A group named `pilot-a` makes
    /// `pilot-a` joining alone fail with [`EngineError::DuplicateGroup`]. If
    /// players choose the names of groups, add a prefix such as `group:`.
    pub fn group(id: &str, players: Vec<Player>, formats: &[&str]) -> Self {
        Self {
            id: id.to_string(),
            players,
            formats: formats.iter().map(|f| f.to_string()).collect(),
            bonus: 0,
            waiting_since_ms: None,
        }
    }

    /// See [`Group::with_bonus`].
    pub fn with_bonus(mut self, points: u32) -> Self {
        self.bonus = points;
        self
    }

    /// Count the wait from an earlier time than now, for example for players
    /// released from a group after a failed ready check.
    pub fn with_waiting_since(mut self, waiting_since_ms: u64) -> Self {
        self.waiting_since_ms = Some(waiting_since_ms);
        self
    }
}

/// Where a player is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayerPlace {
    Absent,
    Queued { group: String, since_ms: u64 },
    InMatch(MatchRef),
}

/// How far a match has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchState {
    /// Waiting for answers. Over at `until_ms`.
    ReadyCheck {
        until_ms: u64,
    },
    /// Everyone accepted. The host must start before `until_ms`.
    Ready {
        until_ms: u64,
    },
    /// Being played.
    Active,
    Ended {
        at_ms: u64,
        reason: EndReason,
    },
}

/// Why a match ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndReason {
    /// Someone did not accept, or withdrew before the start.
    ReadyCheckFailed,
    /// The host did not start in time.
    StartTimedOut,
    /// The host called it off.
    Cancelled,
    /// A result was recorded.
    Settled,
}

/// A player's rating before and after a match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RatingChange {
    pub player: String,
    pub before: i32,
    pub after: i32,
}

/// The recorded result of a match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settlement {
    pub ranking: Ranking,
    /// For each side, its players in the order of [`FormedMatch::sides`].
    pub ratings: Vec<Vec<RatingChange>>,
}

/// Everything known about one match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchRecord {
    pub reference: MatchRef,
    /// The settings that apply to this match.
    pub settings: FormatSettings,
    /// The sides and the reasons for choosing them.
    pub found: FormedMatch,
    /// The groups as they were in the queue.
    pub entries: Vec<Entry>,
    /// Where it is played, if the host named places.
    pub place: Option<Place>,
    pub formed_ms: u64,
    pub state: MatchState,
    pub answers: BTreeMap<String, ReadyAnswer>,
    pub left_early: BTreeSet<String>,
    pub settlement: Option<Settlement>,
}

impl MatchRecord {
    fn members(&self) -> impl Iterator<Item = &Player> {
        self.entries.iter().flat_map(|e| e.group.members())
    }

    fn has(&self, player: &str) -> bool {
        self.members().any(|m| m.id == player)
    }

    fn deadline(&self) -> Option<u64> {
        match self.state {
            MatchState::ReadyCheck { until_ms } | MatchState::Ready { until_ms } => Some(until_ms),
            _ => None,
        }
    }
}

/// The right to report on one match, given once by [`Engine::start`].
///
/// It cannot be copied or made by hand, and it works only for the match and the
/// engine it came from. It protects against mix-ups inside one program; it is
/// not a password to send over a network.
pub struct HostCapability {
    run: Arc<()>,
    reference: MatchRef,
}

impl HostCapability {
    /// The match this belongs to.
    pub fn reference(&self) -> &MatchRef {
        &self.reference
    }
}

impl std::fmt::Debug for HostCapability {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostCapability")
            .field("reference", &self.reference)
            .finish_non_exhaustive()
    }
}

/// What a result report did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportStatus {
    /// The result was recorded.
    Recorded,
    /// The same result had been recorded before. Nothing changed.
    AlreadyRecorded,
}

/// One change. Numbers count up from 1 without gaps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub number: u64,
    pub at_ms: u64,
    pub kind: EventKind,
}

/// What changed. A `u64` named `number` is a match number of this run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventKind {
    FormatRegistered {
        format: String,
    },
    RatingModelRegistered {
        version: u32,
    },
    Joined {
        group: String,
    },
    LeftQueue {
        group: String,
        player: String,
    },
    RatingUpdated {
        player: String,
        rating: i32,
    },
    /// A match was formed and its ready check began.
    MatchFormed {
        number: u64,
    },
    Answered {
        number: u64,
        player: String,
        answer: ReadyAnswer,
    },
    /// Everyone accepted.
    MatchReady {
        number: u64,
    },
    MatchStarted {
        number: u64,
    },
    PlayerLeftEarly {
        number: u64,
        player: String,
    },
    MatchEnded {
        number: u64,
        reason: EndReason,
    },
    /// A group from an ended match is back in the queue.
    Requeued {
        number: u64,
        group: String,
    },
    /// A group from an ended match did not go back, because of one of its
    /// members. The players in `released` did nothing wrong and may join again
    /// with this waiting time.
    Dissolved {
        number: u64,
        group: String,
        released: Vec<String>,
        waiting_since_ms: u64,
    },
    /// A broken commitment was recorded.
    Reneged {
        number: u64,
        player: String,
        kind: RenegKind,
        standing: Standing,
    },
    /// A clean match improved a player's standing.
    StandingImproved {
        player: String,
        standing: Standing,
    },
    Pardoned {
        player: String,
    },
    /// The place of this match is free again.
    PlaceCleared {
        number: u64,
        place: Place,
    },
}

/// The answer of [`Engine::form_matches`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Round {
    /// New matches, most preferred first, each with a ready check running.
    pub formed: Vec<MatchRef>,
    /// The decision for each format afterwards, sorted by format name. A
    /// `Start` here is a match that had no room.
    pub remaining: Vec<FormatDecision>,
    /// The work of all searches in this call.
    pub work: WorkReport,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Spot {
    /// In the queue with this group.
    Queue(String),
    Match(u64),
}

/// See the [module documentation](self).
///
/// Not cloneable: a copy would accept the same capabilities.
#[derive(Debug)]
pub struct Engine {
    instance: String,
    run: Arc<()>,
    now_ms: u64,
    max_ended_matches: usize,
    max_events: usize,
    formats: BTreeMap<String, FormatSettings>,
    models: BTreeMap<u32, RatingModel>,
    planner: Planner,
    ledger: ConductLedger,
    /// Waiting groups by id.
    queue: BTreeMap<String, Entry>,
    /// Every player who is not absent.
    players: BTreeMap<String, Spot>,
    /// Ids of the groups in matches that have not ended.
    playing: BTreeSet<String>,
    matches: BTreeMap<u64, MatchRecord>,
    live: BTreeSet<u64>,
    /// Remembered ended matches, first ended first.
    ended: VecDeque<u64>,
    places: BTreeMap<Place, u64>,
    next_match: u64,
    events: VecDeque<Event>,
    next_event: u64,
    lost_events: u64,
}

impl Engine {
    /// Create an engine at time zero.
    ///
    /// `instance` becomes part of every [`MatchRef`]. Use a new name for every
    /// run, for example with the start time in it. The engine cannot tell
    /// whether a name was used before, and references from two runs with the
    /// same name look alike.
    pub fn new(instance: &str, options: EngineOptions) -> Result<Self, EngineError> {
        validate_id(instance).map_err(|_| EngineError::InvalidId)?;
        Ok(Self {
            instance: instance.to_string(),
            run: Arc::new(()),
            now_ms: 0,
            max_ended_matches: options.max_ended_matches,
            max_events: options.max_events,
            formats: BTreeMap::new(),
            models: BTreeMap::new(),
            planner: Planner::without_formats(options.look_ahead, options.search_limit),
            ledger: ConductLedger::new(options.conduct),
            queue: BTreeMap::new(),
            players: BTreeMap::new(),
            playing: BTreeSet::new(),
            matches: BTreeMap::new(),
            live: BTreeSet::new(),
            ended: VecDeque::new(),
            places: BTreeMap::new(),
            next_match: 1,
            events: VecDeque::new(),
            next_event: 1,
            lost_events: 0,
        })
    }

    // --- Setup ---

    /// Add a rating function under a version number of the host's choice. A
    /// version cannot be replaced; give a changed function a new one.
    pub fn register_rating_model(
        &mut self,
        version: u32,
        model: RatingModel,
    ) -> Result<(), EngineError> {
        if self.models.contains_key(&version) {
            return Err(EngineError::DuplicateRatingModel { version });
        }
        self.models.insert(version, model);
        self.emit(EventKind::RatingModelRegistered { version });
        Ok(())
    }

    /// Add a format. Up to 16, at any time; none can be changed or removed.
    pub fn register(&mut self, settings: FormatSettings) -> Result<(), EngineError> {
        if settings.ready_ms == 0 || settings.start_ms == 0 {
            return Err(EngineError::ZeroTimeLimit);
        }
        if let RatingPolicy::Custom { version } = settings.rating
            && !self.models.contains_key(&version)
        {
            return Err(EngineError::UnknownRatingModel { version });
        }
        self.planner.add_format(settings.format.clone())?;
        let format = settings.format.name().to_string();
        self.formats.insert(format.clone(), settings);
        self.emit(EventKind::FormatRegistered { format });
        Ok(())
    }

    // --- Time ---

    /// Move the clock and end every ready check and start time that has run
    /// out, earliest deadline first. Moving the clock alone is not an event.
    pub fn advance_to(&mut self, now_ms: u64) -> Result<(), EngineError> {
        if now_ms < self.now_ms {
            return Err(EngineError::TimeWentBack {
                now_ms: self.now_ms,
            });
        }
        self.now_ms = now_ms;
        let mut due: Vec<(u64, u64)> = self
            .live
            .iter()
            .filter_map(|number| Some((self.matches.get(number)?.deadline()?, *number)))
            .filter(|&(deadline, _)| deadline <= now_ms)
            .collect();
        due.sort_unstable();
        for (_, number) in due {
            match self.matches.get(&number).map(|m| m.state) {
                Some(MatchState::ReadyCheck { .. }) => {
                    self.fail_ready_check(number, ReadyAnswer::NoAnswer);
                }
                Some(MatchState::Ready { .. }) => {
                    self.return_everyone(number, EndReason::StartTimedOut);
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub fn now_ms(&self) -> u64 {
        self.now_ms
    }

    /// The next time at which [`Engine::advance_to`] will end something.
    pub fn next_deadline_ms(&self) -> Option<u64> {
        self.live
            .iter()
            .filter_map(|number| self.matches.get(number)?.deadline())
            .min()
    }

    // --- Queue ---

    /// Put a player or a group in the queue.
    pub fn join(&mut self, request: JoinRequest) -> Result<(), EngineError> {
        let since = request.waiting_since_ms.unwrap_or(self.now_ms);
        if since > self.now_ms {
            return Err(EngineError::WaitingSinceFuture);
        }
        let group = Group::new(&request.id, request.players, since)?.with_bonus(request.bonus);
        let largest = self.largest_side(&group, &request.formats)?;
        if group.members().len() > largest {
            return Err(EngineError::GroupTooLarge {
                players: group.members().len(),
            });
        }
        for member in group.members() {
            match self.players.get(&member.id) {
                None => {}
                Some(Spot::Queue(_)) => {
                    return Err(EngineError::AlreadyQueued {
                        player: member.id.clone(),
                    });
                }
                Some(Spot::Match(number)) => {
                    return Err(EngineError::InMatch {
                        player: member.id.clone(),
                        reference: self.reference(*number),
                    });
                }
            }
        }
        if self.queue.contains_key(group.id()) || self.playing.contains(group.id()) {
            return Err(EngineError::DuplicateGroup {
                group: group.id().to_string(),
            });
        }
        let mut blocked = Vec::new();
        for member in group.members() {
            if let Some(until) = self.standing(&member.id)?.blocked_until_ms {
                blocked.push((member.id.clone(), until));
            }
        }
        if !blocked.is_empty() {
            return Err(EngineError::Blocked { players: blocked });
        }
        if self.queue.len() + self.playing.len() >= MAX_GROUPS {
            return Err(EngineError::Full);
        }
        let mut formats = request.formats;
        formats.sort_unstable();
        formats.dedup();
        let id = group.id().to_string();
        self.enqueue(Entry { group, formats });
        self.emit(EventKind::Joined { group: id });
        Ok(())
    }

    /// The largest side over the formats asked for.
    fn largest_side(&self, group: &Group, formats: &[String]) -> Result<usize, EngineError> {
        let mut largest = None;
        for name in formats {
            let settings = self.formats.get(name).ok_or_else(|| {
                EngineError::Formation(FormationError::UnknownFormat {
                    group: group.id().to_string(),
                    format: name.clone(),
                })
            })?;
            largest = largest.max(Some(settings.format.largest_group()));
        }
        largest
            .ok_or_else(|| EngineError::Formation(FormationError::NoFormat(group.id().to_string())))
    }

    /// Take a player out of the queue. The whole group leaves with them, since
    /// it is no longer the group that joined; the entry is returned so that the
    /// others can join again.
    pub fn leave_queue(&mut self, player: &str) -> Result<Entry, EngineError> {
        let id = self.queued_group(player)?;
        let Some(entry) = self.queue.remove(&id) else {
            return Err(EngineError::NotQueued {
                player: player.to_string(),
            });
        };
        for member in entry.group.members() {
            self.players.remove(&member.id);
        }
        self.emit(EventKind::LeftQueue {
            group: id,
            player: player.to_string(),
        });
        Ok(entry)
    }

    /// Change the rating of a waiting player without touching the waiting time.
    /// Returns whether it was different.
    pub fn update_rating(&mut self, player: &str, rating: i32) -> Result<bool, EngineError> {
        let id = self.queued_group(player)?;
        let changed = self
            .queue
            .get_mut(&id)
            .is_some_and(|entry| entry.group.set_rating(player, rating));
        if changed {
            self.emit(EventKind::RatingUpdated {
                player: player.to_string(),
                rating,
            });
        }
        Ok(changed)
    }

    fn queued_group(&self, player: &str) -> Result<String, EngineError> {
        validate_id(player).map_err(|_| EngineError::InvalidId)?;
        match self.players.get(player) {
            Some(Spot::Queue(group)) => Ok(group.clone()),
            Some(Spot::Match(number)) => Err(EngineError::InMatch {
                player: player.to_string(),
                reference: self.reference(*number),
            }),
            None => Err(EngineError::NotQueued {
                player: player.to_string(),
            }),
        }
    }

    fn enqueue(&mut self, entry: Entry) {
        let id = entry.group.id().to_string();
        for member in entry.group.members() {
            self.players
                .insert(member.id.clone(), Spot::Queue(id.clone()));
        }
        self.queue.insert(id, entry);
    }

    // --- Forming matches ---

    /// Form matches until the room is used or nothing more should start.
    ///
    /// `expected` are groups the host expects soon, for example from a match
    /// about to end; their joining time is when they should arrive. They only
    /// matter with a [`HoldPolicy`](crate::formation::HoldPolicy). Groups that
    /// are in the queue already, or will still be blocked, are not waited for.
    ///
    /// Call this after the queue or the room has changed, and at the `until_ms`
    /// of a hold. If nothing is formed, nothing changes that can be seen, and
    /// no event is added.
    pub fn form_matches(&mut self, room: Room, expected: &[Entry]) -> Result<Round, EngineError> {
        let free = match room {
            Room::Matches(count) => count,
            Room::Places(places) => {
                self.check_places(places)?;
                places.len()
            }
        };
        // Whoever will still be blocked on arrival is not coming.
        let mut coming = Vec::with_capacity(expected.len());
        for entry in expected {
            let mut blocked = false;
            for member in entry.group.members() {
                let until = self.standing(&member.id)?.blocked_until_ms;
                blocked |= until.is_some_and(|until| until > entry.group.joined_ms());
            }
            if !blocked {
                coming.push(entry.clone());
            }
        }
        // Work on copies, so that an error changes nothing.
        let mut planner = self.planner.clone();
        let mut waiting: Vec<Entry> = self.queue.values().cloned().collect();
        let mut chosen: Vec<FormedMatch> = Vec::new();
        let mut work = WorkReport::default();
        let remaining = loop {
            let before = chosen.len();
            let plan = planner.decide_only(&waiting, &coming, self.now_ms, free - before)?;
            work.searches += plan.work.searches;
            work.arrangements += plan.work.arrangements;
            work.steps += plan.work.steps;
            work.limit += plan.work.limit;
            chosen.extend(plan.starts().take(free - before).cloned());
            if chosen.len() == before {
                break plan.decisions;
            }
            let gone: BTreeSet<&str> = chosen[before..]
                .iter()
                .flat_map(FormedMatch::group_ids)
                .collect();
            waiting.retain(|entry| !gone.contains(entry.group.id()));
        };

        self.planner = planner;
        let formed = chosen
            .into_iter()
            .enumerate()
            .filter_map(|(at, found)| {
                let place = match room {
                    Room::Matches(_) => None,
                    Room::Places(places) => places.get(at).cloned(),
                };
                self.open_match(found, place)
            })
            .collect();
        Ok(Round {
            formed,
            remaining,
            work,
        })
    }

    fn check_places(&self, places: &[Place]) -> Result<(), EngineError> {
        let mut seen = BTreeSet::new();
        for place in places {
            for part in [&place.server, &place.arena, &place.slot] {
                validate_id(part).map_err(|_| EngineError::InvalidId)?;
            }
            if let Some(&number) = self.places.get(place) {
                return Err(EngineError::PlaceTaken {
                    place: place.clone(),
                    reference: self.reference(number),
                });
            }
            if !seen.insert(place) {
                return Err(EngineError::DuplicatePlace {
                    place: place.clone(),
                });
            }
        }
        Ok(())
    }

    fn open_match(&mut self, found: FormedMatch, place: Option<Place>) -> Option<MatchRef> {
        let settings = self.formats.get(&found.format)?.clone();
        let number = self.next_match;
        self.next_match += 1;
        let entries: Vec<Entry> = found
            .group_ids()
            .filter_map(|id| self.queue.remove(id))
            .collect();
        for entry in &entries {
            self.playing.insert(entry.group.id().to_string());
            for member in entry.group.members() {
                self.players.insert(member.id.clone(), Spot::Match(number));
            }
        }
        if let Some(place) = &place {
            self.places.insert(place.clone(), number);
        }
        let reference = self.reference(number);
        let until_ms = self.now_ms.saturating_add(settings.ready_ms);
        self.matches.insert(
            number,
            MatchRecord {
                reference: reference.clone(),
                settings,
                found,
                entries,
                place,
                formed_ms: self.now_ms,
                state: MatchState::ReadyCheck { until_ms },
                answers: BTreeMap::new(),
                left_early: BTreeSet::new(),
                settlement: None,
            },
        );
        self.live.insert(number);
        self.emit(EventKind::MatchFormed { number });
        Some(reference)
    }

    // --- Before the start ---

    /// Record what a player says to the ready check, and return the state the
    /// match is in then.
    ///
    /// Anything but an acceptance ends the match at once, also when the same
    /// player or everybody had accepted, as long as it has not started. Groups
    /// in which nobody refused go back to the queue with their waiting time,
    /// including players who still had time to answer.
    pub fn answer(
        &mut self,
        reference: &MatchRef,
        player: &str,
        answer: ReadyAnswer,
    ) -> Result<MatchState, EngineError> {
        let number = self.number(reference)?;
        let now_ms = self.now_ms;
        let record = self.record_mut(number)?;
        if !matches!(
            record.state,
            MatchState::ReadyCheck { .. } | MatchState::Ready { .. }
        ) {
            return Err(EngineError::WrongState {
                state: record.state,
            });
        }
        if !record.has(player) {
            return Err(EngineError::NotInMatch {
                player: player.to_string(),
            });
        }
        if answer == ReadyAnswer::Undecided {
            return Err(EngineError::NotAnAnswer);
        }
        if record.answers.get(player) == Some(&answer) {
            return Ok(record.state);
        }
        record.answers.insert(player.to_string(), answer);
        let everyone = record.answers.len() == record.found.players;
        if answer == ReadyAnswer::Accepted && everyone {
            record.state = MatchState::Ready {
                until_ms: now_ms.saturating_add(record.settings.start_ms),
            };
        }
        let state = record.state;
        self.emit(EventKind::Answered {
            number,
            player: player.to_string(),
            answer,
        });
        if answer != ReadyAnswer::Accepted {
            self.fail_ready_check(number, ReadyAnswer::Undecided);
            return Ok(MatchState::Ended {
                at_ms: now_ms,
                reason: EndReason::ReadyCheckFailed,
            });
        }
        if everyone {
            self.emit(EventKind::MatchReady { number });
        }
        Ok(state)
    }

    /// End a match whose ready check failed. Players without an answer get
    /// `missing`.
    fn fail_ready_check(&mut self, number: u64, missing: ReadyAnswer) {
        let Some(record) = self.end(number, EndReason::ReadyCheckFailed) else {
            return;
        };
        let groups: Vec<Group> = record.entries.iter().map(|e| e.group.clone()).collect();
        let answers: Vec<(&str, ReadyAnswer)> = record
            .members()
            .map(|m| {
                let given = record.answers.get(&m.id).copied();
                (m.id.as_str(), given.unwrap_or(missing))
            })
            .collect();
        // The groups and answers of a match always fit together.
        let Ok(outcome) = after_failed_ready_check(&groups, &answers) else {
            return;
        };
        for (player, kind) in outcome.renegs {
            self.record_reneg(number, player, kind);
        }
        for group in outcome.groups {
            match group {
                GroupAfter::Requeue(group) => {
                    let entry = record.entries.iter().find(|e| e.group.id() == group.id());
                    if let Some(entry) = entry {
                        self.requeue(number, entry.clone());
                    }
                }
                GroupAfter::Dissolved {
                    group,
                    released,
                    waiting_since_ms,
                } => self.emit(EventKind::Dissolved {
                    number,
                    group,
                    released,
                    waiting_since_ms,
                }),
            }
        }
    }

    /// End a match that never started, through nobody's fault.
    fn return_everyone(&mut self, number: u64, reason: EndReason) {
        if let Some(record) = self.end(number, reason) {
            for entry in record.entries {
                self.requeue(number, entry);
            }
        }
    }

    // --- Playing ---

    /// Start a match that everyone accepted. The capability is given only once;
    /// keep it. Without it, the match can only be cancelled.
    pub fn start(&mut self, reference: &MatchRef) -> Result<HostCapability, EngineError> {
        let number = self.number(reference)?;
        let record = self.record_mut(number)?;
        if !matches!(record.state, MatchState::Ready { .. }) {
            return Err(EngineError::WrongState {
                state: record.state,
            });
        }
        record.state = MatchState::Active;
        self.emit(EventKind::MatchStarted { number });
        Ok(HostCapability {
            run: Arc::clone(&self.run),
            reference: reference.clone(),
        })
    }

    /// Record that a player left the match for good before its end. This is a
    /// reneg. The match goes on, and the player still belongs to it until it
    /// ends. Returns false if this was already known.
    pub fn report_left_early(
        &mut self,
        capability: &HostCapability,
        player: &str,
    ) -> Result<bool, EngineError> {
        let number = self.authorized(capability)?;
        let record = self.record_mut(number)?;
        if record.state != MatchState::Active {
            return Err(EngineError::WrongState {
                state: record.state,
            });
        }
        if !record.has(player) {
            return Err(EngineError::NotInMatch {
                player: player.to_string(),
            });
        }
        if !record.left_early.insert(player.to_string()) {
            return Ok(false);
        }
        self.emit(EventKind::PlayerLeftEarly {
            number,
            player: player.to_string(),
        });
        self.record_reneg(number, player.to_string(), RenegKind::LeftEarly);
        Ok(true)
    }

    /// Record the result of a match and end it.
    ///
    /// Reporting the same ranking again changes nothing and says so. A
    /// different one is refused. New ratings are in the match record; they are
    /// worked out from the ratings the players had when the match was formed,
    /// and everyone in the match gets one, including those who left early.
    pub fn report_result(
        &mut self,
        capability: &HostCapability,
        ranking: &Ranking,
    ) -> Result<ReportStatus, EngineError> {
        let number = self.authorized(capability)?;
        let record = self.record_mut(number)?;
        let expected = record.found.sides.len();
        if ranking.places().len() != expected {
            return Err(EngineError::WrongNumberOfSides {
                expected,
                given: ranking.places().len(),
            });
        }
        if let Some(settlement) = &record.settlement {
            return if settlement.ranking == *ranking {
                Ok(ReportStatus::AlreadyRecorded)
            } else {
                Err(EngineError::ResultConflict {
                    recorded: settlement.ranking.clone(),
                })
            };
        }
        if record.state != MatchState::Active {
            return Err(EngineError::WrongState {
                state: record.state,
            });
        }
        // The host's function runs before anything changes.
        let ratings = self.new_ratings(number, ranking)?;
        if let Some(record) = self.matches.get_mut(&number) {
            record.settlement = Some(Settlement {
                ranking: ranking.clone(),
                ratings: ratings.clone(),
            });
        }
        let Some(record) = self.end(number, EndReason::Settled) else {
            return Ok(ReportStatus::Recorded);
        };
        for change in ratings.iter().flatten() {
            if !record.left_early.contains(&change.player) {
                self.record_clean_match(&change.player);
            }
        }
        let mut entries = record.entries;
        for entry in &mut entries {
            for change in ratings.iter().flatten() {
                entry.group.set_rating(&change.player, change.after);
            }
        }
        self.after_match(
            number,
            record.settings.after_match,
            &record.left_early,
            entries,
        );
        Ok(ReportStatus::Recorded)
    }

    fn new_ratings(
        &self,
        number: u64,
        ranking: &Ranking,
    ) -> Result<Vec<Vec<RatingChange>>, EngineError> {
        let record = self.matches.get(&number).ok_or(EngineError::UnknownMatch)?;
        let known: BTreeMap<&str, i32> = record
            .members()
            .map(|m| (m.id.as_str(), m.rating))
            .collect();
        let before: Vec<Vec<i32>> = record
            .found
            .sides
            .iter()
            .map(|side| {
                side.players
                    .iter()
                    .filter_map(|p| known.get(p.as_str()).copied())
                    .collect()
            })
            .collect();
        let after = match record.settings.rating {
            RatingPolicy::Unrated => Ok(before.clone()),
            RatingPolicy::FixedStep { step } => fixed_step(&before, ranking, step),
            RatingPolicy::Elo => elo(&before, ranking),
            RatingPolicy::Custom { version } => match self.models.get(&version) {
                Some(model) => model(&before, ranking),
                None => return Err(EngineError::UnknownRatingModel { version }),
            },
        }
        .map_err(|_| EngineError::RatingModelFailed)?;
        let same_shape = after.len() == before.len()
            && after.iter().zip(&before).all(|(a, b)| a.len() == b.len());
        if !same_shape {
            return Err(EngineError::InvalidRatingOutput);
        }
        Ok(record
            .found
            .sides
            .iter()
            .zip(before.iter().zip(&after))
            .map(|(side, (before, after))| {
                side.players
                    .iter()
                    .zip(before.iter().zip(after))
                    .map(|(player, (&before, &after))| RatingChange {
                        player: player.clone(),
                        before,
                        after,
                    })
                    .collect()
            })
            .collect())
    }

    /// Call a match off. No rating changes.
    ///
    /// Before the start, everyone goes back to the queue with their waiting
    /// time. After it, the format's [`AfterMatch`] rule applies.
    pub fn cancel(&mut self, reference: &MatchRef) -> Result<(), EngineError> {
        let number = self.number(reference)?;
        let state = self.record_mut(number)?.state;
        match state {
            MatchState::ReadyCheck { .. } | MatchState::Ready { .. } => {
                self.return_everyone(number, EndReason::Cancelled);
            }
            MatchState::Active => {
                if let Some(record) = self.end(number, EndReason::Cancelled) {
                    self.after_match(
                        number,
                        record.settings.after_match,
                        &record.left_early,
                        record.entries,
                    );
                }
            }
            MatchState::Ended { .. } => return Err(EngineError::WrongState { state }),
        }
        Ok(())
    }

    fn after_match(
        &mut self,
        number: u64,
        rule: AfterMatch,
        left_early: &BTreeSet<String>,
        entries: Vec<Entry>,
    ) {
        if rule == AfterMatch::Leave {
            return;
        }
        for mut entry in entries {
            let members = entry.group.members().iter().map(|m| m.id.clone());
            let (left, released): (Vec<String>, Vec<String>) =
                members.partition(|m| left_early.contains(m));
            if left.is_empty() {
                entry.group.set_joined_ms(self.now_ms);
                self.requeue(number, entry);
            } else {
                self.emit(EventKind::Dissolved {
                    number,
                    group: entry.group.id().to_string(),
                    released,
                    waiting_since_ms: self.now_ms,
                });
            }
        }
    }

    // --- After the match ---

    /// The host has cleared the place of an ended match, so it can be used
    /// again. Returns false if that had been confirmed before; a late second
    /// confirmation never frees a place that a newer match holds.
    pub fn confirm_clear(&mut self, reference: &MatchRef) -> Result<bool, EngineError> {
        let number = self.number(reference)?;
        if self.live.contains(&number) {
            return Err(EngineError::MatchNotEnded);
        }
        let place = self
            .places
            .iter()
            .find(|&(_, &holder)| holder == number)
            .map(|(place, _)| place.clone());
        match place {
            Some(place) => {
                self.places.remove(&place);
                self.emit(EventKind::PlaceCleared { number, place });
                Ok(true)
            }
            // A forgotten match can still clear its place, but only once.
            None => match self.matches.get(&number) {
                Some(record) if record.place.is_none() => Err(EngineError::NoPlace),
                _ => Ok(false),
            },
        }
    }

    /// The match that holds a place, even if it has ended.
    pub fn place_holder(&self, place: &Place) -> Option<MatchRef> {
        self.places.get(place).map(|&number| self.reference(number))
    }

    // --- Standing ---

    /// A player's standing now.
    pub fn standing(&self, player: &str) -> Result<Standing, EngineError> {
        self.ledger.standing(player, self.now_ms).map_err(refused)
    }

    /// Forgive a player everything. Returns whether there was anything left to
    /// forgive now; points that have recovered with time do not count.
    pub fn pardon(&mut self, player: &str) -> Result<bool, EngineError> {
        let forgiven = self.standing(player)? != Standing::default();
        self.ledger.pardon(player).map_err(refused)?;
        if forgiven {
            self.emit(EventKind::Pardoned {
                player: player.to_string(),
            });
        }
        Ok(forgiven)
    }

    /// Free the memory of records that no longer matter. Call it now and then,
    /// for example once an hour. Nobody's standing changes, so there is no
    /// event. Returns how many were removed.
    pub fn remove_settled_standings(&mut self) -> usize {
        self.ledger.remove_settled(self.now_ms).unwrap_or(0)
    }

    fn record_reneg(&mut self, number: u64, player: String, kind: RenegKind) {
        // Cannot fail: the id was checked on joining and time never goes back.
        if let Ok(standing) = self.ledger.record_reneg(&player, kind, self.now_ms) {
            self.emit(EventKind::Reneged {
                number,
                player,
                kind,
                standing,
            });
        }
    }

    fn record_clean_match(&mut self, player: &str) {
        let before = self.ledger.standing(player, self.now_ms);
        let after = self.ledger.record_clean_match(player, self.now_ms);
        if let (Ok(before), Ok(standing)) = (before, after)
            && before != standing
        {
            self.emit(EventKind::StandingImproved {
                player: player.to_string(),
                standing,
            });
        }
    }

    // --- Looking things up ---

    /// The name of this run.
    pub fn instance(&self) -> &str {
        &self.instance
    }

    /// Registered formats, by name.
    pub fn formats(&self) -> impl Iterator<Item = &FormatSettings> {
        self.formats.values()
    }

    /// Waiting groups, by id.
    pub fn queue(&self) -> impl Iterator<Item = &Entry> {
        self.queue.values()
    }

    /// Where a player is.
    pub fn player(&self, player: &str) -> PlayerPlace {
        match self.players.get(player) {
            None => PlayerPlace::Absent,
            Some(Spot::Match(number)) => PlayerPlace::InMatch(self.reference(*number)),
            Some(Spot::Queue(group)) => PlayerPlace::Queued {
                group: group.clone(),
                since_ms: self.queue.get(group).map_or(0, |e| e.group.joined_ms()),
            },
        }
    }

    /// One match, live or remembered.
    pub fn match_record(&self, reference: &MatchRef) -> Result<&MatchRecord, EngineError> {
        let number = self.number(reference)?;
        self.matches
            .get(&number)
            .ok_or_else(|| self.missing(number))
    }

    /// Matches that have not ended, oldest first.
    pub fn live_matches(&self) -> impl Iterator<Item = &MatchRecord> {
        self.live.iter().filter_map(|n| self.matches.get(n))
    }

    /// Remembered matches that have ended, first ended first.
    pub fn ended_matches(&self) -> impl Iterator<Item = &MatchRecord> {
        self.ended.iter().filter_map(|n| self.matches.get(n))
    }

    /// The reference of a match number from an event.
    pub fn reference(&self, number: u64) -> MatchRef {
        MatchRef {
            instance: self.instance.clone(),
            number,
        }
    }

    // --- Events ---

    /// Events that have not been marked as read, oldest first.
    pub fn events(&self) -> impl Iterator<Item = &Event> {
        self.events.iter()
    }

    /// Forget every event up to and including this number. Returns how many.
    pub fn mark_read(&mut self, number: u64) -> Result<usize, EngineError> {
        let newest = self.next_event - 1;
        if number > newest {
            return Err(EngineError::UnknownEvent { newest });
        }
        let read = self.events.partition_point(|e| e.number <= number);
        self.events.drain(..read);
        Ok(read)
    }

    /// Unread events dropped so far because there were more than the limit.
    /// After a loss, read the state again with the lookup methods.
    pub fn lost_events(&self) -> u64 {
        self.lost_events
    }

    // --- Inner workings ---

    fn emit(&mut self, kind: EventKind) {
        self.events.push_back(Event {
            number: self.next_event,
            at_ms: self.now_ms,
            kind,
        });
        self.next_event += 1;
        if self.events.len() > self.max_events {
            self.events.pop_front();
            self.lost_events += 1;
        }
    }

    fn number(&self, reference: &MatchRef) -> Result<u64, EngineError> {
        if reference.instance != self.instance {
            return Err(EngineError::WrongInstance);
        }
        if reference.number == 0 || reference.number >= self.next_match {
            return Err(EngineError::UnknownMatch);
        }
        Ok(reference.number)
    }

    fn authorized(&self, capability: &HostCapability) -> Result<u64, EngineError> {
        if !Arc::ptr_eq(&capability.run, &self.run) {
            return Err(EngineError::WrongInstance);
        }
        self.number(&capability.reference)
    }

    fn missing(&self, number: u64) -> EngineError {
        if number < self.next_match {
            EngineError::ForgottenMatch
        } else {
            EngineError::UnknownMatch
        }
    }

    fn record_mut(&mut self, number: u64) -> Result<&mut MatchRecord, EngineError> {
        let missing = self.missing(number);
        self.matches.get_mut(&number).ok_or(missing)
    }

    /// End a live match: free its players and move it to the history. Returns
    /// a copy, because a short history may already have dropped it.
    fn end(&mut self, number: u64, reason: EndReason) -> Option<MatchRecord> {
        let record = self.matches.get_mut(&number)?;
        record.state = MatchState::Ended {
            at_ms: self.now_ms,
            reason,
        };
        let record = record.clone();
        self.live.remove(&number);
        for entry in &record.entries {
            self.playing.remove(entry.group.id());
            for member in entry.group.members() {
                self.players.remove(&member.id);
            }
        }
        self.ended.push_back(number);
        while self.ended.len() > self.max_ended_matches {
            if let Some(oldest) = self.ended.pop_front() {
                self.matches.remove(&oldest);
            }
        }
        self.emit(EventKind::MatchEnded { number, reason });
        Some(record)
    }

    fn requeue(&mut self, number: u64, entry: Entry) {
        let group = entry.group.id().to_string();
        self.enqueue(entry);
        self.emit(EventKind::Requeued { number, group });
    }
}

fn refused(error: ConductError) -> EngineError {
    match error {
        ConductError::TimeWentBack { previous_ms } => EngineError::TimeWentBack {
            now_ms: previous_ms,
        },
        // The only other refusal of these calls.
        _ => EngineError::InvalidId,
    }
}
