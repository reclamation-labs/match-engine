//! The engine under random use, checked after every call against a small model
//! written only for this test, which shares no code with the engine.
//!
//! The model does not choose matches; it checks that the engine's choice is
//! allowed. Everything else it predicts: whether a call is refused, where every
//! player is, how long they have waited, who is blocked, which places are
//! taken and how many matches ended for which reason.
use std::collections::{BTreeMap, BTreeSet};

use match_engine::conduct::{ConductPolicy, PenaltyStep, ReadyAnswer, Weights};
use match_engine::engine::{
    AfterMatch, EndReason, Engine, EngineError, EngineOptions, EventKind, FormatSettings,
    HostCapability, JoinRequest, MatchRef, MatchState, Place, PlayerPlace, RatingPolicy,
    ReportStatus, Room,
};
use match_engine::format::Format;
use match_engine::formation::{HoldPolicy, KeepPolicy, LookAhead, Player};
use match_engine::ratings::Ranking;

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> Option<&'a T> {
        (!items.is_empty()).then(|| &items[self.below(items.len() as u64) as usize])
    }
}

/// name, sides, smallest side, largest side, ready ms, start ms, back to queue
type Rules = (&'static str, usize, usize, usize, u64, u64, bool);

const FORMATS: [Rules; 5] = [
    ("duel", 2, 1, 1, 10_000, 15_000, true),
    ("squads", 2, 4, 4, 15_000, 20_000, false),
    ("battle", 2, 10, 10, 20_000, 30_000, false),
    ("melee", 6, 1, 1, 12_000, 20_000, false),
    ("hockey", 2, 3, 6, 15_000, 20_000, true),
];

fn rules(name: &str) -> Rules {
    *FORMATS.iter().find(|f| f.0 == name).unwrap()
}

const DECLINED: u32 = 1;
const NO_ANSWER: u32 = 2;
const LEFT_EARLY: u32 = 4;
const LADDER: [(u32, u64); 2] = [(3, 60_000), (8, 300_000)];
const MAX_ENDED: usize = 25;
const MAX_EVENTS: usize = 400;

fn new_engine(name: &str) -> Engine {
    let options = EngineOptions {
        look_ahead: LookAhead {
            hold: Some(HoldPolicy {
                max_hold_ms: 20_000,
                min_balance_gain: 50,
            }),
            keep: Some(KeepPolicy {
                max_missing: 2,
                max_keep_ms: 20_000,
            }),
        },
        conduct: ConductPolicy::new(
            Weights {
                declined: DECLINED,
                no_answer: NO_ANSWER,
                left_early: LEFT_EARLY,
            },
            &LADDER.map(|(from_points, wait_ms)| PenaltyStep {
                from_points,
                wait_ms,
            }),
        )
        .unwrap()
        .with_clean_match_credit(1),
        max_ended_matches: MAX_ENDED,
        max_events: MAX_EVENTS,
        ..EngineOptions::default()
    };
    let mut engine = Engine::new(name, options).unwrap();
    for (name, sides, min, max, ready, start, back) in FORMATS {
        let rule = if back {
            AfterMatch::Requeue
        } else {
            AfterMatch::Leave
        };
        engine
            .register(
                FormatSettings::new(Format::equal_sides(name, sides, min, max).unwrap())
                    .with_ready_ms(ready)
                    .with_start_ms(start)
                    .with_rating(RatingPolicy::Elo)
                    .with_after_match(rule),
            )
            .unwrap();
    }
    engine
}

#[derive(Debug, Clone)]
struct Party {
    id: String,
    players: Vec<String>,
    formats: BTreeSet<String>,
    since: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    Asking(u64),
    Agreed(u64),
    Playing,
}

#[derive(Debug)]
struct Game {
    format: String,
    parties: Vec<Party>,
    yes: BTreeSet<String>,
    left: BTreeSet<String>,
    phase: Phase,
}

impl Game {
    fn players(&self) -> Vec<String> {
        self.parties
            .iter()
            .flat_map(|p| p.players.clone())
            .collect()
    }
}

#[derive(Debug, Default)]
struct Model {
    now: u64,
    waiting: Vec<Party>,
    games: BTreeMap<u64, Game>,
    places: BTreeMap<Place, u64>,
    results: BTreeMap<u64, Vec<u32>>,
    points: BTreeMap<String, u32>,
    blocked: BTreeMap<String, u64>,
    formed: u64,
    ends: BTreeMap<&'static str, usize>,
}

impl Model {
    fn busy(&self, player: &str) -> bool {
        self.waiting
            .iter()
            .chain(self.games.values().flat_map(|g| &g.parties))
            .any(|p| p.players.iter().any(|x| x == player))
    }

    fn is_blocked(&self, player: &str) -> bool {
        self.blocked.get(player).is_some_and(|&t| t > self.now)
    }

    fn may_join(&self, party: &Party) -> bool {
        let sizes = party.formats.iter().map(|f| rules(f).3).max();
        let same_id = self
            .waiting
            .iter()
            .chain(self.games.values().flat_map(|g| &g.parties))
            .any(|p| p.id == party.id);
        !same_id
            && sizes.is_some_and(|largest| party.players.len() <= largest)
            && party
                .players
                .iter()
                .all(|p| !self.busy(p) && !self.is_blocked(p))
    }

    fn punish(&mut self, player: &str, points: u32) {
        let total = self.points.entry(player.to_string()).or_default();
        *total += points;
        let wait = LADDER.iter().rev().find(|(from, _)| *total >= *from);
        if let Some((_, wait)) = wait {
            let until = self.blocked.entry(player.to_string()).or_default();
            *until = (*until).max(self.now + wait);
        }
    }

    fn count(&mut self, why: &'static str) {
        *self.ends.entry(why).or_default() += 1;
    }

    /// A check failed: `guilty` get points, `gone` do not return.
    fn check_failed(&mut self, number: u64, guilty: &[(String, u32)], gone: &[String]) {
        let game = self.games.remove(&number).unwrap();
        for (player, points) in guilty {
            self.punish(player, *points);
        }
        for party in game.parties {
            if !party.players.iter().any(|p| gone.contains(p)) {
                self.waiting.push(party);
            }
        }
        self.count("failed check");
    }

    fn never_started(&mut self, number: u64, why: &'static str) {
        let game = self.games.remove(&number).unwrap();
        self.waiting.extend(game.parties);
        self.count(why);
    }

    fn played(&mut self, number: u64, why: &'static str) {
        let game = self.games.remove(&number).unwrap();
        if why == "settled" {
            for player in game.players() {
                if !game.left.contains(&player) {
                    let points = self.points.entry(player).or_default();
                    *points = points.saturating_sub(1);
                }
            }
        }
        if rules(&game.format).6 {
            for mut party in game.parties {
                if !party.players.iter().any(|p| game.left.contains(p)) {
                    party.since = self.now;
                    self.waiting.push(party);
                }
            }
        }
        self.count(why);
    }

    fn advance(&mut self, now: u64) {
        self.now = now;
        let due: Vec<(u64, Phase)> = self.games.iter().map(|(n, g)| (*n, g.phase)).collect();
        for (number, phase) in due {
            match phase {
                Phase::Asking(until) if until <= now => {
                    let game = &self.games[&number];
                    let silent: Vec<String> = game
                        .players()
                        .into_iter()
                        .filter(|p| !game.yes.contains(p))
                        .collect();
                    let guilty: Vec<(String, u32)> =
                        silent.iter().map(|p| (p.clone(), NO_ANSWER)).collect();
                    self.check_failed(number, &guilty, &silent);
                }
                Phase::Agreed(until) if until <= now => {
                    self.never_started(number, "not started");
                }
                _ => {}
            }
        }
    }
}

struct World {
    engine: Engine,
    model: Model,
    rng: Rng,
    capabilities: BTreeMap<u64, HostCapability>,
    /// From an engine with the same name: must never be accepted.
    stranger: HostCapability,
    people: usize,
    refusals: usize,
    last_event: u64,
    seen_ends: BTreeMap<&'static str, usize>,
}

fn a_foreign_capability(name: &str) -> HostCapability {
    let mut engine = new_engine(name);
    for player in ["x0", "x1"] {
        engine
            .join(JoinRequest::solo(player, 1000, &["duel"]))
            .unwrap();
    }
    let round = engine.form_matches(Room::Matches(1), &[]).unwrap();
    for player in ["x0", "x1"] {
        engine
            .answer(&round.formed[0], player, ReadyAnswer::Accepted)
            .unwrap();
    }
    engine.start(&round.formed[0]).unwrap()
}

impl World {
    fn new(seed: u64, people: usize) -> Self {
        let mut world = Self {
            engine: new_engine("evening"),
            model: Model::default(),
            rng: Rng(seed),
            capabilities: BTreeMap::new(),
            stranger: a_foreign_capability("evening"),
            people,
            refusals: 0,
            last_event: 0,
            seen_ends: BTreeMap::new(),
        };
        world.check();
        world
    }

    /// Make a call whose success the model has predicted. A refusal must leave
    /// every private field as it was.
    fn call<T: std::fmt::Debug>(
        &mut self,
        allowed: bool,
        call: impl FnOnce(&mut Engine) -> Result<T, EngineError>,
    ) -> Option<T> {
        // Comparing is slow. The evening does it for every tenth refusal.
        let compare = !allowed && (self.people <= 60 || self.refusals.is_multiple_of(10));
        let before = compare.then(|| format!("{:?}", self.engine));
        let answer = call(&mut self.engine);
        assert_eq!(answer.is_ok(), allowed, "{answer:?} at {}", self.model.now);
        if let Some(before) = before {
            assert_eq!(before, format!("{:?}", self.engine));
        }
        self.refusals += usize::from(!allowed);
        answer.ok()
    }

    fn a_player(&mut self) -> String {
        let people = self.people as u64;
        format!("p{:03}", self.rng.below(people))
    }

    fn a_match(&mut self) -> Option<u64> {
        // Mostly live matches, sometimes any match there ever was, or none yet.
        if self.rng.chance(90) {
            let live: Vec<u64> = self.model.games.keys().copied().collect();
            self.rng.pick(&live).copied()
        } else {
            Some(self.rng.below(self.model.formed + 2))
        }
    }

    fn reference(&self, number: u64) -> MatchRef {
        self.engine.reference(number)
    }

    fn join(&mut self) {
        let size = match self.rng.below(10) {
            0..=5 => 1,
            6..=7 => 2,
            8 => 3,
            _ => 5,
        };
        let players: Vec<String> = (0..size).map(|_| self.a_player()).collect();
        if players.iter().collect::<BTreeSet<_>>().len() != size {
            return;
        }
        let id = if size == 1 {
            players[0].clone()
        } else {
            format!("g{}", self.rng.below(40))
        };
        let mut formats: BTreeSet<String> = BTreeSet::new();
        for _ in 0..=self.rng.below(2) {
            formats.insert(FORMATS[self.rng.below(5) as usize].0.to_string());
        }
        let ago = if self.rng.chance(20) { 5_000 } else { 0 };
        let party = Party {
            id: id.clone(),
            players,
            formats,
            since: self.model.now.saturating_sub(ago),
        };
        let allowed = self.model.may_join(&party);
        let request = JoinRequest::group(
            &party.id,
            party
                .players
                .iter()
                .map(|p| Player::new(p, 600 + self.rng.below(900) as i32))
                .collect(),
            &party.formats.iter().map(String::as_str).collect::<Vec<_>>(),
        )
        .with_waiting_since(party.since);
        if self.call(allowed, |e| e.join(request)).is_some() {
            self.model.waiting.push(party);
        }
    }

    fn leave(&mut self) {
        let player = self.a_player();
        let at = self
            .model
            .waiting
            .iter()
            .position(|p| p.players.contains(&player));
        self.call(at.is_some(), |e| e.leave_queue(&player));
        if let Some(at) = at {
            self.model.waiting.remove(at);
        }
    }

    fn pardon(&mut self) {
        let player = self.a_player();
        self.call(true, |e| e.pardon(&player));
        self.model.points.remove(&player);
        self.model.blocked.remove(&player);
    }

    fn form(&mut self) {
        let all: Vec<Place> = (0..6)
            .map(|i| Place::new("server-1", "arena-1", &format!("slot-{i}")))
            .collect();
        let offer: Vec<Place> = if self.rng.chance(95) {
            all.into_iter()
                .filter(|p| !self.model.places.contains_key(p))
                .collect()
        } else {
            all
        };
        let allowed = offer.iter().all(|p| !self.model.places.contains_key(p));
        let places = self.rng.chance(85);
        let round = if places {
            self.call(allowed, |e| e.form_matches(Room::Places(&offer), &[]))
        } else {
            self.call(true, |e| e.form_matches(Room::Matches(1), &[]))
        };
        let Some(round) = round else { return };
        assert!(round.formed.len() <= if places { offer.len() } else { 1 });
        for (at, reference) in round.formed.iter().enumerate() {
            self.model.formed += 1;
            assert_eq!(reference.number, self.model.formed, "numbers have no gaps");
            let record = self.engine.match_record(reference).unwrap();
            let (_, sides, min, max, ready, _, _) = rules(&record.found.format);
            assert_eq!(record.found.sides.len(), sides);
            let sizes: Vec<usize> = record.found.sides.iter().map(|s| s.players.len()).collect();
            assert!(sizes.iter().all(|n| (min..=max).contains(n)));
            assert!(sizes.iter().all(|n| *n == sizes[0]), "{sizes:?}");
            // Groups are whole, were waiting, and asked for this format.
            let mut parties = Vec::new();
            for side in &record.found.sides {
                let mut players = BTreeSet::new();
                for id in &side.groups {
                    let found = self.model.waiting.iter().position(|p| p.id == *id).unwrap();
                    let party = self.model.waiting.remove(found);
                    assert!(party.formats.contains(&record.found.format));
                    players.extend(party.players.iter().cloned());
                    parties.push(party);
                }
                assert_eq!(players, side.players.iter().cloned().collect());
            }
            if places {
                assert_eq!(record.place.as_ref(), Some(&offer[at]));
                self.model
                    .places
                    .insert(offer[at].clone(), reference.number);
            } else {
                assert_eq!(record.place, None);
            }
            self.model.games.insert(
                reference.number,
                Game {
                    format: record.found.format.clone(),
                    parties,
                    yes: BTreeSet::new(),
                    left: BTreeSet::new(),
                    phase: Phase::Asking(self.model.now + ready),
                },
            );
        }
    }

    fn answer(&mut self) {
        let asking: Vec<u64> = self
            .model
            .games
            .iter()
            .filter(|(_, g)| matches!(g.phase, Phase::Asking(_)))
            .map(|(n, _)| *n)
            .collect();
        let number = match self.rng.pick(&asking) {
            Some(number) if self.rng.chance(95) => *number,
            _ => match self.a_match() {
                Some(number) if self.rng.chance(20) => number,
                _ => return,
            },
        };
        let mut player = self.a_player();
        let game = self.model.games.get(&number);
        if let Some(game) = game
            && self.rng.chance(98)
        {
            // Often somebody who has not answered yet.
            let players = game.players();
            let open: Vec<String> = players
                .iter()
                .filter(|p| !game.yes.contains(*p))
                .cloned()
                .collect();
            let from = if open.is_empty() { &players } else { &open };
            player = self.rng.pick(from).unwrap().clone();
        }
        let answer = match self.rng.below(200) {
            0..=1 => ReadyAnswer::Declined,
            2 => ReadyAnswer::Disconnected,
            3 => ReadyAnswer::NoAnswer,
            4 => ReadyAnswer::Undecided,
            _ => ReadyAnswer::Accepted,
        };
        let allowed = answer != ReadyAnswer::Undecided
            && game.is_some_and(|g| g.phase != Phase::Playing && g.players().contains(&player));
        let reference = self.reference(number);
        self.call(allowed, |e| e.answer(&reference, &player, answer));
        if !allowed {
            return;
        }
        if answer != ReadyAnswer::Accepted {
            let guilty: Vec<(String, u32)> = match answer {
                ReadyAnswer::Declined => vec![(player.clone(), DECLINED)],
                ReadyAnswer::NoAnswer => vec![(player.clone(), NO_ANSWER)],
                _ => Vec::new(),
            };
            self.model.check_failed(number, &guilty, &[player]);
            return;
        }
        let now = self.model.now;
        let game = self.model.games.get_mut(&number).unwrap();
        if game.yes.insert(player) && game.yes.len() == game.players().len() {
            game.phase = Phase::Agreed(now + rules(&game.format).5);
        }
    }

    fn start(&mut self) {
        let Some(number) = self.a_match() else { return };
        let game = self.model.games.get_mut(&number);
        let allowed = game.is_some_and(|game| {
            let agreed = matches!(game.phase, Phase::Agreed(_));
            if agreed {
                game.phase = Phase::Playing;
            }
            agreed
        });
        let reference = self.reference(number);
        if let Some(capability) = self.call(allowed, |e| e.start(&reference)) {
            self.capabilities.insert(number, capability);
        }
    }

    fn a_capability(&mut self) -> Option<u64> {
        let all: Vec<u64> = self.capabilities.keys().copied().collect();
        self.rng.pick(&all).copied()
    }

    fn leave_early(&mut self) {
        let Some(number) = self.a_capability() else {
            return;
        };
        let player = match self.model.games.get(&number) {
            Some(game) if self.rng.chance(90) => self.rng.pick(&game.players()).unwrap().clone(),
            _ => self.a_player(),
        };
        let allowed = self
            .model
            .games
            .get(&number)
            .is_some_and(|g| g.players().contains(&player));
        let capability = self.capabilities.remove(&number).unwrap();
        let answer = self.call(allowed, |e| e.report_left_early(&capability, &player));
        self.capabilities.insert(number, capability);
        if allowed {
            let game = self.model.games.get_mut(&number).unwrap();
            let new = game.left.insert(player.clone());
            assert_eq!(answer, Some(new));
            if new {
                self.model.punish(&player, LEFT_EARLY);
            }
        }
    }

    fn report(&mut self) {
        if self.rng.chance(3) {
            let before = format!("{:?}", self.engine);
            let draw = Ranking::draw(2).unwrap();
            assert_eq!(
                self.engine.report_result(&self.stranger, &draw),
                Err(EngineError::WrongInstance)
            );
            assert_eq!(before, format!("{:?}", self.engine));
        }
        let Some(number) = self.a_capability() else {
            return;
        };
        let remembered = self
            .engine
            .match_record(&self.reference(number))
            .ok()
            .map(|r| r.found.sides.len());
        let sides = remembered.unwrap_or(2);
        let places: Vec<u32> = (0..sides).map(|_| 1 + self.rng.below(2) as u32).collect();
        let ranking = Ranking::from_places(&places).unwrap();
        let live = self.model.games.contains_key(&number);
        let known = self.model.results.get(&number);
        let retry = remembered.is_some() && known.is_some_and(|k| k == ranking.places());
        let capability = self.capabilities.remove(&number).unwrap();
        let status = self.call(live || retry, |e| e.report_result(&capability, &ranking));
        self.capabilities.insert(number, capability);
        if live {
            assert_eq!(status, Some(ReportStatus::Recorded));
            self.model.results.insert(number, ranking.places().to_vec());
            self.model.played(number, "settled");
        } else if retry {
            assert_eq!(status, Some(ReportStatus::AlreadyRecorded));
        }
    }

    fn cancel(&mut self) {
        let Some(number) = self.a_match() else { return };
        let phase = self.model.games.get(&number).map(|g| g.phase);
        let reference = self.reference(number);
        self.call(phase.is_some(), |e| e.cancel(&reference));
        match phase {
            Some(Phase::Playing) => self.model.played(number, "cancelled"),
            Some(_) => self.model.never_started(number, "cancelled"),
            None => {}
        }
    }

    fn clear(&mut self) {
        let ended: Vec<u64> = self
            .model
            .places
            .values()
            .copied()
            .filter(|n| !self.model.games.contains_key(n))
            .collect();
        let number = match self.rng.pick(&ended) {
            Some(number) if self.rng.chance(90) => *number,
            _ => match self.a_match() {
                Some(number) => number,
                None => return,
            },
        };
        let holds = self.model.places.values().any(|n| *n == number);
        let reference = self.reference(number);
        let without_place = self
            .engine
            .match_record(&reference)
            .is_ok_and(|r| r.place.is_none());
        let allowed = (1..=self.model.formed).contains(&number)
            && !self.model.games.contains_key(&number)
            && !without_place;
        let answer = self.call(allowed, |e| e.confirm_clear(&reference));
        if allowed {
            assert_eq!(answer, Some(holds));
            self.model.places.retain(|_, n| *n != number);
        }
    }

    fn wait(&mut self, up_to: u64) {
        if self.rng.chance(2) && self.model.now > 0 {
            let past = self.rng.below(self.model.now);
            self.call(false, |e| e.advance_to(past));
        }
        let now = self.model.now + self.rng.below(up_to);
        self.call(true, |e| e.advance_to(now));
        self.model.advance(now);
    }

    /// Compare everything that can be seen.
    fn check(&mut self) {
        let engine = &self.engine;
        let model = &self.model;
        assert_eq!(engine.now_ms(), model.now);

        // Each player is in exactly the place the model says, and only once.
        let mut claimed = BTreeSet::new();
        for party in &model.waiting {
            for player in &party.players {
                assert!(claimed.insert(player.clone()), "{player} is used twice");
                let expected = PlayerPlace::Queued {
                    group: party.id.clone(),
                    since_ms: party.since,
                };
                assert_eq!(engine.player(player), expected);
            }
        }
        for (number, game) in &model.games {
            for player in game.players() {
                assert!(claimed.insert(player.clone()), "{player} is used twice");
                let expected = PlayerPlace::InMatch(engine.reference(*number));
                assert_eq!(engine.player(&player), expected);
            }
        }
        for i in 0..self.people {
            let player = format!("p{i:03}");
            if !claimed.contains(&player) {
                assert_eq!(engine.player(&player), PlayerPlace::Absent);
            }
            let standing = engine.standing(&player).unwrap();
            assert_eq!(
                standing.points,
                model.points.get(&player).copied().unwrap_or(0)
            );
            let until = model.blocked.get(&player).copied();
            assert_eq!(standing.blocked_until_ms, until.filter(|t| *t > model.now));
        }

        // The queue and the matches hold nothing else.
        assert_eq!(engine.queue().count(), model.waiting.len());
        let in_queue: usize = engine.queue().map(|e| e.group.members().len()).sum();
        let in_games: usize = engine.live_matches().map(|m| m.found.players).sum();
        assert_eq!(in_queue + in_games, claimed.len());
        let live: Vec<(u64, MatchState)> = engine
            .live_matches()
            .map(|m| (m.reference.number, m.state))
            .collect();
        let expected: Vec<(u64, MatchState)> = model
            .games
            .iter()
            .map(|(number, game)| {
                let state = match game.phase {
                    Phase::Asking(until_ms) => MatchState::ReadyCheck { until_ms },
                    Phase::Agreed(until_ms) => MatchState::Ready { until_ms },
                    Phase::Playing => MatchState::Active,
                };
                (*number, state)
            })
            .collect();
        assert_eq!(live, expected);
        let next = model.games.values().filter_map(|g| match g.phase {
            Phase::Asking(until) | Phase::Agreed(until) => Some(until),
            Phase::Playing => None,
        });
        assert_eq!(engine.next_deadline_ms(), next.min());

        // One holder for each place.
        for i in 0..6 {
            let place = Place::new("server-1", "arena-1", &format!("slot-{i}"));
            let holder = model.places.get(&place).map(|n| engine.reference(*n));
            assert_eq!(engine.place_holder(&place), holder);
        }

        // Limits, and events without gaps.
        let total: usize = model.ends.values().sum();
        assert_eq!(engine.ended_matches().count(), total.min(MAX_ENDED));
        assert!(engine.events().count() <= MAX_EVENTS);
        assert_eq!(engine.lost_events(), 0);
        for event in engine.events() {
            assert_eq!(event.number, self.last_event + 1);
            assert_eq!(event.at_ms, model.now);
            self.last_event = event.number;
            if let EventKind::MatchEnded { reason, .. } = event.kind {
                let why = match reason {
                    EndReason::ReadyCheckFailed => "failed check",
                    EndReason::StartTimedOut => "not started",
                    EndReason::Cancelled => "cancelled",
                    EndReason::Settled => "settled",
                };
                *self.seen_ends.entry(why).or_default() += 1;
            }
        }
        assert_eq!(self.seen_ends, self.model.ends);
        self.engine.mark_read(self.last_event).unwrap();
    }
}

#[test]
fn random_calls_agree_with_the_model() {
    for seed in 1..=12 {
        let mut world = World::new(seed * 7919, 60);
        for _ in 0..4_000 {
            match world.rng.below(100) {
                0..=14 => world.join(),
                15 => world.leave(),
                16 => world.pardon(),
                17..=24 => world.form(),
                25..=74 => world.answer(),
                75..=80 => world.start(),
                81..=82 => world.leave_early(),
                83..=86 => world.report(),
                87 => world.cancel(),
                88..=92 => world.clear(),
                _ => world.wait(4_000),
            }
            world.check();
        }
        assert!(world.refusals > 100, "{}", world.refusals);
        for why in ["failed check", "cancelled", "settled", "not started"] {
            assert!(world.model.ends.contains_key(why), "seed {seed}: no {why}");
        }
    }
}

/// An evening on a server with six places: people come for two hours, most of
/// them answer and play, some do not.
#[test]
fn a_whole_evening() {
    let mut world = World::new(20_260_101, 160);
    let mut played: BTreeMap<String, usize> = BTreeMap::new();
    let mut sizes = BTreeSet::new();
    let mut ends_at: BTreeMap<u64, u64> = BTreeMap::new();
    while world.model.now < 7_200_000 {
        world.wait(4_000);
        world.check();
        for _ in 0..world.rng.below(6) {
            world.join();
            world.check();
        }
        if world.rng.chance(3) {
            world.leave();
            world.check();
        }
        world.form();
        world.check();
        for _ in 0..world.rng.below(50) {
            world.answer();
            world.check();
        }
        for (number, phase) in world
            .model
            .games
            .iter()
            .map(|(n, g)| (*n, g.phase))
            .collect::<Vec<_>>()
        {
            // One start in twenty never comes; the others are a little late.
            if matches!(phase, Phase::Agreed(_)) && number % 20 != 0 && world.rng.chance(40) {
                let reference = world.reference(number);
                let capability = world.call(true, |e| e.start(&reference)).unwrap();
                world.capabilities.insert(number, capability);
                let game = world.model.games.get_mut(&number).unwrap();
                game.phase = Phase::Playing;
                *played.entry(game.format.clone()).or_default() += 1;
                sizes.insert((game.format.clone(), game.players().len()));
                let length = 60_000 + world.rng.below(240_000);
                ends_at.insert(number, world.model.now + length);
                world.check();
            }
        }
        if world.rng.chance(4) {
            world.leave_early();
            world.check();
        }
        if world.rng.chance(1) {
            world.cancel();
            world.check();
        }
        let over: Vec<u64> = ends_at
            .iter()
            .filter(|(_, at)| **at <= world.model.now)
            .map(|(n, _)| *n)
            .collect();
        for number in over {
            ends_at.remove(&number);
            let live = world.model.games.contains_key(&number);
            let capability = world.capabilities.remove(&number).unwrap();
            let sides = world
                .engine
                .match_record(&world.reference(number))
                .map_or(2, |r| r.found.sides.len());
            let winner = world.rng.below(sides as u64) as usize;
            let ranking = Ranking::winner(winner, sides).unwrap();
            world.call(live, |e| e.report_result(&capability, &ranking));
            if live {
                world
                    .model
                    .results
                    .insert(number, ranking.places().to_vec());
                world.model.played(number, "settled");
                // The report arrives twice, and then somebody disagrees.
                world.check();
                let again = world.call(true, |e| e.report_result(&capability, &ranking));
                assert_eq!(again, Some(ReportStatus::AlreadyRecorded));
                let other = Ranking::draw(sides).unwrap();
                world.call(false, |e| e.report_result(&capability, &other));
            }
            world.capabilities.insert(number, capability);
            world.check();
        }
        world.clear();
        world.check();
    }
    for (name, ..) in FORMATS {
        assert!(
            played.contains_key(name),
            "no {name} was played: {played:?}"
        );
    }
    let hockey: BTreeSet<usize> = sizes
        .iter()
        .filter(|(f, _)| f == "hockey")
        .map(|(_, n)| *n)
        .collect();
    assert!(hockey.iter().any(|n| *n < 12), "hockey started smaller");
    for why in ["failed check", "cancelled", "settled", "not started"] {
        assert!(world.model.ends.contains_key(why), "{:?}", world.model.ends);
    }
    println!("{played:?} {:?} {}", world.model.ends, world.refusals);
}

/// The same handful of players for a very long time.
#[test]
fn a_long_run_does_not_grow() {
    let mut world = World::new(5, 24);
    let mut largest = 0;
    for round in 0..3_000 {
        world.wait(9_000);
        world.leave();
        world.leave();
        world.pardon();
        for _ in 0..4 {
            world.join();
        }
        world.form();
        for _ in 0..20 {
            world.answer();
            world.start();
        }
        world.report();
        world.report();
        world.clear();
        world.clear();
        world.check();
        world.engine.remove_settled_standings();
        world
            .capabilities
            .retain(|n, _| *n + 30 > world.model.formed);
        let size = format!("{:?}", world.engine).len();
        if round < 1_000 {
            largest = largest.max(size);
        } else {
            assert!(
                size <= largest * 3 / 2,
                "{size} after {round}, was {largest}"
            );
        }
    }
    assert!(world.model.formed > 800, "{}", world.model.formed);
    assert_eq!(world.engine.ended_matches().count(), MAX_ENDED);
}
