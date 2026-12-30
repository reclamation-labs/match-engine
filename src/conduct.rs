//! Broken commitments and what follows from them.
//!
//! A reneg is a player who declines a match, does not answer the ready check or
//! leaves early. The host decides what each kind costs and what the cost leads
//! to: a [`ConductPolicy`] holds the weights, the ladder of waiting penalties
//! and the rates of recovery, and this module contains no punishment of its
//! own. A [`ConductLedger`] applies the policy to players.
//!
//! The ledger only knows what the host reports. A lost connection is not a
//! reneg unless the host records one.
//!
//! [`after_failed_ready_check`] is separate and keeps nothing. It says which
//! groups go back to the queue, who reneged and who is free to join again.
//!
//! ```
//! use match_engine::conduct::{
//!     ConductLedger, ConductPolicy, PenaltyStep, Recovery, RenegKind, Weights,
//! };
//!
//! let policy = ConductPolicy::new(
//!     Weights { declined: 1, no_answer: 2, left_early: 5 },
//!     &[
//!         PenaltyStep { from_points: 2, wait_ms: 60_000 },
//!         PenaltyStep { from_points: 6, wait_ms: 600_000 },
//!     ],
//! )?
//! .with_clean_match_credit(1)
//! .with_recovery(Recovery::new(1, 3_600_000)?);
//!
//! let mut ledger = ConductLedger::new(policy);
//! ledger.record_reneg("pilot-a", RenegKind::Declined, 0)?;
//! assert!(ledger.standing("pilot-a", 0)?.may_queue());
//! ledger.record_reneg("pilot-a", RenegKind::NoAnswer, 1_000)?;
//! assert_eq!(ledger.standing("pilot-a", 1_000)?.blocked_until_ms, Some(61_000));
//! # Ok::<(), match_engine::conduct::ConductError>(())
//! ```
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use crate::formation::Group;
use crate::validate_id;

/// Why a policy, a report or a set of answers was refused. Nothing changes when
/// one is returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConductError {
    /// A player id is empty, longer than 64 bytes, or has a control character.
    InvalidId,
    /// Ladder steps must start at one point or more, need ever more points and
    /// never wait less than the step before.
    LadderOrder { step: usize },
    /// Recovery needs an interval above zero.
    InvalidRecovery,
    /// The supplied time is earlier than the last recorded report.
    TimeWentBack { previous_ms: u64 },
    /// Two groups of one ready check share an id.
    DuplicateGroup(String),
    /// A player is in two groups of one ready check.
    DuplicatePlayer(String),
    /// A player was given two answers.
    DuplicateAnswer(String),
    /// A player in the match was given no answer.
    MissingAnswer(String),
    /// An answer names a player who is not in the match.
    UnknownPlayer(String),
}

impl std::fmt::Display for ConductError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidId => write!(f, "ids must be 1 to 64 bytes, no control codes"),
            Self::LadderOrder { step } => write!(f, "penalty step {step} is out of order"),
            Self::InvalidRecovery => write!(f, "recovery interval must be above zero"),
            Self::TimeWentBack { previous_ms } => {
                write!(f, "time is earlier than the previous {previous_ms} ms")
            }
            Self::DuplicateGroup(id) => write!(f, "group {id} appears twice"),
            Self::DuplicatePlayer(id) => write!(f, "player {id} is in two groups"),
            Self::DuplicateAnswer(id) => write!(f, "player {id} has two answers"),
            Self::MissingAnswer(id) => write!(f, "player {id} has no answer"),
            Self::UnknownPlayer(id) => write!(f, "player {id} is not in the match"),
        }
    }
}

impl std::error::Error for ConductError {}

/// How a commitment was broken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenegKind {
    /// Turned the match down.
    Declined,
    /// Let the ready check run out.
    NoAnswer,
    /// Left a match before it ended.
    LeftEarly,
}

/// Points for each kind of reneg. A kind with weight zero has no effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Weights {
    pub declined: u32,
    pub no_answer: u32,
    pub left_early: u32,
}

/// From `from_points` upward, each new reneg blocks the player for `wait_ms`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PenaltyStep {
    pub from_points: u32,
    pub wait_ms: u64,
}

/// Points forgiven with time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recovery {
    points: u32,
    every_ms: u64,
}

impl Recovery {
    /// Forgive `points` for each whole `every_ms`, counted from the reneg that
    /// ended a clean standing. Zero points never recovers.
    pub fn new(points: u32, every_ms: u64) -> Result<Self, ConductError> {
        if every_ms == 0 {
            return Err(ConductError::InvalidRecovery);
        }
        Ok(Self { points, every_ms })
    }
}

/// The host's rules. The default counts nothing and blocks nobody.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConductPolicy {
    weights: Weights,
    ladder: Vec<PenaltyStep>,
    clean_match_credit: u32,
    recovery: Option<Recovery>,
}

impl ConductPolicy {
    /// An empty ladder keeps count without ever blocking anyone. Nothing is
    /// forgiven, except by pardon, until a credit or a recovery is added.
    pub fn new(weights: Weights, ladder: &[PenaltyStep]) -> Result<Self, ConductError> {
        for (step, rung) in ladder.iter().enumerate() {
            let ordered = match step.checked_sub(1).map(|before| ladder[before]) {
                None => rung.from_points > 0,
                Some(before) => {
                    rung.from_points > before.from_points && rung.wait_ms >= before.wait_ms
                }
            };
            if !ordered {
                return Err(ConductError::LadderOrder { step });
            }
        }
        Ok(Self {
            weights,
            ladder: ladder.to_vec(),
            clean_match_credit: 0,
            recovery: None,
        })
    }

    /// Points forgiven for each clean match.
    pub fn with_clean_match_credit(mut self, points: u32) -> Self {
        self.clean_match_credit = points;
        self
    }

    /// Points forgiven with time.
    pub fn with_recovery(mut self, recovery: Recovery) -> Self {
        self.recovery = Some(recovery);
        self
    }

    fn weight(&self, kind: RenegKind) -> u32 {
        match kind {
            RenegKind::Declined => self.weights.declined,
            RenegKind::NoAnswer => self.weights.no_answer,
            RenegKind::LeftEarly => self.weights.left_early,
        }
    }

    fn wait_for(&self, points: u32) -> u64 {
        self.ladder
            .iter()
            .rev()
            .find(|step| points >= step.from_points)
            .map_or(0, |step| step.wait_ms)
    }
}

/// Where a player stands at one moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Standing {
    /// Zero is a clean standing.
    pub points: u32,
    /// When the player may queue again, if they may not now.
    pub blocked_until_ms: Option<u64>,
}

impl Standing {
    pub fn may_queue(&self) -> bool {
        self.blocked_until_ms.is_none()
    }
}

#[derive(Debug, Clone, Copy)]
struct Record {
    points: u32,
    /// Recovery has been counted up to here.
    recovered_to_ms: u64,
    blocked_until_ms: u64,
}

impl Record {
    fn recover(mut self, recovery: Option<Recovery>, now_ms: u64) -> Self {
        let Some(recovery) = recovery else {
            return self;
        };
        // Whole intervals only; the rest keeps counting, so asking often gives
        // the same answer as asking once.
        let intervals = now_ms.saturating_sub(self.recovered_to_ms) / recovery.every_ms;
        let forgiven = u128::from(intervals) * u128::from(recovery.points);
        self.points = u128::from(self.points).saturating_sub(forgiven) as u32;
        self.recovered_to_ms += intervals * recovery.every_ms;
        self
    }

    fn standing(&self, now_ms: u64) -> Standing {
        Standing {
            points: self.points,
            blocked_until_ms: (self.blocked_until_ms > now_ms).then_some(self.blocked_until_ms),
        }
    }

    fn matters(&self, now_ms: u64) -> bool {
        self.standing(now_ms) != Standing::default()
    }
}

/// Reneg records for players, by id. Players without a record are in clean
/// standing. In memory only.
#[derive(Debug, Clone)]
pub struct ConductLedger {
    policy: ConductPolicy,
    now_ms: u64,
    records: BTreeMap<String, Record>,
}

impl ConductLedger {
    pub fn new(policy: ConductPolicy) -> Self {
        Self {
            policy,
            now_ms: 0,
            records: BTreeMap::new(),
        }
    }

    /// Add the weight of a reneg, then block the player for the wait the ladder
    /// gives for the new total. A block already running is never shortened.
    pub fn record_reneg(
        &mut self,
        player: &str,
        kind: RenegKind,
        now_ms: u64,
    ) -> Result<Standing, ConductError> {
        self.check(player, now_ms)?;
        self.now_ms = now_ms;
        let weight = self.policy.weight(kind);
        if weight == 0 {
            return self.standing(player, now_ms);
        }
        let mut record = self
            .current(player, now_ms)
            .filter(|r| r.points > 0)
            .unwrap_or(Record {
                points: 0,
                recovered_to_ms: now_ms,
                blocked_until_ms: self.records.get(player).map_or(0, |r| r.blocked_until_ms),
            });
        record.points = record.points.saturating_add(weight);
        let until = now_ms.saturating_add(self.policy.wait_for(record.points));
        record.blocked_until_ms = record.blocked_until_ms.max(until);
        self.records.insert(player.to_string(), record);
        Ok(record.standing(now_ms))
    }

    /// Forgive the policy's credit for a match played to its end. A block that
    /// is already running stays.
    pub fn record_clean_match(
        &mut self,
        player: &str,
        now_ms: u64,
    ) -> Result<Standing, ConductError> {
        self.check(player, now_ms)?;
        self.now_ms = now_ms;
        let Some(mut record) = self.current(player, now_ms) else {
            return Ok(Standing::default());
        };
        record.points = record.points.saturating_sub(self.policy.clean_match_credit);
        if record.matters(now_ms) {
            self.records.insert(player.to_string(), record);
        } else {
            self.records.remove(player);
        }
        Ok(record.standing(now_ms))
    }

    /// Forget everything about a player, including a running block. Returns
    /// whether there was a record, even one that no longer matters; ask
    /// [`ConductLedger::standing`] first to know whether it still did.
    pub fn pardon(&mut self, player: &str) -> Result<bool, ConductError> {
        validate_id(player).map_err(|_| ConductError::InvalidId)?;
        Ok(self.records.remove(player).is_some())
    }

    /// A player's standing at `now_ms`, which may not be earlier than the last
    /// report.
    pub fn standing(&self, player: &str, now_ms: u64) -> Result<Standing, ConductError> {
        self.check(player, now_ms)?;
        Ok(self
            .current(player, now_ms)
            .map_or(Standing::default(), |r| r.standing(now_ms)))
    }

    /// Remove records with no points left and no running block. Returns how
    /// many were removed. Without a recovery rate, points stay until clean
    /// matches or a pardon clear them, and so do their records.
    pub fn remove_settled(&mut self, now_ms: u64) -> Result<usize, ConductError> {
        if now_ms < self.now_ms {
            return Err(ConductError::TimeWentBack {
                previous_ms: self.now_ms,
            });
        }
        self.now_ms = now_ms;
        let before = self.records.len();
        let recovery = self.policy.recovery;
        self.records
            .retain(|_, record| record.recover(recovery, now_ms).matters(now_ms));
        Ok(before - self.records.len())
    }

    /// Number of players with a record.
    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    fn current(&self, player: &str, now_ms: u64) -> Option<Record> {
        self.records
            .get(player)
            .map(|r| r.recover(self.policy.recovery, now_ms))
    }

    fn check(&self, player: &str, now_ms: u64) -> Result<(), ConductError> {
        validate_id(player).map_err(|_| ConductError::InvalidId)?;
        if now_ms < self.now_ms {
            return Err(ConductError::TimeWentBack {
                previous_ms: self.now_ms,
            });
        }
        Ok(())
    }
}

/// What one player did in a ready check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadyAnswer {
    Accepted,
    Declined,
    NoAnswer,
    /// Lost the connection. The player is not returned to the queue, but this
    /// is not a reneg. A host that wants it to count reports `NoAnswer`.
    Disconnected,
    /// The check ended, because somebody else did not accept, while this player
    /// still had time to answer. Treated like an acceptance.
    Undecided,
}

/// What happens to one group after a failed ready check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupAfter {
    /// Nobody refused. Put this group back unchanged: its joining time, and
    /// so its waiting time, is kept.
    Requeue(Group),
    /// Someone did not accept, so this is no longer the group that joined and
    /// it leaves the queue.
    Dissolved {
        group: String,
        /// Members who accepted. They have no penalty and may join again, each
        /// alone or in a new group; joining with `waiting_since_ms` keeps
        /// their waiting time.
        released: Vec<String>,
        waiting_since_ms: u64,
    },
}

/// The result of a failed ready check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadyCheckOutcome {
    /// One entry for each group, by joining time and then id.
    pub groups: Vec<GroupAfter>,
    /// Players who reneged, by id. The host passes these to
    /// [`ConductLedger::record_reneg`] if it wants them recorded.
    pub renegs: Vec<(String, RenegKind)>,
}

/// Work out what follows when a match did not start.
///
/// `groups` are the groups of the failed match and `answers` has exactly one
/// answer for each of their players. If the match failed for another reason and
/// everybody accepted, every group is requeued.
pub fn after_failed_ready_check(
    groups: &[Group],
    answers: &[(&str, ReadyAnswer)],
) -> Result<ReadyCheckOutcome, ConductError> {
    let mut given = BTreeMap::new();
    for &(player, answer) in answers {
        if given.insert(player, answer).is_some() {
            return Err(ConductError::DuplicateAnswer(player.to_string()));
        }
    }
    let mut ordered: Vec<&Group> = groups.iter().collect();
    ordered.sort_by(|a, b| (a.joined_ms(), a.id()).cmp(&(b.joined_ms(), b.id())));

    let mut outcome = ReadyCheckOutcome {
        groups: Vec::with_capacity(groups.len()),
        renegs: Vec::new(),
    };
    let mut ids = BTreeSet::new();
    let mut players = BTreeSet::new();
    for group in ordered {
        if !ids.insert(group.id()) {
            return Err(ConductError::DuplicateGroup(group.id().to_string()));
        }
        let mut released = Vec::new();
        for member in group.members() {
            let id = member.id.as_str();
            if !players.insert(id) {
                return Err(ConductError::DuplicatePlayer(id.to_string()));
            }
            let kind = match given.get(id) {
                None => return Err(ConductError::MissingAnswer(id.to_string())),
                Some(ReadyAnswer::Accepted | ReadyAnswer::Undecided) => {
                    released.push(id.to_string());
                    continue;
                }
                Some(ReadyAnswer::Disconnected) => continue,
                Some(ReadyAnswer::Declined) => RenegKind::Declined,
                Some(ReadyAnswer::NoAnswer) => RenegKind::NoAnswer,
            };
            outcome.renegs.push((id.to_string(), kind));
        }
        outcome
            .groups
            .push(if released.len() == group.members().len() {
                GroupAfter::Requeue(group.clone())
            } else {
                GroupAfter::Dissolved {
                    group: group.id().to_string(),
                    released,
                    waiting_since_ms: group.joined_ms(),
                }
            });
    }
    if let Some(stranger) = given.keys().find(|p| !players.contains(*p)) {
        return Err(ConductError::UnknownPlayer(stranger.to_string()));
    }
    outcome.renegs.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(outcome)
}
