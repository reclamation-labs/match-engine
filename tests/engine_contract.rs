//! Requirements E1 to E14, one by one, with what must work and what must not.
use match_engine::conduct::{
    ConductPolicy, PenaltyStep, ReadyAnswer, Recovery, RenegKind, Standing, Weights,
};
use match_engine::engine::{
    AfterMatch, EndReason, Engine, EngineError, EngineOptions, EventKind, FormatSettings,
    HostCapability, JoinRequest, MatchRef, MatchState, Place, PlayerPlace, RatingPolicy,
    ReportStatus, Room,
};
use match_engine::format::{Format, SideSize};
use match_engine::formation::{
    Decision, Entry, FormationError, Group, HoldPolicy, LookAhead, MAX_FORMATS, MAX_GROUPS, Player,
};
use match_engine::ratings::{Ranking, RatingModelFailure};

use ReadyAnswer::{Accepted, Declined, Disconnected, NoAnswer};

fn duel() -> FormatSettings {
    FormatSettings::new(Format::equal_sides("duel", 2, 1, 1).unwrap())
        .with_ready_ms(10_000)
        .with_start_ms(20_000)
}

fn pairs() -> FormatSettings {
    FormatSettings::new(Format::equal_sides("pairs", 2, 2, 2).unwrap())
        .with_ready_ms(10_000)
        .with_start_ms(20_000)
}

/// One point for a decline, two for no answer, three for leaving. Two points
/// or more block for a minute.
fn strict() -> EngineOptions {
    EngineOptions {
        conduct: ConductPolicy::new(
            Weights {
                declined: 1,
                no_answer: 2,
                left_early: 3,
            },
            &[PenaltyStep {
                from_points: 2,
                wait_ms: 60_000,
            }],
        )
        .unwrap()
        .with_clean_match_credit(1),
        ..EngineOptions::default()
    }
}

fn engine(formats: &[FormatSettings]) -> Engine {
    engine_with(strict(), formats)
}

fn engine_with(options: EngineOptions, formats: &[FormatSettings]) -> Engine {
    let mut engine = Engine::new("run-1", options).unwrap();
    for settings in formats {
        engine.register(settings.clone()).unwrap();
    }
    engine
}

fn solo(engine: &mut Engine, player: &str, formats: &[&str]) {
    engine
        .join(JoinRequest::solo(player, 1000, formats))
        .unwrap();
}

fn group(id: &str, players: &[&str], formats: &[&str]) -> JoinRequest {
    let players = players.iter().map(|p| Player::new(p, 1000)).collect();
    JoinRequest::group(id, players, formats)
}

fn form(engine: &mut Engine) -> MatchRef {
    let round = engine.form_matches(Room::Matches(1), &[]).unwrap();
    assert_eq!(round.formed.len(), 1);
    round.formed[0].clone()
}

fn members(engine: &Engine, reference: &MatchRef) -> Vec<String> {
    let found = &engine.match_record(reference).unwrap().found;
    found.player_ids().map(str::to_string).collect()
}

fn accept_all(engine: &mut Engine, reference: &MatchRef) {
    for player in members(engine, reference) {
        engine.answer(reference, &player, Accepted).unwrap();
    }
}

/// A duel between pilot-a and pilot-b that is being played.
fn active_duel(engine: &mut Engine) -> (MatchRef, HostCapability) {
    solo(engine, "pilot-a", &["duel"]);
    solo(engine, "pilot-b", &["duel"]);
    let reference = form(engine);
    accept_all(engine, &reference);
    let capability = engine.start(&reference).unwrap();
    (reference, capability)
}

/// The call must fail in this way and leave every private field as it was.
fn refused<T: std::fmt::Debug>(
    engine: &mut Engine,
    call: impl FnOnce(&mut Engine) -> Result<T, EngineError>,
) -> EngineError {
    let before = format!("{engine:?}");
    let error = call(engine).unwrap_err();
    assert_eq!(before, format!("{engine:?}"), "{error:?} changed something");
    assert!(!error.to_string().is_empty());
    error
}

/// The call must work and leave every private field as it was.
fn no_change<T>(engine: &mut Engine, call: impl FnOnce(&mut Engine) -> T) -> T {
    let before = format!("{engine:?}");
    let answer = call(engine);
    assert_eq!(before, format!("{engine:?}"));
    answer
}

fn kinds(engine: &Engine) -> Vec<EventKind> {
    engine.events().map(|e| e.kind.clone()).collect()
}

fn read_all(engine: &mut Engine) {
    let newest = engine.events().last().map_or(0, |e| e.number);
    engine.mark_read(newest).unwrap();
}

fn state(engine: &Engine, reference: &MatchRef) -> MatchState {
    engine.match_record(reference).unwrap().state
}

fn ended(at_ms: u64, reason: EndReason) -> MatchState {
    MatchState::Ended { at_ms, reason }
}

fn queued_since(engine: &Engine, player: &str) -> Option<u64> {
    match engine.player(player) {
        PlayerPlace::Queued { since_ms, .. } => Some(since_ms),
        _ => None,
    }
}

// --- E1: formats and settings ---

#[test]
fn e1_settings_are_checked_and_cannot_be_replaced() {
    let mut e = engine(&[duel()]);
    assert_eq!(
        refused(&mut e, |e| e.register(duel().with_ready_ms(5))),
        EngineError::Formation(FormationError::DuplicateFormat("duel".into()))
    );
    for bad in [pairs().with_ready_ms(0), pairs().with_start_ms(0)] {
        assert_eq!(
            refused(&mut e, |e| e.register(bad)),
            EngineError::ZeroTimeLimit
        );
    }
    let custom = pairs().with_rating(RatingPolicy::Custom { version: 7 });
    assert_eq!(
        refused(&mut e, |e| e.register(custom)),
        EngineError::UnknownRatingModel { version: 7 }
    );
    assert_eq!(e.formats().collect::<Vec<_>>(), [&duel()]);
}

#[test]
fn e1_there_is_room_for_sixteen_formats() {
    let mut e = engine(&[]);
    for i in 0..MAX_FORMATS {
        let format = Format::equal_sides(&format!("f{i}"), 2, 1, 1).unwrap();
        e.register(FormatSettings::new(format)).unwrap();
    }
    assert_eq!(
        refused(&mut e, |e| e.register(duel())),
        EngineError::Formation(FormationError::FormatCount { formats: 17 })
    );
}

#[test]
fn e1_a_match_keeps_the_settings_it_was_formed_with() {
    let mut e = engine(&[duel()]);
    solo(&mut e, "pilot-a", &["duel"]);
    solo(&mut e, "pilot-b", &["duel"]);
    let reference = form(&mut e);
    e.register(pairs().with_ready_ms(1)).unwrap();
    assert_eq!(e.match_record(&reference).unwrap().settings, duel());
    assert_eq!(
        state(&e, &reference),
        MatchState::ReadyCheck { until_ms: 10_000 }
    );
}

#[test]
fn e1_a_new_format_does_not_disturb_a_running_hold() {
    let mut e = holding();
    let round = e
        .form_matches(Room::Matches(1), &two_more_at(2_000))
        .unwrap();
    assert!(round.formed.is_empty());
    assert!(matches!(round.remaining[0].decision, Decision::Hold { .. }));
    // Sorts before "squad", so the running clock has to move with its format.
    e.register(duel()).unwrap();
    e.advance_to(4_999).unwrap();
    let round = e
        .form_matches(Room::Matches(1), &two_more_at(5_000))
        .unwrap();
    assert!(round.formed.is_empty());
    e.advance_to(5_000).unwrap();
    let round = e
        .form_matches(Room::Matches(1), &two_more_at(5_001))
        .unwrap();
    assert_eq!(round.formed.len(), 1, "the hold started at 0 and is over");
}

// --- E2: one place for each player ---

#[test]
fn e2_a_player_is_absent_queued_or_in_a_match() {
    let mut e = engine(&[duel()]);
    assert_eq!(e.player("pilot-a"), PlayerPlace::Absent);
    solo(&mut e, "pilot-a", &["duel"]);
    let queued = PlayerPlace::Queued {
        group: "pilot-a".into(),
        since_ms: 0,
    };
    assert_eq!(e.player("pilot-a"), queued);
    solo(&mut e, "pilot-b", &["duel"]);
    let reference = form(&mut e);
    assert_eq!(e.player("pilot-a"), PlayerPlace::InMatch(reference.clone()));
    assert_eq!(e.queue().count(), 0);
    accept_all(&mut e, &reference);
    let capability = e.start(&reference).unwrap();
    assert_eq!(e.player("pilot-a"), PlayerPlace::InMatch(reference));
    e.report_result(&capability, &Ranking::draw(2).unwrap())
        .unwrap();
    assert_eq!(e.player("pilot-a"), PlayerPlace::Absent);
}

#[test]
fn e2_nobody_can_join_twice_alone_or_in_a_group() {
    let mut e = engine(&[duel(), pairs()]);
    solo(&mut e, "pilot-a", &["duel"]);
    let already = EngineError::AlreadyQueued {
        player: "pilot-a".into(),
    };
    for request in [
        JoinRequest::solo("pilot-a", 1000, &["duel"]),
        JoinRequest::solo("pilot-a", 1000, &["pairs"]),
        group("wing", &["pilot-b", "pilot-a"], &["pairs"]),
    ] {
        assert_eq!(refused(&mut e, |e| e.join(request)), already);
    }
    solo(&mut e, "pilot-b", &["duel"]);
    let reference = form(&mut e);
    let request = group("wing", &["pilot-c", "pilot-b"], &["pairs"]);
    assert_eq!(
        refused(&mut e, |e| e.join(request)),
        EngineError::InMatch {
            player: "pilot-b".into(),
            reference,
        }
    );
}

#[test]
fn e2_group_ids_are_unique_while_in_use() {
    let mut e = engine(&[pairs()]);
    e.join(group("wing", &["pilot-a", "pilot-b"], &["pairs"]))
        .unwrap();
    let again = || group("wing", &["pilot-c", "pilot-d"], &["pairs"]);
    let duplicate = EngineError::DuplicateGroup {
        group: "wing".into(),
    };
    assert_eq!(refused(&mut e, |e| e.join(again())), duplicate);
    e.join(group("crew", &["pilot-c", "pilot-d"], &["pairs"]))
        .unwrap();
    let reference = form(&mut e);
    let third = group("wing", &["pilot-e", "pilot-f"], &["pairs"]);
    assert_eq!(refused(&mut e, |e| e.join(third)), duplicate);
    e.answer(&reference, "pilot-a", Declined).unwrap();
    e.join(group("wing", &["pilot-e", "pilot-f"], &["pairs"]))
        .unwrap();
}

#[test]
fn e2_joining_checks_everything_first() {
    let mut e = engine(&[duel(), pairs()]);
    let long = "x".repeat(65);
    for id in ["", "a\nb", long.as_str()] {
        let request = JoinRequest::solo(id, 1000, &["duel"]);
        assert_eq!(refused(&mut e, |e| e.join(request)), EngineError::InvalidId);
    }
    let request = JoinRequest::solo("pilot-a", 1000, &["duel", "none"]);
    assert_eq!(
        refused(&mut e, |e| e.join(request)),
        EngineError::Formation(FormationError::UnknownFormat {
            group: "pilot-a".into(),
            format: "none".into(),
        })
    );
    let request = JoinRequest::solo("pilot-a", 1000, &[]);
    assert_eq!(
        refused(&mut e, |e| e.join(request)),
        EngineError::Formation(FormationError::NoFormat("pilot-a".into()))
    );
    let request = JoinRequest::solo("pilot-a", 1000, &["duel"]).with_waiting_since(1);
    assert_eq!(
        refused(&mut e, |e| e.join(request)),
        EngineError::WaitingSinceFuture
    );
    let request = group("wing", &["pilot-a", "pilot-b"], &["duel"]);
    assert_eq!(
        refused(&mut e, |e| e.join(request)),
        EngineError::GroupTooLarge { players: 2 }
    );
    let request = group("wing", &["pilot-a", "pilot-a"], &["pairs"]);
    refused(&mut e, |e| e.join(request));
    let request = group("wing", &[], &["pairs"]);
    refused(&mut e, |e| e.join(request));
    // Fits one of its formats, and is not asked twice for the same one.
    e.join(group(
        "wing",
        &["pilot-a", "pilot-b"],
        &["pairs", "duel", "pairs"],
    ))
    .unwrap();
    assert_eq!(e.queue().next().unwrap().formats, ["duel", "pairs"]);
}

#[test]
fn e2_the_engine_holds_a_limited_number_of_groups() {
    let mut e = engine(&[duel()]);
    for i in 0..MAX_GROUPS {
        solo(&mut e, &format!("p{i}"), &["duel"]);
    }
    let one_more = || JoinRequest::solo("late", 1000, &["duel"]);
    assert_eq!(refused(&mut e, |e| e.join(one_more())), EngineError::Full);
    // Players in a match may come back, so their room is not given away.
    form(&mut e);
    assert_eq!(refused(&mut e, |e| e.join(one_more())), EngineError::Full);
    e.leave_queue("p9").unwrap();
    e.join(one_more()).unwrap();
}

#[test]
fn e2_leaving_the_queue_takes_the_whole_group() {
    let mut e = engine(&[pairs()]);
    e.join(group("wing", &["pilot-a", "pilot-b"], &["pairs"]))
        .unwrap();
    solo(&mut e, "pilot-c", &["pairs"]);
    read_all(&mut e);
    let entry = e.leave_queue("pilot-b").unwrap();
    assert_eq!(entry.group.id(), "wing");
    assert_eq!(e.player("pilot-a"), PlayerPlace::Absent);
    assert_eq!(e.player("pilot-b"), PlayerPlace::Absent);
    assert_eq!(queued_since(&e, "pilot-c"), Some(0));
    assert_eq!(
        kinds(&e),
        [EventKind::LeftQueue {
            group: "wing".into(),
            player: "pilot-b".into(),
        }]
    );
    assert_eq!(
        refused(&mut e, |e| e.leave_queue("pilot-b")),
        EngineError::NotQueued {
            player: "pilot-b".into()
        }
    );
    assert_eq!(
        refused(&mut e, |e| e.leave_queue("")),
        EngineError::InvalidId
    );
}

#[test]
fn e2_a_player_in_a_match_cannot_leave_through_the_queue() {
    let mut e = engine(&[duel()]);
    let (reference, _capability) = active_duel(&mut e);
    let in_match = EngineError::InMatch {
        player: "pilot-a".into(),
        reference,
    };
    assert_eq!(refused(&mut e, |e| e.leave_queue("pilot-a")), in_match);
    assert_eq!(refused(&mut e, |e| e.update_rating("pilot-a", 5)), in_match);
}

#[test]
fn e2_a_new_rating_keeps_the_waiting_time() {
    let mut e = engine(&[duel()]);
    solo(&mut e, "pilot-a", &["duel"]);
    e.advance_to(500).unwrap();
    assert_eq!(e.update_rating("pilot-a", 1200), Ok(true));
    assert_eq!(queued_since(&e, "pilot-a"), Some(0));
    assert_eq!(
        no_change(&mut e, |e| e.update_rating("pilot-a", 1200)),
        Ok(false)
    );
    solo(&mut e, "pilot-b", &["duel"]);
    let reference = form(&mut e);
    let found = &e.match_record(&reference).unwrap().found;
    assert_eq!(found.rating_spread, 200);
}

// --- E3: blocked players ---

#[test]
fn e3_a_blocked_player_cannot_queue_until_the_penalty_ends() {
    let mut e = engine(&[duel(), pairs()]);
    solo(&mut e, "pilot-a", &["duel"]);
    solo(&mut e, "pilot-b", &["duel"]);
    form(&mut e);
    e.advance_to(10_000).unwrap();
    // Both let the check run out: two points each, blocked for a minute.
    for (at, until) in [(10_000, 70_000), (69_999, 70_000)] {
        e.advance_to(at).unwrap();
        assert_eq!(
            refused(&mut e, |e| e.join(JoinRequest::solo(
                "pilot-a",
                1000,
                &["duel"]
            ))),
            EngineError::Blocked {
                players: vec![("pilot-a".into(), until)]
            }
        );
        let request = group("wing", &["pilot-b", "pilot-a"], &["pairs"]);
        assert_eq!(
            refused(&mut e, |e| e.join(request)),
            EngineError::Blocked {
                players: vec![("pilot-b".into(), until), ("pilot-a".into(), until)]
            }
        );
        let request = group("wing", &["pilot-c", "pilot-a"], &["pairs"]);
        assert_eq!(
            refused(&mut e, |e| e.join(request)),
            EngineError::Blocked {
                players: vec![("pilot-a".into(), until)]
            }
        );
    }
    e.advance_to(70_000).unwrap();
    solo(&mut e, "pilot-a", &["duel"]);
}

#[test]
fn e3_a_pardon_lifts_a_block() {
    let mut e = engine(&[duel()]);
    solo(&mut e, "pilot-a", &["duel"]);
    solo(&mut e, "pilot-b", &["duel"]);
    let reference = form(&mut e);
    e.answer(&reference, "pilot-a", NoAnswer).unwrap();
    assert!(!e.standing("pilot-a").unwrap().may_queue());
    assert_eq!(e.pardon("pilot-a"), Ok(true));
    assert_eq!(no_change(&mut e, |e| e.pardon("pilot-a")), Ok(false));
    assert_eq!(refused(&mut e, |e| e.pardon("")), EngineError::InvalidId);
    assert_eq!(e.standing("pilot-a"), Ok(Standing::default()));
    solo(&mut e, "pilot-a", &["duel"]);
}

// --- E4: forming and places ---

#[test]
fn e4_only_as_many_matches_as_there_is_room() {
    let mut e = engine(&[duel()]);
    for i in 0..7 {
        e.advance_to(i).unwrap();
        solo(&mut e, &format!("p{i}"), &["duel"]);
    }
    let round = e.form_matches(Room::Matches(0), &[]).unwrap();
    assert!(round.formed.is_empty());
    assert!(matches!(
        round.remaining[0].decision,
        Decision::Start { .. }
    ));
    let round = e.form_matches(Room::Matches(2), &[]).unwrap();
    assert_eq!(round.formed.len(), 2);
    assert!(matches!(
        round.remaining[0].decision,
        Decision::Start { .. }
    ));
    let round = e.form_matches(Room::Matches(9), &[]).unwrap();
    assert_eq!(round.formed.len(), 1);
    assert!(matches!(
        round.remaining[0].decision,
        Decision::NoMatch { .. }
    ));
    let numbers: Vec<u64> = e.live_matches().map(|m| m.reference.number).collect();
    assert_eq!(numbers, [1, 2, 3]);
    let mut everyone: Vec<String> = e
        .live_matches()
        .flat_map(|m| m.found.player_ids().map(str::to_string))
        .collect();
    everyone.sort();
    everyone.dedup();
    assert_eq!(everyone.len(), 6);
    assert_eq!(e.queue().count(), 1);
}

#[test]
fn e4_planning_ends_when_the_room_is_used() {
    let names: Vec<String> = (0..MAX_FORMATS).map(|i| format!("duel-{i}")).collect();
    let formats: Vec<FormatSettings> = names
        .iter()
        .map(|name| FormatSettings::new(Format::equal_sides(name, 2, 1, 1).unwrap()))
        .collect();
    let wanted: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut e = engine(&formats);
    for i in 0..100 {
        solo(&mut e, &format!("p{i}"), &wanted);
    }
    // One whole plan says what every format could start.
    let whole = e.form_matches(Room::Matches(0), &[]).unwrap();
    let starts = |decision: &Decision| matches!(decision, Decision::Start { .. });
    assert!(whole.remaining.iter().all(|d| starts(&d.decision)));
    // A match needs one search for each format, and then the whole plan for
    // what remains.
    let one = e.form_matches(Room::Matches(1), &[]).unwrap();
    assert_eq!(one.formed.len(), 1);
    assert!(one.remaining.iter().all(|d| starts(&d.decision)));
    assert!(one.work.searches <= MAX_FORMATS as u32 + whole.work.searches);
}

#[test]
fn e4_the_preferred_match_gets_the_only_room() {
    let mut e = engine(&[duel(), pairs()]);
    for i in 0..2 {
        solo(&mut e, &format!("d{i}"), &["duel"]);
    }
    for i in 0..4 {
        solo(&mut e, &format!("q{i}"), &["pairs"]);
    }
    let reference = form(&mut e);
    let record = e.match_record(&reference).unwrap();
    assert_eq!(record.found.format, "pairs", "more players come first");
}

#[test]
fn e4_no_match_and_no_place_without_enough_players() {
    let mut e = engine(&[pairs()]);
    let place = Place::new("server-1", "arena-1", "slot-1");
    for i in 0..3 {
        solo(&mut e, &format!("p{i}"), &["pairs"]);
    }
    read_all(&mut e);
    let places = [place.clone()];
    let round = e.form_matches(Room::Places(&places), &[]).unwrap();
    assert!(round.formed.is_empty());
    assert_eq!(e.place_holder(&place), None);
    assert_eq!(e.queue().count(), 3);
    assert_eq!(e.events().count(), 0);
}

#[test]
fn e4_an_engine_without_formats_forms_nothing() {
    let mut e = engine(&[]);
    let round = e.form_matches(Room::Matches(3), &[]).unwrap();
    assert!(round.formed.is_empty() && round.remaining.is_empty());
}

#[test]
fn e4_a_place_belongs_to_one_match_until_it_is_cleared() {
    let mut e = engine(&[duel(), pairs()]);
    for i in 0..4 {
        solo(&mut e, &format!("p{i}"), &["duel"]);
    }
    let one = Place::new("server-1", "arena-1", "slot-1");
    let two = Place::new("server-1", "arena-1", "slot-2");
    let round = e
        .form_matches(Room::Places(std::slice::from_ref(&one)), &[])
        .unwrap();
    let first = round.formed[0].clone();
    assert_eq!(e.place_holder(&one), Some(first.clone()));
    assert_eq!(e.match_record(&first).unwrap().place.as_ref(), Some(&one));
    let taken = EngineError::PlaceTaken {
        place: one.clone(),
        reference: first.clone(),
    };
    let offer = [two.clone(), one.clone()];
    assert_eq!(
        refused(&mut e, |e| e.form_matches(Room::Places(&offer), &[])),
        taken
    );
    assert_eq!(
        refused(&mut e, |e| e.confirm_clear(&first)),
        EngineError::MatchNotEnded
    );
    e.cancel(&first).unwrap();
    assert_eq!(
        refused(&mut e, |e| e.form_matches(Room::Places(&offer), &[])),
        taken
    );
    read_all(&mut e);
    assert_eq!(e.confirm_clear(&first), Ok(true));
    assert_eq!(
        kinds(&e),
        [EventKind::PlaceCleared {
            number: 1,
            place: one.clone()
        }]
    );
    let round = e.form_matches(Room::Places(&offer), &[]).unwrap();
    assert_eq!(round.formed.len(), 2);
    assert_eq!(e.place_holder(&two), Some(round.formed[0].clone()));
    assert_eq!(e.place_holder(&one), Some(round.formed[1].clone()));
    // The late second confirmation is for a match that no longer has it.
    assert_eq!(no_change(&mut e, |e| e.confirm_clear(&first)), Ok(false));
    assert_eq!(e.place_holder(&one), Some(round.formed[1].clone()));
}

#[test]
fn e4_offered_places_are_checked_before_anything_happens() {
    let mut e = engine(&[duel()]);
    solo(&mut e, "pilot-a", &["duel"]);
    solo(&mut e, "pilot-b", &["duel"]);
    let good = Place::new("server-1", "arena-1", "slot-1");
    for bad in [
        Place::new("", "arena-1", "slot-1"),
        Place::new("server-1", "a\tb", "slot-1"),
        Place::new("server-1", "arena-1", &"x".repeat(65)),
    ] {
        let offer = [good.clone(), bad];
        assert_eq!(
            refused(&mut e, |e| e.form_matches(Room::Places(&offer), &[])),
            EngineError::InvalidId
        );
    }
    let twice = [good.clone(), good.clone()];
    assert_eq!(
        refused(&mut e, |e| e.form_matches(Room::Places(&twice), &[])),
        EngineError::DuplicatePlace { place: good }
    );
}

#[test]
fn e4_a_place_differs_by_any_of_its_parts() {
    let mut e = engine(&[duel()]);
    for i in 0..8 {
        solo(&mut e, &format!("p{i}"), &["duel"]);
    }
    let places = [
        Place::new("s1", "a1", "x1"),
        Place::new("s2", "a1", "x1"),
        Place::new("s1", "a2", "x1"),
        Place::new("s1", "a1", "x2"),
    ];
    let round = e.form_matches(Room::Places(&places), &[]).unwrap();
    assert_eq!(round.formed.len(), 4);
    for (place, reference) in places.iter().zip(&round.formed) {
        assert_eq!(e.place_holder(place).as_ref(), Some(reference));
    }
}

#[test]
fn e4_a_match_without_a_place_has_nothing_to_clear() {
    let mut e = engine(&[duel()]);
    let (reference, _capability) = active_duel(&mut e);
    assert_eq!(
        refused(&mut e, |e| e.confirm_clear(&reference)),
        EngineError::MatchNotEnded
    );
    e.cancel(&reference).unwrap();
    assert_eq!(
        refused(&mut e, |e| e.confirm_clear(&reference)),
        EngineError::NoPlace
    );
}

#[test]
fn e4_bad_expected_groups_change_nothing() {
    let mut e = engine(&[duel()]);
    solo(&mut e, "pilot-a", &["duel"]);
    solo(&mut e, "pilot-b", &["duel"]);
    let coming = |id: &str, format: &str| Entry::new(Group::solo(id, 1000, 5).unwrap(), &[format]);
    for bad in [
        vec![coming("pilot-c", "none")],
        vec![coming("pilot-c", "duel"), coming("pilot-c", "duel")],
    ] {
        let error = refused(&mut e, |e| e.form_matches(Room::Matches(1), &bad));
        assert!(matches!(error, EngineError::Formation(_)));
    }
}

/// Matches of two to four players, held up to five seconds for a fuller one.
fn holding() -> Engine {
    let mut options = strict();
    options.look_ahead = LookAhead {
        hold: Some(HoldPolicy {
            max_hold_ms: 5_000,
            min_balance_gain: 0,
        }),
        keep: None,
    };
    let flexible = Format::equal_sides("squad", 2, 1, 2).unwrap();
    let mut e = engine_with(options, &[FormatSettings::new(flexible)]);
    solo(&mut e, "pilot-a", &["squad"]);
    solo(&mut e, "pilot-b", &["squad"]);
    e
}

fn two_more_at(at: u64) -> [Entry; 2] {
    ["pilot-c", "pilot-d"].map(|p| Entry::new(Group::solo(p, 1000, at).unwrap(), &["squad"]))
}

#[test]
fn e4_waiting_for_room_does_not_begin_a_new_hold() {
    let mut e = holding();
    let round = e
        .form_matches(Room::Matches(1), &two_more_at(4_000))
        .unwrap();
    assert!(round.formed.is_empty());
    // One player is replaced; the hold still counts from the beginning.
    e.advance_to(4_500).unwrap();
    e.leave_queue("pilot-b").unwrap();
    solo(&mut e, "pilot-e", &["squad"]);
    e.advance_to(5_000).unwrap();
    for _ in 0..3 {
        let round = e
            .form_matches(Room::Matches(0), &two_more_at(6_000))
            .unwrap();
        assert!(matches!(
            round.remaining[0].decision,
            Decision::Start { .. }
        ));
    }
    e.advance_to(5_001).unwrap();
    let round = e
        .form_matches(Room::Matches(1), &two_more_at(6_000))
        .unwrap();
    assert_eq!(round.formed.len(), 1);
}

#[test]
fn e4_a_match_is_not_held_for_players_who_will_be_blocked() {
    let mut e = holding();
    e.leave_queue("pilot-a").unwrap();
    e.leave_queue("pilot-b").unwrap();
    for player in ["pilot-c", "pilot-d"] {
        solo(&mut e, player, &["squad"]);
    }
    let reference = form(&mut e);
    e.answer(&reference, "pilot-c", NoAnswer).unwrap();
    e.leave_queue("pilot-d").unwrap();
    solo(&mut e, "pilot-a", &["squad"]);
    solo(&mut e, "pilot-b", &["squad"]);
    let four = [
        two_more_at(4_000)[0].clone(),
        Entry::new(Group::solo("pilot-e", 1000, 4_000).unwrap(), &["squad"]),
    ];
    let round = e.form_matches(Room::Matches(1), &four).unwrap();
    assert_eq!(round.formed.len(), 1, "pilot-c is blocked until 60 s");
}

// --- E5: the ready check ---

#[test]
fn e5_everyone_must_accept() {
    let mut e = engine(&[pairs()]);
    for i in 0..4 {
        solo(&mut e, &format!("p{i}"), &["pairs"]);
    }
    let reference = form(&mut e);
    let checking = MatchState::ReadyCheck { until_ms: 10_000 };
    e.advance_to(100).unwrap();
    for player in ["p0", "p1", "p2"] {
        assert_eq!(e.answer(&reference, player, Accepted), Ok(checking));
        assert_eq!(
            refused(&mut e, |e| e.start(&reference)),
            EngineError::WrongState { state: checking }
        );
    }
    assert_eq!(
        no_change(&mut e, |e| e.answer(&reference, "p0", Accepted)),
        Ok(checking)
    );
    assert_eq!(
        refused(&mut e, |e| e.answer(&reference, "stranger", Accepted)),
        EngineError::NotInMatch {
            player: "stranger".into()
        }
    );
    assert_eq!(
        refused(&mut e, |e| e.answer(
            &reference,
            "p3",
            ReadyAnswer::Undecided
        )),
        EngineError::NotAnAnswer
    );
    // The time to start counts from the last acceptance.
    e.advance_to(9_999).unwrap();
    let ready = MatchState::Ready { until_ms: 29_999 };
    assert_eq!(e.answer(&reference, "p3", Accepted), Ok(ready));
    assert_eq!(
        no_change(&mut e, |e| e.answer(&reference, "p3", Accepted)),
        Ok(ready)
    );
}

#[test]
fn e5_the_deadline_itself_is_too_late() {
    let mut e = engine(&[duel()]);
    solo(&mut e, "pilot-a", &["duel"]);
    solo(&mut e, "pilot-b", &["duel"]);
    let reference = form(&mut e);
    assert_eq!(e.next_deadline_ms(), Some(10_000));
    e.answer(&reference, "pilot-a", Accepted).unwrap();
    e.advance_to(10_000).unwrap();
    let over = ended(10_000, EndReason::ReadyCheckFailed);
    assert_eq!(state(&e, &reference), over);
    assert_eq!(e.next_deadline_ms(), None);
    assert_eq!(
        refused(&mut e, |e| e.answer(&reference, "pilot-b", Accepted)),
        EngineError::WrongState { state: over }
    );
    assert_eq!(queued_since(&e, "pilot-a"), Some(0));
    assert_eq!(e.player("pilot-b"), PlayerPlace::Absent);
    assert_eq!(e.standing("pilot-a").unwrap().points, 0);
    assert_eq!(e.standing("pilot-b").unwrap().points, 2);
}

#[test]
fn e5_a_decline_ends_the_check_and_harms_nobody_else() {
    let mut e = engine(&[pairs()]);
    e.join(group("wing", &["pilot-a", "pilot-b"], &["pairs"]).with_bonus(40))
        .unwrap();
    e.advance_to(300).unwrap();
    e.join(group("crew", &["pilot-c", "pilot-d"], &["pairs"]))
        .unwrap();
    let reference = form(&mut e);
    e.advance_to(700).unwrap();
    e.answer(&reference, "pilot-d", Accepted).unwrap();
    read_all(&mut e);
    let over = ended(700, EndReason::ReadyCheckFailed);
    assert_eq!(e.answer(&reference, "pilot-c", Declined), Ok(over));
    // Pilots a and b had not answered yet, and are not blamed for that.
    let wing = e.queue().next().unwrap();
    assert_eq!((wing.group.id(), wing.group.bonus()), ("wing", 40));
    assert_eq!(wing.group.joined_ms(), 0);
    let standing = Standing {
        points: 1,
        blocked_until_ms: None,
    };
    assert_eq!(
        kinds(&e),
        [
            EventKind::Answered {
                number: 1,
                player: "pilot-c".into(),
                answer: Declined,
            },
            EventKind::MatchEnded {
                number: 1,
                reason: EndReason::ReadyCheckFailed,
            },
            EventKind::Reneged {
                number: 1,
                player: "pilot-c".into(),
                kind: RenegKind::Declined,
                standing,
            },
            EventKind::Requeued {
                number: 1,
                group: "wing".into(),
            },
            EventKind::Dissolved {
                number: 1,
                group: "crew".into(),
                released: vec!["pilot-d".into()],
                waiting_since_ms: 300,
            },
        ]
    );
    // The released player can join again without losing the wait.
    e.join(JoinRequest::solo("pilot-d", 1000, &["pairs"]).with_waiting_since(300))
        .unwrap();
    assert_eq!(queued_since(&e, "pilot-d"), Some(300));
}

#[test]
fn e5_a_lost_connection_is_not_a_reneg() {
    let mut e = engine(&[duel()]);
    solo(&mut e, "pilot-a", &["duel"]);
    solo(&mut e, "pilot-b", &["duel"]);
    let reference = form(&mut e);
    e.answer(&reference, "pilot-a", Disconnected).unwrap();
    assert_eq!(e.player("pilot-a"), PlayerPlace::Absent);
    assert_eq!(e.standing("pilot-a").unwrap(), Standing::default());
    assert_eq!(queued_since(&e, "pilot-b"), Some(0));
}

#[test]
fn e5_a_player_can_still_withdraw_when_everyone_has_accepted() {
    let mut e = engine(&[duel()]);
    solo(&mut e, "pilot-a", &["duel"]);
    solo(&mut e, "pilot-b", &["duel"]);
    let reference = form(&mut e);
    accept_all(&mut e, &reference);
    e.answer(&reference, "pilot-a", Declined).unwrap();
    assert_eq!(e.standing("pilot-a").unwrap().points, 1);
    assert_eq!(queued_since(&e, "pilot-b"), Some(0));
}

#[test]
fn e5_several_checks_end_in_order_of_their_deadlines() {
    let slow =
        FormatSettings::new(Format::equal_sides("slow", 2, 1, 1).unwrap()).with_ready_ms(30_000);
    let mut e = engine(&[duel(), slow]);
    solo(&mut e, "s0", &["slow"]);
    solo(&mut e, "s1", &["slow"]);
    form(&mut e);
    for i in 0..4 {
        solo(&mut e, &format!("d{i}"), &["duel"]);
    }
    assert_eq!(
        e.form_matches(Room::Matches(2), &[]).unwrap().formed.len(),
        2
    );
    read_all(&mut e);
    e.advance_to(99_000).unwrap();
    let order: Vec<u64> = e
        .events()
        .filter_map(|event| match event.kind {
            EventKind::MatchEnded { number, .. } => Some(number),
            _ => None,
        })
        .collect();
    assert_eq!(order, [2, 3, 1]);
    assert!(e.events().all(|event| event.at_ms == 99_000));
}

// --- E6: the start ---

#[test]
fn e6_a_start_that_never_comes_costs_nobody_anything() {
    let mut e = engine(&[duel()]);
    solo(&mut e, "pilot-a", &["duel"]);
    e.advance_to(50).unwrap();
    solo(&mut e, "pilot-b", &["duel"]);
    let reference = form(&mut e);
    accept_all(&mut e, &reference);
    e.advance_to(20_049).unwrap();
    assert_eq!(
        state(&e, &reference),
        MatchState::Ready { until_ms: 20_050 }
    );
    e.advance_to(20_050).unwrap();
    let over = ended(20_050, EndReason::StartTimedOut);
    assert_eq!(state(&e, &reference), over);
    assert_eq!(
        refused(&mut e, |e| e.start(&reference)),
        EngineError::WrongState { state: over }
    );
    assert_eq!(queued_since(&e, "pilot-a"), Some(0));
    assert_eq!(queued_since(&e, "pilot-b"), Some(50));
    for player in ["pilot-a", "pilot-b"] {
        assert_eq!(e.standing(player), Ok(Standing::default()));
    }
}

#[test]
fn e6_a_match_starts_once_and_then_has_no_deadline() {
    let mut e = engine(&[duel()]);
    let (reference, _capability) = active_duel(&mut e);
    assert_eq!(
        refused(&mut e, |e| e.start(&reference)),
        EngineError::WrongState {
            state: MatchState::Active
        }
    );
    assert_eq!(e.next_deadline_ms(), None);
    e.advance_to(u64::MAX).unwrap();
    assert_eq!(state(&e, &reference), MatchState::Active);
}

#[test]
fn e6_the_host_can_cancel_before_the_start() {
    for accept in [false, true] {
        let mut e = engine(&[duel()]);
        solo(&mut e, "pilot-a", &["duel"]);
        solo(&mut e, "pilot-b", &["duel"]);
        let reference = form(&mut e);
        if accept {
            accept_all(&mut e, &reference);
        }
        e.advance_to(9).unwrap();
        e.cancel(&reference).unwrap();
        assert_eq!(queued_since(&e, "pilot-a"), Some(0));
        assert_eq!(queued_since(&e, "pilot-b"), Some(0));
        let over = ended(9, EndReason::Cancelled);
        e.advance_to(10).unwrap();
        assert_eq!(
            refused(&mut e, |e| e.cancel(&reference)),
            EngineError::WrongState { state: over }
        );
        assert_eq!(state(&e, &reference), over);
    }
}

// --- E7 and E8: the result ---

#[test]
fn e7_a_capability_works_for_its_own_match_and_engine_only() {
    let mut e = engine(&[duel()]);
    let (_first, capability) = active_duel(&mut e);
    let mut twin = engine(&[duel()]);
    let (_same_name_and_number, other) = active_duel(&mut twin);
    assert_eq!(capability.reference(), other.reference());
    let win = Ranking::winner(0, 2).unwrap();
    assert_eq!(
        refused(&mut e, |e| e.report_result(&other, &win)),
        EngineError::WrongInstance
    );
    assert_eq!(
        refused(&mut e, |e| e.report_left_early(&other, "pilot-a")),
        EngineError::WrongInstance
    );
    // A second match in the same engine is settled by its own capability only.
    solo(&mut e, "pilot-c", &["duel"]);
    solo(&mut e, "pilot-d", &["duel"]);
    let second = form(&mut e);
    accept_all(&mut e, &second);
    let second_capability = e.start(&second).unwrap();
    e.report_result(&second_capability, &win).unwrap();
    assert_eq!(state(&e, capability.reference()), MatchState::Active);
    // Still refused when the match is over.
    e.report_result(&capability, &win).unwrap();
    assert_eq!(
        refused(&mut e, |e| e.report_result(&other, &win)),
        EngineError::WrongInstance
    );
    assert!(!format!("{capability:?}").is_empty());
}

#[test]
fn e7_a_ranking_must_fit_the_match() {
    let mut e = engine(&[duel()]);
    let (_, capability) = active_duel(&mut e);
    let three = Ranking::winner(0, 3).unwrap();
    let wrong = EngineError::WrongNumberOfSides {
        expected: 2,
        given: 3,
    };
    assert_eq!(
        refused(&mut e, |e| e.report_result(&capability, &three)),
        wrong
    );
    e.report_result(&capability, &Ranking::draw(2).unwrap())
        .unwrap();
    assert_eq!(
        refused(&mut e, |e| e.report_result(&capability, &three)),
        wrong
    );
}

#[test]
fn e7_free_for_all_and_uneven_sides_use_the_same_path() {
    let everyone = FormatSettings::new(Format::equal_sides("melee", 16, 1, 1).unwrap())
        .with_rating(RatingPolicy::Elo);
    let uneven = Format::new("hunt", &[SideSize::exactly(1), SideSize::exactly(3)], 2).unwrap();
    let mut e = engine(&[everyone, FormatSettings::new(uneven)]);
    for i in 0..16 {
        solo(&mut e, &format!("m{i:02}"), &["melee"]);
    }
    for i in 0..4 {
        solo(&mut e, &format!("h{i}"), &["hunt"]);
    }
    let round = e.form_matches(Room::Matches(2), &[]).unwrap();
    assert_eq!(round.formed.len(), 2);
    for reference in &round.formed {
        accept_all(&mut e, reference);
        let capability = e.start(reference).unwrap();
        let sides = e.match_record(reference).unwrap().found.sides.len();
        let places: Vec<u32> = (0..sides as u32).map(|p| p / 2).collect();
        let ranking = Ranking::from_places(&places).unwrap();
        e.report_result(&capability, &ranking).unwrap();
        let settlement = e.match_record(reference).unwrap().settlement.clone();
        assert_eq!(settlement.unwrap().ranking, ranking);
    }
}

#[test]
fn e8_a_result_counts_once() {
    let mut e = engine(&[duel().with_rating(RatingPolicy::FixedStep { step: 10 })]);
    let (reference, capability) = active_duel(&mut e);
    let win = Ranking::winner(0, 2).unwrap();
    assert_eq!(
        e.report_result(&capability, &win),
        Ok(ReportStatus::Recorded)
    );
    let record = e.match_record(&reference).unwrap().clone();
    // The same players are in a new match when the retry comes.
    let (_, _second) = active_duel(&mut e);
    e.advance_to(77).unwrap();
    let same = Ranking::from_places(&[4, 9]).unwrap();
    assert_eq!(
        no_change(&mut e, |e| e.report_result(&capability, &same)),
        Ok(ReportStatus::AlreadyRecorded)
    );
    for other in [Ranking::winner(1, 2), Ranking::draw(2)] {
        assert_eq!(
            refused(&mut e, |e| e.report_result(&capability, &other.unwrap())),
            EngineError::ResultConflict {
                recorded: win.clone()
            }
        );
    }
    assert_eq!(e.match_record(&reference).unwrap(), &record);
}

#[test]
fn e8_a_cancelled_match_has_no_result() {
    let mut e = engine(&[duel().with_rating(RatingPolicy::Elo)]);
    let (reference, capability) = active_duel(&mut e);
    e.cancel(&reference).unwrap();
    let state = ended(0, EndReason::Cancelled);
    assert_eq!(
        refused(&mut e, |e| e
            .report_result(&capability, &Ranking::draw(2).unwrap())),
        EngineError::WrongState { state }
    );
    assert_eq!(
        refused(&mut e, |e| e.report_left_early(&capability, "pilot-a")),
        EngineError::WrongState { state }
    );
    assert_eq!(e.match_record(&reference).unwrap().settlement, None);
}

// --- E9: ratings ---

fn plus_side(sides: &[Vec<i32>], _: &Ranking) -> Result<Vec<Vec<i32>>, RatingModelFailure> {
    Ok(sides
        .iter()
        .enumerate()
        .map(|(s, side)| side.iter().map(|r| r + s as i32 + 1).collect())
        .collect())
}

fn failing(_: &[Vec<i32>], _: &Ranking) -> Result<Vec<Vec<i32>>, RatingModelFailure> {
    Err(RatingModelFailure)
}

fn one_side_short(sides: &[Vec<i32>], _: &Ranking) -> Result<Vec<Vec<i32>>, RatingModelFailure> {
    Ok(sides[1..].to_vec())
}

fn one_player_more(sides: &[Vec<i32>], _: &Ranking) -> Result<Vec<Vec<i32>>, RatingModelFailure> {
    let mut sides = sides.to_vec();
    sides[1].push(0);
    Ok(sides)
}

#[test]
fn e9_each_policy_changes_ratings_as_stated() {
    let mut e = engine(&[]);
    e.register_rating_model(3, plus_side).unwrap();
    assert_eq!(
        refused(&mut e, |e| e.register_rating_model(3, failing)),
        EngineError::DuplicateRatingModel { version: 3 }
    );
    for (name, policy, expected) in [
        ("none", RatingPolicy::Unrated, [0, 0]),
        ("step", RatingPolicy::FixedStep { step: 7 }, [7, -7]),
        ("odds", RatingPolicy::Elo, [16, -16]),
        ("mine", RatingPolicy::Custom { version: 3 }, [1, 2]),
    ] {
        let format = Format::equal_sides(name, 2, 2, 2).unwrap();
        e.register(FormatSettings::new(format).with_rating(policy))
            .unwrap();
        for i in 0..4 {
            solo(&mut e, &format!("p{i}"), &[name]);
        }
        let reference = form(&mut e);
        accept_all(&mut e, &reference);
        let capability = e.start(&reference).unwrap();
        e.report_result(&capability, &Ranking::winner(0, 2).unwrap())
            .unwrap();
        let record = e.match_record(&reference).unwrap();
        let settlement = record.settlement.as_ref().unwrap();
        for (side, (changes, delta)) in settlement.ratings.iter().zip(expected).enumerate() {
            let players: Vec<&String> = changes.iter().map(|c| &c.player).collect();
            let sides: Vec<&String> = record.found.sides[side].players.iter().collect();
            assert_eq!(players, sides);
            for change in changes {
                assert_eq!(change.before, 1000);
                assert_eq!(change.after, 1000 + delta, "{name}");
            }
        }
    }
}

#[test]
fn e9_a_failing_rating_function_changes_nothing() {
    for (model, error) in [
        (
            failing as match_engine::ratings::RatingModel,
            EngineError::RatingModelFailed,
        ),
        (one_side_short, EngineError::InvalidRatingOutput),
        (one_player_more, EngineError::InvalidRatingOutput),
    ] {
        let mut e = engine(&[]);
        e.register_rating_model(1, model).unwrap();
        e.register(duel().with_rating(RatingPolicy::Custom { version: 1 }))
            .unwrap();
        let (reference, capability) = active_duel(&mut e);
        let win = Ranking::winner(0, 2).unwrap();
        for _ in 0..2 {
            assert_eq!(
                refused(&mut e, |e| e.report_result(&capability, &win)),
                error
            );
        }
        assert_eq!(state(&e, &reference), MatchState::Active);
        e.cancel(&reference).unwrap();
    }
}

#[test]
fn e9_ratings_stop_at_the_ends_of_the_number_range() {
    let mut e = engine(&[duel().with_rating(RatingPolicy::FixedStep { step: u32::MAX })]);
    e.join(JoinRequest::solo("pilot-a", i32::MAX, &["duel"]))
        .unwrap();
    e.join(JoinRequest::solo("pilot-b", i32::MIN, &["duel"]))
        .unwrap();
    let reference = form(&mut e);
    accept_all(&mut e, &reference);
    let capability = e.start(&reference).unwrap();
    let found = &e.match_record(&reference).unwrap().found;
    let strong = found.side_of("pilot-a").unwrap();
    assert_eq!(found.side_of("pilot-b"), Some(1 - strong));
    assert_eq!(found.side_of("stranger"), None);
    e.report_result(&capability, &Ranking::winner(strong, 2).unwrap())
        .unwrap();
    let settlement = e.match_record(&reference).unwrap().settlement.clone();
    for change in settlement.unwrap().ratings.iter().flatten() {
        assert_eq!(change.before, change.after);
    }
}

// --- E10: after the match ---

#[test]
fn e10_players_leave_unless_the_format_returns_them() {
    let mut e = engine(&[duel(), pairs().with_after_match(AfterMatch::Requeue)]);
    let (_, capability) = active_duel(&mut e);
    e.report_result(&capability, &Ranking::draw(2).unwrap())
        .unwrap();
    assert_eq!(e.queue().count(), 0);

    let mut e = engine(&[
        duel(),
        pairs()
            .with_rating(RatingPolicy::FixedStep { step: 9 })
            .with_after_match(AfterMatch::Requeue),
    ]);
    e.join(group("wing", &["pilot-a", "pilot-b"], &["pairs"]).with_bonus(5))
        .unwrap();
    e.join(group("crew", &["pilot-c", "pilot-d"], &["pairs"]))
        .unwrap();
    let reference = form(&mut e);
    accept_all(&mut e, &reference);
    let capability = e.start(&reference).unwrap();
    e.advance_to(5_000).unwrap();
    e.report_result(&capability, &Ranking::winner(0, 2).unwrap())
        .unwrap();
    assert_eq!(e.queue().count(), 2);
    let settlement = e.match_record(&reference).unwrap().settlement.clone();
    for change in settlement.unwrap().ratings.iter().flatten() {
        let entry = e
            .queue()
            .find(|q| q.group.members().iter().any(|m| m.id == change.player))
            .unwrap();
        assert_eq!(entry.group.joined_ms(), 5_000);
        assert_eq!(entry.formats, ["pairs"]);
        let member = entry.group.members().iter().find(|m| m.id == change.player);
        assert_eq!(member.unwrap().rating, change.after);
        assert_ne!(change.after, change.before);
    }
    let wing = e.queue().find(|q| q.group.id() == "wing").unwrap();
    assert_eq!(wing.group.bonus(), 5);
}

#[test]
fn e10_the_rule_also_holds_for_a_match_cancelled_during_play() {
    for (rule, back) in [(AfterMatch::Leave, 0), (AfterMatch::Requeue, 2)] {
        let mut e = engine(&[duel().with_after_match(rule)]);
        let (reference, _capability) = active_duel(&mut e);
        e.advance_to(60).unwrap();
        e.cancel(&reference).unwrap();
        assert_eq!(e.queue().count(), back);
        assert!(e.queue().all(|q| q.group.joined_ms() == 60));
    }
}

// --- E11: leaving early ---

#[test]
fn e11_the_match_goes_on_when_a_player_leaves() {
    let mut e = engine(&[pairs().with_after_match(AfterMatch::Requeue)]);
    e.join(group("wing", &["pilot-a", "pilot-b"], &["pairs"]))
        .unwrap();
    e.join(group("crew", &["pilot-c", "pilot-d"], &["pairs"]))
        .unwrap();
    let reference = form(&mut e);
    accept_all(&mut e, &reference);
    let capability = e.start(&reference).unwrap();
    assert_eq!(
        refused(&mut e, |e| e.report_left_early(&capability, "stranger")),
        EngineError::NotInMatch {
            player: "stranger".into()
        }
    );
    assert_eq!(e.report_left_early(&capability, "pilot-a"), Ok(true));
    assert_eq!(
        no_change(&mut e, |e| e.report_left_early(&capability, "pilot-a")),
        Ok(false)
    );
    assert_eq!(state(&e, &reference), MatchState::Active);
    assert_eq!(e.player("pilot-a"), PlayerPlace::InMatch(reference.clone()));
    assert_eq!(e.standing("pilot-a").unwrap().points, 3);
    e.report_result(&capability, &Ranking::winner(1, 2).unwrap())
        .unwrap();
    // No credit for a clean match, and the group is not returned without them.
    assert_eq!(e.standing("pilot-a").unwrap().points, 3);
    let waiting: Vec<&str> = e.queue().map(|q| q.group.id()).collect();
    assert_eq!(waiting, ["crew"]);
    assert!(kinds(&e).contains(&EventKind::Dissolved {
        number: 1,
        group: "wing".into(),
        released: vec!["pilot-b".into()],
        waiting_since_ms: 0,
    }));
}

#[test]
fn e11_a_clean_match_improves_a_standing() {
    let mut e = engine(&[duel()]);
    solo(&mut e, "pilot-a", &["duel"]);
    solo(&mut e, "pilot-b", &["duel"]);
    let reference = form(&mut e);
    e.answer(&reference, "pilot-a", Declined).unwrap();
    assert_eq!(e.remove_settled_standings(), 0);
    e.leave_queue("pilot-b").unwrap();
    let (_, capability) = active_duel(&mut e);
    read_all(&mut e);
    e.report_result(&capability, &Ranking::draw(2).unwrap())
        .unwrap();
    assert_eq!(e.standing("pilot-a").unwrap().points, 0);
    let improved: Vec<EventKind> = kinds(&e)
        .into_iter()
        .filter(|k| matches!(k, EventKind::StandingImproved { .. }))
        .collect();
    assert_eq!(
        improved,
        [EventKind::StandingImproved {
            player: "pilot-a".into(),
            standing: Standing::default(),
        }]
    );
}

// --- E12: events and limits ---

#[test]
fn e12_a_whole_match_in_events() {
    let mut e = engine(&[duel()]);
    let (_, capability) = active_duel(&mut e);
    e.report_result(&capability, &Ranking::draw(2).unwrap())
        .unwrap();
    let numbers: Vec<u64> = e.events().map(|event| event.number).collect();
    assert_eq!(numbers, (1..=9).collect::<Vec<_>>());
    let accepted = |player: &str| EventKind::Answered {
        number: 1,
        player: player.into(),
        answer: Accepted,
    };
    assert_eq!(
        kinds(&e),
        [
            EventKind::FormatRegistered {
                format: "duel".into()
            },
            EventKind::Joined {
                group: "pilot-a".into()
            },
            EventKind::Joined {
                group: "pilot-b".into()
            },
            EventKind::MatchFormed { number: 1 },
            accepted("pilot-a"),
            accepted("pilot-b"),
            EventKind::MatchReady { number: 1 },
            EventKind::MatchStarted { number: 1 },
            EventKind::MatchEnded {
                number: 1,
                reason: EndReason::Settled,
            },
        ]
    );
}

#[test]
fn e12_the_host_reads_events_and_marks_them() {
    let mut e = engine(&[duel(), pairs()]);
    solo(&mut e, "pilot-a", &["duel"]);
    assert_eq!(e.events().count(), 3);
    assert_eq!(no_change(&mut e, |e| e.mark_read(0)), Ok(0));
    assert_eq!(e.mark_read(2), Ok(2));
    assert_eq!(no_change(&mut e, |e| e.mark_read(1)), Ok(0));
    assert_eq!(e.events().next().unwrap().number, 3);
    assert_eq!(
        refused(&mut e, |e| e.mark_read(4)),
        EngineError::UnknownEvent { newest: 3 }
    );
    assert_eq!(e.mark_read(3), Ok(1));
    assert_eq!(e.events().count(), 0);
    assert_eq!(e.lost_events(), 0);
}

#[test]
fn e12_the_clock_alone_is_not_an_event() {
    let mut e = engine(&[duel()]);
    solo(&mut e, "pilot-a", &["duel"]);
    read_all(&mut e);
    e.advance_to(1_000_000).unwrap();
    e.advance_to(1_000_000).unwrap();
    assert_eq!(e.events().count(), 0);
    assert_eq!(e.now_ms(), 1_000_000);
    assert_eq!(
        refused(&mut e, |e| e.advance_to(999_999)),
        EngineError::TimeWentBack { now_ms: 1_000_000 }
    );
}

#[test]
fn e12_a_pardon_with_nothing_left_to_forgive_is_not_an_event() {
    let mut options = strict();
    options.conduct = options
        .conduct
        .with_recovery(Recovery::new(1, 60_000).unwrap());
    let mut e = engine_with(options, &[duel()]);
    solo(&mut e, "pilot-a", &["duel"]);
    solo(&mut e, "pilot-b", &["duel"]);
    let reference = form(&mut e);
    e.answer(&reference, "pilot-a", NoAnswer).unwrap();
    // Two points and a block of a minute: something is left until 120,000.
    e.advance_to(120_000).unwrap();
    assert_eq!(e.standing("pilot-a"), Ok(Standing::default()));
    read_all(&mut e);
    assert_eq!(e.pardon("pilot-a"), Ok(false));
    assert_eq!(e.events().count(), 0);
}

#[test]
fn e12_events_and_history_stay_within_the_limits() {
    let mut options = strict();
    options.max_events = 5;
    options.max_ended_matches = 3;
    let mut e = engine_with(options, &[duel()]);
    let mut capabilities = Vec::new();
    let place = [Place::new("server-1", "arena-1", "slot-1")];
    for _ in 0..50 {
        solo(&mut e, "pilot-a", &["duel"]);
        solo(&mut e, "pilot-b", &["duel"]);
        let round = e.form_matches(Room::Places(&place), &[]).unwrap();
        accept_all(&mut e, &round.formed[0]);
        let capability = e.start(&round.formed[0]).unwrap();
        e.report_result(&capability, &Ranking::draw(2).unwrap())
            .unwrap();
        e.confirm_clear(&round.formed[0]).unwrap();
        capabilities.push(capability);
        assert!(e.events().count() <= 5);
        assert!(e.ended_matches().count() <= 3);
    }
    let newest = e.events().last().unwrap().number;
    assert_eq!(e.lost_events(), newest - 5, "every loss is counted");
    let kept: Vec<u64> = e.ended_matches().map(|m| m.reference.number).collect();
    assert_eq!(kept, [48, 49, 50]);
    // A retry for a forgotten match is refused, never recorded again.
    let draw = Ranking::draw(2).unwrap();
    assert_eq!(
        refused(&mut e, |e| e.report_result(&capabilities[0], &draw)),
        EngineError::ForgottenMatch
    );
    assert_eq!(
        e.match_record(capabilities[0].reference()),
        Err(EngineError::ForgottenMatch)
    );
}

#[test]
fn e12_limits_of_zero_still_run_a_match() {
    let mut options = strict();
    options.max_events = 0;
    options.max_ended_matches = 0;
    let mut e = engine_with(options, &[duel().with_after_match(AfterMatch::Requeue)]);
    solo(&mut e, "pilot-a", &["duel"]);
    solo(&mut e, "pilot-b", &["duel"]);
    let place = [Place::new("server-1", "arena-1", "slot-1")];
    let round = e.form_matches(Room::Places(&place), &[]).unwrap();
    let reference = round.formed[0].clone();
    accept_all(&mut e, &reference);
    let capability = e.start(&reference).unwrap();
    e.report_result(&capability, &Ranking::draw(2).unwrap())
        .unwrap();
    assert_eq!(e.queue().count(), 2);
    assert_eq!(e.events().count() + e.ended_matches().count(), 0);
    // The place of a forgotten match stays taken until it is cleared.
    assert_eq!(e.place_holder(&place[0]), Some(reference.clone()));
    assert_eq!(e.confirm_clear(&reference), Ok(true));
    assert_eq!(e.confirm_clear(&reference), Ok(false));
}

// --- E13 and E14: failures, references, extremes ---

#[test]
fn e13_every_call_on_a_match_refuses_a_wrong_reference() {
    let mut e = engine(&[duel()]);
    let (good, _capability) = active_duel(&mut e);
    let mut foreign = good.clone();
    foreign.instance = "run-2".into();
    let mut zero = good.clone();
    zero.number = 0;
    let mut future = good.clone();
    future.number = 2;
    let mut last = good;
    last.number = u64::MAX;
    for (reference, error) in [
        (foreign, EngineError::WrongInstance),
        (zero, EngineError::UnknownMatch),
        (future, EngineError::UnknownMatch),
        (last, EngineError::UnknownMatch),
    ] {
        assert_eq!(
            refused(&mut e, |e| e.answer(&reference, "pilot-a", Accepted)),
            error
        );
        assert_eq!(refused(&mut e, |e| e.start(&reference)), error);
        assert_eq!(refused(&mut e, |e| e.cancel(&reference)), error);
        assert_eq!(refused(&mut e, |e| e.confirm_clear(&reference)), error);
        assert_eq!(e.match_record(&reference), Err(error));
    }
}

#[test]
fn e14_two_runs_cannot_be_confused() {
    for bad in ["", "a\0", &"x".repeat(65)] {
        assert_eq!(
            Engine::new(bad, EngineOptions::default()).unwrap_err(),
            EngineError::InvalidId
        );
    }
    let mut before = Engine::new("run-1", EngineOptions::default()).unwrap();
    let mut after = Engine::new("run-2", EngineOptions::default()).unwrap();
    for e in [&mut before, &mut after] {
        e.register(duel()).unwrap();
    }
    let (old, old_capability) = active_duel(&mut before);
    let (new, _new_capability) = active_duel(&mut after);
    assert_eq!(old.number, new.number);
    assert_ne!(old, new);
    assert_eq!(after.match_record(&old), Err(EngineError::WrongInstance));
    let win = Ranking::winner(0, 2).unwrap();
    assert_eq!(
        refused(&mut after, |e| e.report_result(&old_capability, &win)),
        EngineError::WrongInstance
    );
    assert_eq!(after.reference(1), new);
    assert_eq!(after.instance(), "run-2");
}

#[test]
fn the_end_of_time_is_survivable() {
    let mut e = engine(&[duel()
        .with_ready_ms(u64::MAX)
        .with_start_ms(u64::MAX)
        .with_after_match(AfterMatch::Requeue)]);
    e.advance_to(u64::MAX - 1).unwrap();
    e.join(JoinRequest::solo("pilot-a", i32::MIN, &["duel"]).with_bonus(u32::MAX))
        .unwrap();
    e.join(JoinRequest::solo("pilot-b", i32::MAX, &["duel"]).with_waiting_since(0))
        .unwrap();
    let reference = form(&mut e);
    e.answer(&reference, "pilot-a", Accepted).unwrap();
    e.advance_to(u64::MAX).unwrap();
    assert_eq!(
        state(&e, &reference),
        ended(u64::MAX, EndReason::ReadyCheckFailed)
    );
    // The block would end after the last moment there is, so it has no effect.
    solo(&mut e, "pilot-b", &["duel"]);
    let reference = form(&mut e);
    accept_all(&mut e, &reference);
    let capability = e.start(&reference).unwrap();
    e.report_result(&capability, &Ranking::draw(2).unwrap())
        .unwrap();
    assert_eq!(e.queue().count(), 2);
}

#[test]
fn the_same_calls_give_the_same_engine() {
    let run = || {
        let mut e = engine(&[duel(), pairs()]);
        for i in 0..12 {
            e.join(JoinRequest::solo(
                &format!("p{i}"),
                1000 + i * 37 % 200,
                &["duel", "pairs"],
            ))
            .unwrap();
        }
        let round = e.form_matches(Room::Matches(3), &[]).unwrap();
        accept_all(&mut e, &round.formed[0]);
        e.answer(
            &round.formed[1],
            &members(&e, &round.formed[1])[0],
            Declined,
        )
        .unwrap();
        e.advance_to(30_000).unwrap();
        format!("{e:?}")
    };
    assert_eq!(run(), run());
}
