//! Requirements R1 to R6: renegs, standing and failed ready checks.
use match_engine::conduct::{
    ConductError, ConductLedger, ConductPolicy, GroupAfter, PenaltyStep, ReadyAnswer, Recovery,
    RenegKind, Standing, Weights, after_failed_ready_check,
};
use match_engine::format::Format;
use match_engine::formation::{Group, NoMatchReason, Outcome, Player, SearchLimit, form_match};

const WEIGHTS: Weights = Weights {
    declined: 1,
    no_answer: 2,
    left_early: 5,
};

fn step(from_points: u32, wait_ms: u64) -> PenaltyStep {
    PenaltyStep {
        from_points,
        wait_ms,
    }
}

fn policy() -> ConductPolicy {
    ConductPolicy::new(WEIGHTS, &[step(2, 1_000), step(5, 60_000)]).unwrap()
}

fn standing(points: u32, blocked_until_ms: Option<u64>) -> Standing {
    Standing {
        points,
        blocked_until_ms,
    }
}

#[test]
fn r1_the_host_sets_weights_and_ladder() {
    let mut ledger = ConductLedger::new(policy());
    let mut report = |kind, now| ledger.record_reneg("pilot-a", kind, now).unwrap();
    assert_eq!(report(RenegKind::Declined, 0), standing(1, None));
    assert_eq!(report(RenegKind::NoAnswer, 10), standing(3, Some(1_010)));
    assert_eq!(
        report(RenegKind::LeftEarly, 2_000),
        standing(8, Some(62_000))
    );
    // The block ends exactly at its time.
    assert!(!ledger.standing("pilot-a", 61_999).unwrap().may_queue());
    assert!(ledger.standing("pilot-a", 62_000).unwrap().may_queue());
    assert_eq!(ledger.standing("pilot-b", 62_000), Ok(Standing::default()));
}

#[test]
fn r1_there_is_no_built_in_punishment() {
    let silent = ConductPolicy::new(WEIGHTS, &[]).unwrap();
    let mut ledger = ConductLedger::new(silent);
    for now in 0..50 {
        let after = ledger.record_reneg("pilot-a", RenegKind::LeftEarly, now);
        assert!(after.unwrap().may_queue());
    }
    // A kind with weight zero neither counts nor repeats an old penalty.
    let weights = Weights {
        declined: 0,
        ..WEIGHTS
    };
    let policy = ConductPolicy::new(weights, &[step(1, 100)]).unwrap();
    let mut ledger = ConductLedger::new(policy);
    ledger
        .record_reneg("pilot-a", RenegKind::Declined, 0)
        .unwrap();
    assert!(ledger.is_empty());
    ledger
        .record_reneg("pilot-a", RenegKind::NoAnswer, 0)
        .unwrap();
    let after = ledger.record_reneg("pilot-a", RenegKind::Declined, 500);
    assert_eq!(after, Ok(standing(2, None)));
}

#[test]
fn r1_a_ladder_out_of_order_is_refused() {
    for (ladder, at) in [
        (vec![step(0, 1)], 0),
        (vec![step(2, 1), step(2, 2)], 1),
        (vec![step(1, 1), step(3, 5), step(2, 9)], 2),
        (vec![step(1, 9), step(2, 8)], 1),
    ] {
        assert_eq!(
            ConductPolicy::new(WEIGHTS, &ladder),
            Err(ConductError::LadderOrder { step: at })
        );
    }
}

#[test]
fn r2_clean_matches_improve_standing_but_do_not_end_a_block() {
    let mut ledger = ConductLedger::new(policy().with_clean_match_credit(2));
    ledger
        .record_reneg("pilot-a", RenegKind::LeftEarly, 0)
        .unwrap();
    let after = |ledger: &mut ConductLedger, now| ledger.record_clean_match("pilot-a", now);
    assert_eq!(after(&mut ledger, 1), Ok(standing(3, Some(60_000))));
    assert_eq!(after(&mut ledger, 2), Ok(standing(1, Some(60_000))));
    assert_eq!(after(&mut ledger, 3), Ok(standing(0, Some(60_000))));
    assert_eq!(after(&mut ledger, 60_000), Ok(standing(0, None)));
    assert!(ledger.is_empty());
    // Without a credit, nothing improves.
    let mut ledger = ConductLedger::new(policy());
    ledger
        .record_reneg("pilot-a", RenegKind::Declined, 0)
        .unwrap();
    assert_eq!(after(&mut ledger, 5), Ok(standing(1, None)));
}

#[test]
fn r2_time_improves_standing_at_the_host_rate_however_often_it_is_asked() {
    let policy = policy().with_recovery(Recovery::new(2, 100).unwrap());
    let mut ledger = ConductLedger::new(policy);
    ledger
        .record_reneg("pilot-a", RenegKind::LeftEarly, 1_050)
        .unwrap();
    for (now, points) in [
        (1_050, 5),
        (1_149, 5),
        (1_150, 3),
        (1_249, 3),
        (1_250, 1),
        (1_350, 0),
        (u64::MAX, 0),
    ] {
        assert_eq!(ledger.standing("pilot-a", now).unwrap().points, points);
    }
    // Reports in between do not lose the part of an interval already served.
    let mut busy = ledger.clone();
    for now in (1_051..1_250).step_by(7) {
        busy.record_clean_match("pilot-a", now).unwrap();
    }
    assert_eq!(busy.standing("pilot-a", 1_249).unwrap().points, 3);
    assert_eq!(busy.standing("pilot-a", 1_250).unwrap().points, 1);
    assert_eq!(Recovery::new(1, 0), Err(ConductError::InvalidRecovery));
}

#[test]
fn r2_recovery_starts_again_after_a_clean_standing() {
    let policy = policy().with_recovery(Recovery::new(1, 100).unwrap());
    let mut ledger = ConductLedger::new(policy);
    ledger
        .record_reneg("pilot-a", RenegKind::Declined, 0)
        .unwrap();
    ledger
        .record_reneg("pilot-a", RenegKind::Declined, 199)
        .unwrap();
    // Counted from 199, not from the interval that began at 100.
    assert_eq!(ledger.standing("pilot-a", 298).unwrap().points, 1);
    assert_eq!(ledger.standing("pilot-a", 299).unwrap().points, 0);
}

#[test]
fn r3_a_pardon_clears_everything() {
    let mut ledger = ConductLedger::new(policy());
    for player in ["pilot-a", "pilot-b"] {
        ledger
            .record_reneg(player, RenegKind::LeftEarly, 0)
            .unwrap();
    }
    assert_eq!(ledger.pardon("pilot-a"), Ok(true));
    assert_eq!(ledger.pardon("pilot-a"), Ok(false));
    assert_eq!(ledger.standing("pilot-a", 0), Ok(Standing::default()));
    assert_eq!(ledger.standing("pilot-b", 0).unwrap().points, 5);
}

fn group(id: &str, players: &[&str], joined_ms: u64) -> Group {
    let members = players.iter().map(|p| Player::new(p, 1000)).collect();
    Group::new(id, members, joined_ms).unwrap()
}

#[test]
fn r3_a_disconnect_is_not_a_reneg_unless_reported_as_one() {
    let groups = [group("a", &["a"], 0), group("b", &["b"], 0)];
    let answers = |b| [("a", ReadyAnswer::Accepted), ("b", b)];
    let lost = after_failed_ready_check(&groups, &answers(ReadyAnswer::Disconnected)).unwrap();
    assert!(lost.renegs.is_empty());
    assert_eq!(lost.groups[0], GroupAfter::Requeue(groups[0].clone()));
    assert!(matches!(lost.groups[1], GroupAfter::Dissolved { .. }));
    let silent = after_failed_ready_check(&groups, &answers(ReadyAnswer::NoAnswer)).unwrap();
    assert_eq!(silent.renegs, [("b".to_string(), RenegKind::NoAnswer)]);
}

#[test]
fn r4_acceptors_keep_their_wait_and_the_same_match_cannot_repeat() {
    let duel = Format::equal_sides("duel", 2, 1, 1).unwrap();
    let mut queue = vec![group("a", &["a"], 100), group("b", &["b"], 200)];
    let formed = form_match(&duel, &queue, 300, SearchLimit::default()).unwrap();
    assert!(matches!(formed.outcome, Outcome::Match(_)));

    let answers = [("a", ReadyAnswer::Accepted), ("b", ReadyAnswer::Declined)];
    let outcome = after_failed_ready_check(&queue, &answers).unwrap();
    assert_eq!(outcome.renegs, [("b".to_string(), RenegKind::Declined)]);
    queue = outcome
        .groups
        .into_iter()
        .filter_map(|g| match g {
            GroupAfter::Requeue(group) => Some(group),
            GroupAfter::Dissolved { .. } => None,
        })
        .collect();
    assert_eq!(queue, [group("a", &["a"], 100)]);
    let formed = form_match(&duel, &queue, 400, SearchLimit::default()).unwrap();
    assert_eq!(
        formed.outcome,
        Outcome::NoMatch(NoMatchReason::NotEnoughPlayers {
            waiting: 1,
            needed: 2
        })
    );
    // The acceptor is still the longest-waiting when others come.
    queue.push(group("c", &["c"], 350));
    queue.push(group("d", &["d"], 350));
    let formed = form_match(&duel, &queue, 400, SearchLimit::default()).unwrap();
    let Outcome::Match(found) = formed.outcome else {
        panic!()
    };
    assert_eq!(found.sides[0].players, ["a"]);
    assert_eq!(found.longest_wait_ms, 300);
}

#[test]
fn r5_one_member_reneges_only_that_member_is_penalized() {
    let groups = [
        group("trio", &["x", "y", "z"], 50),
        group("solo", &["s"], 90),
    ];
    let answers = [
        ("s", ReadyAnswer::Accepted),
        ("z", ReadyAnswer::Accepted),
        ("y", ReadyAnswer::NoAnswer),
        ("x", ReadyAnswer::Accepted),
    ];
    let outcome = after_failed_ready_check(&groups, &answers).unwrap();
    assert_eq!(
        outcome.groups,
        [
            GroupAfter::Dissolved {
                group: "trio".into(),
                released: vec!["x".into(), "z".into()],
                waiting_since_ms: 50,
            },
            GroupAfter::Requeue(groups[1].clone()),
        ]
    );
    let mut ledger = ConductLedger::new(policy());
    for (player, kind) in &outcome.renegs {
        ledger.record_reneg(player, *kind, 100).unwrap();
    }
    assert_eq!(ledger.len(), 1);
    assert_eq!(ledger.standing("y", 100).unwrap().points, 2);
    assert!(ledger.standing("x", 100).unwrap().may_queue());
}

#[test]
fn ready_check_answers_must_match_the_players() {
    let groups = [group("a", &["a"], 0), group("b", &["b"], 0)];
    let yes = ReadyAnswer::Accepted;
    let check = |answers: &[(&str, ReadyAnswer)]| after_failed_ready_check(&groups, answers);
    assert_eq!(
        check(&[("a", yes)]),
        Err(ConductError::MissingAnswer("b".into()))
    );
    assert_eq!(
        check(&[("a", yes), ("b", yes), ("c", yes)]),
        Err(ConductError::UnknownPlayer("c".into()))
    );
    assert_eq!(
        check(&[("a", yes), ("b", yes), ("b", ReadyAnswer::Declined)]),
        Err(ConductError::DuplicateAnswer("b".into()))
    );
    let all = check(&[("b", yes), ("a", yes)]).unwrap();
    assert!(all.renegs.is_empty());
    assert!(
        all.groups
            .iter()
            .all(|g| matches!(g, GroupAfter::Requeue(_)))
    );
    let overlapping = [group("a", &["a"], 0), group("b", &["a"], 0)];
    assert_eq!(
        after_failed_ready_check(&overlapping, &[("a", yes)]),
        Err(ConductError::DuplicatePlayer("a".into()))
    );
    let same = [group("a", &["a"], 0), group("a", &["b"], 0)];
    assert_eq!(
        after_failed_ready_check(&same, &[("a", yes), ("b", yes)]),
        Err(ConductError::DuplicateGroup("a".into()))
    );
}

#[test]
fn r6_records_that_no_longer_matter_can_be_removed() {
    let policy = policy().with_recovery(Recovery::new(1, 1_000).unwrap());
    let mut ledger = ConductLedger::new(policy);
    for i in 0..100 {
        let kind = if i % 2 == 0 {
            RenegKind::Declined
        } else {
            RenegKind::LeftEarly
        };
        ledger.record_reneg(&format!("p{i}"), kind, 0).unwrap();
    }
    assert_eq!(ledger.remove_settled(999), Ok(0));
    assert_eq!(ledger.remove_settled(1_000), Ok(50));
    // No points left at 5,000, but the block still runs.
    assert_eq!(ledger.remove_settled(5_000), Ok(0));
    assert_eq!(ledger.remove_settled(59_999), Ok(0));
    assert_eq!(ledger.remove_settled(60_000), Ok(50));
    assert!(ledger.is_empty());
    assert_eq!(
        ledger.remove_settled(1),
        Err(ConductError::TimeWentBack {
            previous_ms: 60_000
        })
    );
}

#[test]
fn extreme_values_saturate() {
    let weights = Weights {
        declined: u32::MAX,
        no_answer: u32::MAX,
        left_early: u32::MAX,
    };
    let policy = ConductPolicy::new(weights, &[step(u32::MAX, u64::MAX)])
        .unwrap()
        .with_clean_match_credit(u32::MAX)
        .with_recovery(Recovery::new(u32::MAX, 1).unwrap());
    let mut ledger = ConductLedger::new(policy);
    let start = u64::MAX - 3;
    for _ in 0..2 {
        let after = ledger.record_reneg("pilot-a", RenegKind::Declined, start);
        assert_eq!(after, Ok(standing(u32::MAX, Some(u64::MAX))));
    }
    assert_eq!(ledger.standing("pilot-a", u64::MAX), Ok(standing(0, None)));
    // A recovery of zero points never recovers.
    let frozen = self::policy().with_recovery(Recovery::new(0, 1).unwrap());
    let mut ledger = ConductLedger::new(frozen);
    ledger
        .record_reneg("pilot-a", RenegKind::Declined, 0)
        .unwrap();
    assert_eq!(ledger.standing("pilot-a", u64::MAX).unwrap().points, 1);
}

#[test]
fn bad_ids_and_time_running_backwards_are_refused() {
    let mut ledger = ConductLedger::new(policy());
    for id in ["", "a\u{7f}", &"x".repeat(65)] {
        assert_eq!(ledger.standing(id, 0), Err(ConductError::InvalidId));
        assert_eq!(ledger.pardon(id), Err(ConductError::InvalidId));
        assert_eq!(
            ledger.record_reneg(id, RenegKind::Declined, 0),
            Err(ConductError::InvalidId)
        );
    }
    ledger
        .record_reneg("pilot-a", RenegKind::Declined, 10)
        .unwrap();
    let back = ConductError::TimeWentBack { previous_ms: 10 };
    assert_eq!(ledger.standing("pilot-a", 9), Err(back.clone()));
    assert_eq!(ledger.record_clean_match("pilot-a", 9), Err(back));
}

#[test]
fn r4_players_who_still_had_time_to_answer_are_not_blamed() {
    let pair = vec![Player::new("pilot-a", 1000), Player::new("pilot-b", 1000)];
    let groups = [
        Group::new("pair", pair, 5).unwrap(),
        Group::solo("pilot-c", 1000, 7).unwrap(),
    ];
    let answers = [
        ("pilot-a", ReadyAnswer::Accepted),
        ("pilot-b", ReadyAnswer::Undecided),
        ("pilot-c", ReadyAnswer::Declined),
    ];
    let outcome = after_failed_ready_check(&groups, &answers).unwrap();
    assert_eq!(outcome.groups[0], GroupAfter::Requeue(groups[0].clone()));
    assert_eq!(
        outcome.renegs,
        [("pilot-c".to_string(), RenegKind::Declined)]
    );
}
