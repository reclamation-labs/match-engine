//! Requirements L1 to L7: looking ahead, for one format and for several.
use std::collections::{BTreeMap, BTreeSet};

use match_engine::format::{Format, RelaxingLimit};
use match_engine::formation::{
    Decision, Entry, FormationError, FormedMatch, Group, HoldPolicy, HoldReason, KeepPolicy,
    LookAhead, MAX_FORMATS, NoMatchReason, Outcome, Plan, Planner, Player, SearchLimit,
    SearchMethod, StartReason, form_match,
};

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.below(i as u64 + 1) as usize);
        }
    }
}

fn even(name: &str, min: usize, max: usize) -> Format {
    Format::equal_sides(name, 2, min, max).unwrap()
}

fn entry(id: &str, rating: i32, at: u64, formats: &[&str]) -> Entry {
    Entry::new(Group::solo(id, rating, at).unwrap(), formats)
}

fn crowd(prefix: &str, count: usize, at: u64, formats: &[&str]) -> Vec<Entry> {
    (0..count)
        .map(|i| entry(&format!("{prefix}{i}"), 1000, at, formats))
        .collect()
}

fn hold(max_hold_ms: u64, min_balance_gain: u32) -> LookAhead {
    LookAhead {
        hold: Some(HoldPolicy {
            max_hold_ms,
            min_balance_gain,
        }),
        keep: None,
    }
}

fn keep(max_missing: usize, max_keep_ms: u64) -> LookAhead {
    LookAhead {
        hold: None,
        keep: Some(KeepPolicy {
            max_missing,
            max_keep_ms,
        }),
    }
}

fn planner(formats: &[Format], look_ahead: LookAhead) -> Planner {
    Planner::new(formats.to_vec(), look_ahead, SearchLimit::default()).unwrap()
}

fn started<'a>(plan: &'a Plan, format: &str) -> (&'a FormedMatch, StartReason) {
    match plan.decision(format) {
        Some(Decision::Start { found, reason }) => (found, *reason),
        other => panic!("expected a start, got {other:?}"),
    }
}

fn held<'a>(plan: &'a Plan, format: &str) -> (u64, &'a HoldReason) {
    match plan.decision(format) {
        Some(Decision::Hold {
            until_ms, reason, ..
        }) => (*until_ms, reason),
        other => panic!("expected a hold, got {other:?}"),
    }
}

#[test]
fn l1_l2_hold_for_a_fuller_match_then_start_it() {
    let mut planner = planner(&[even("hockey", 4, 6)], hold(20_000, 0));
    let mut waiting = crowd("here", 8, 1_000, &["hockey"]);
    let coming = crowd("coming", 4, 9_000, &["hockey"]);
    let plan = planner.decide(&waiting, &coming, 1_000).unwrap();
    assert_eq!(
        held(&plan, "hockey"),
        (9_000, &HoldReason::FullerMatch { players: 12 })
    );
    let Some(Decision::Hold { possible_now, .. }) = plan.decision("hockey") else {
        unreachable!()
    };
    assert_eq!(possible_now.as_ref().unwrap().players, 8);
    assert_eq!(planner.possible_since("hockey"), Some(1_000));

    waiting.extend(coming);
    let plan = planner.decide(&waiting, &[], 9_000).unwrap();
    let (found, reason) = started(&plan, "hockey");
    assert_eq!((found.players, reason), (12, StartReason::NobodyExpected));
}

#[test]
fn l2_too_few_players_is_an_answer_of_its_own() {
    let mut planner = planner(&[even("duel", 1, 1)], hold(20_000, 0));
    let coming = [entry("pilot-b", 1000, 2_000, &["duel"])];
    let plan = planner
        .decide(&[entry("pilot-a", 1000, 0, &["duel"])], &coming, 0)
        .unwrap();
    assert_eq!(
        plan.decision("duel"),
        Some(&Decision::NoMatch(NoMatchReason::NotEnoughPlayers {
            waiting: 1,
            needed: 2
        }))
    );
    assert_eq!(planner.possible_since("duel"), None);
    assert_eq!(plan.decision("unknown"), None);
}

#[test]
fn l3_a_balance_gain_must_reach_the_margin() {
    let waiting = [
        entry("pilot-a", 1000, 0, &["duel"]),
        entry("pilot-b", 1100, 1, &["duel"]),
    ];
    let coming = [entry("pilot-c", 1040, 5_000, &["duel"])];
    for (margin, holds) in [(0, true), (59, true), (60, true), (61, false)] {
        let mut planner = planner(&[even("duel", 1, 1)], hold(10_000, margin));
        let plan = planner.decide(&waiting, &coming, 1).unwrap();
        if holds {
            let (until, reason) = held(&plan, "duel");
            let HoldReason::BetterBalance { expected_gap } = reason else {
                panic!("{reason:?}")
            };
            assert_eq!((until, expected_gap.fraction()), (5_000, (40, 1)));
        } else {
            assert_eq!(started(&plan, "duel").1, StartReason::NoBetterMatchExpected);
        }
    }
    // Equal is not better, even with a margin of zero.
    let equal = [entry("pilot-c", 1100, 5_000, &["duel"])];
    let mut planner = planner(&[even("duel", 1, 1)], hold(10_000, 0));
    let plan = planner.decide(&waiting, &equal, 1).unwrap();
    assert_eq!(started(&plan, "duel").1, StartReason::NoBetterMatchExpected);
}

#[test]
fn l3_relaxing_limits_alone_do_not_justify_a_hold() {
    // At 5 s the limit would allow four players, without the one expected.
    let hockey =
        even("hockey", 1, 2).with_spread_limit(RelaxingLimit::new(10, 100, 1_000).unwrap());
    let waiting = [
        entry("pilot-a", 1000, 0, &["hockey"]),
        entry("pilot-b", 1000, 0, &["hockey"]),
        entry("pilot-c", 1300, 0, &["hockey"]),
        entry("pilot-d", 1300, 0, &["hockey"]),
    ];
    let coming = [entry("pilot-e", 9000, 5_000, &["hockey"])];
    let mut planner = planner(&[hockey], hold(10_000, 0));
    let plan = planner.decide(&waiting, &coming, 0).unwrap();
    let (found, reason) = started(&plan, "hockey");
    assert_eq!(
        (found.players, reason),
        (2, StartReason::NoBetterMatchExpected)
    );
}

#[test]
fn l4_arrivals_after_the_limit_are_not_waited_for() {
    let waiting = crowd("here", 8, 0, &["hockey"]);
    for (arrival, holds) in [(10_000, true), (10_001, false)] {
        let mut planner = planner(&[even("hockey", 4, 6)], hold(10_000, 0));
        let coming = crowd("coming", 4, arrival, &["hockey"]);
        let plan = planner.decide(&waiting, &coming, 4_000).unwrap();
        if holds {
            assert_eq!(held(&plan, "hockey").0, arrival);
        } else {
            assert_eq!(started(&plan, "hockey").1, StartReason::HoldLimitReached);
        }
    }
}

#[test]
fn l4_players_who_never_arrive_cannot_extend_a_hold() {
    // Each second the host still expects four players in two seconds, new
    // names every time, while a newcomer changes the best match.
    for max_hold in [0, 1, 7_000, 30_000] {
        let mut planner = planner(&[even("hockey", 4, 6)], hold(max_hold, 0));
        let mut waiting = crowd("here", 8, 5_000, &["hockey"]);
        let mut now = 5_000;
        loop {
            let names = format!("ghost{now}-");
            let coming = crowd(&names, 4, now + 2_000, &["hockey"]);
            let plan = planner.decide(&waiting, &coming, now).unwrap();
            match plan.decision("hockey").unwrap() {
                Decision::Start { .. } => break,
                Decision::Hold { until_ms, .. } => {
                    assert!(*until_ms <= 5_000 + max_hold && *until_ms > now);
                }
                other => panic!("{other:?}"),
            }
            now += 1_000;
            if now == 7_000 {
                waiting.push(entry("newcomer", 1300, now, &["hockey"]));
            }
            assert!(now <= 5_000 + max_hold, "held past the limit");
        }
    }
}

#[test]
fn l4_the_limit_counts_from_when_a_match_became_possible() {
    // The host asks late: the players had all joined at 0.
    let waiting = crowd("here", 8, 0, &["hockey"]);
    let coming = crowd("coming", 4, 31_000, &["hockey"]);
    let mut late = planner(&[even("hockey", 4, 6)], hold(20_000, 0));
    let plan = late.decide(&waiting, &coming, 30_000).unwrap();
    assert_eq!(started(&plan, "hockey").1, StartReason::HoldLimitReached);
    // A break in which no match is possible starts a new count.
    let mut fresh = planner(&[even("hockey", 4, 6)], hold(20_000, 0));
    fresh
        .decide(&waiting, &crowd("ghost", 4, 5_000, &["hockey"]), 0)
        .unwrap();
    assert_eq!(fresh.possible_since("hockey"), Some(0));
    fresh.decide(&waiting[..7], &[], 25_000).unwrap();
    assert_eq!(fresh.possible_since("hockey"), None);
    let mut again = waiting[..7].to_vec();
    again.push(entry("newcomer", 1000, 30_000, &["hockey"]));
    let plan = fresh.decide(&again, &coming, 30_000).unwrap();
    assert_eq!(held(&plan, "hockey").0, 31_000);
}

#[test]
fn l4_an_unfinished_search_does_not_reset_the_count() {
    let strict = even("big", 10, 11).with_balance_limit(RelaxingLimit::fixed(0));
    let limit = SearchLimit::new(400).unwrap();
    let mut planner = Planner::new(vec![strict], hold(10_000, 0), limit).unwrap();
    let mut waiting = crowd("here", 20, 100, &["big"]);
    let coming = crowd("coming", 2, 9_000, &["big"]);
    let plan = planner.decide(&waiting, &coming, 100).unwrap();
    assert_eq!(held(&plan, "big").0, 9_000);
    assert_eq!(planner.possible_since("big"), Some(100));
    // One odd rating makes an even match impossible, but showing that takes far
    // more than 400 steps.
    waiting[0] = entry("here0", 1001, 100, &["big"]);
    let plan = planner.decide(&waiting, &coming, 5_000).unwrap();
    let decision = &plan.decisions[0];
    assert_eq!(decision.search.method, SearchMethod::Bounded);
    assert_eq!(
        decision.decision,
        Decision::NoMatch(NoMatchReason::SearchLimitReached)
    );
    assert_eq!(planner.possible_since("big"), Some(100));
}

#[test]
fn l5_no_player_is_in_two_matches() {
    // Everyone wants everything; the larger match goes first.
    let formats = [even("duel", 1, 1), even("team", 4, 4)];
    let mut off = planner(&formats, LookAhead::OFF);
    let waiting = crowd("p", 9, 0, &["duel", "team"]);
    let plan = off.decide(&waiting, &[], 0).unwrap();
    assert_eq!(started(&plan, "team").0.players, 8);
    assert_eq!(
        plan.decision("duel"),
        Some(&Decision::NoMatch(NoMatchReason::PlayersTaken {
            format: "team".into()
        }))
    );
    // One more player leaves two for a duel.
    let waiting = crowd("p", 10, 0, &["duel", "team"]);
    let plan = off.decide(&waiting, &[], 0).unwrap();
    let players: Vec<&str> = plan.starts().flat_map(|m| m.player_ids()).collect();
    assert_eq!(players.len(), 10);
    assert_eq!(players.iter().collect::<BTreeSet<_>>().len(), 10);
}

#[test]
fn l5_a_held_match_keeps_its_players() {
    let formats = [even("duel", 1, 1), even("hockey", 4, 6)];
    let mut planner = planner(&formats, hold(10_000, 0));
    let waiting = crowd("p", 8, 0, &["duel", "hockey"]);
    let coming = crowd("coming", 4, 3_000, &["hockey"]);
    let plan = planner.decide(&waiting, &coming, 0).unwrap();
    assert_eq!(held(&plan, "hockey").0, 3_000);
    assert_eq!(
        held(&plan, "duel"),
        (
            3_000,
            &HoldReason::KeptFor {
                format: "hockey".into()
            }
        )
    );
}

#[test]
fn l6_a_nearly_full_format_keeps_its_players_for_a_limited_time() {
    let formats = [even("duel", 1, 1), even("team", 4, 4)];
    let mut waiting = crowd("both", 2, 1_000, &["duel", "team"]);
    waiting.extend(crowd("team", 5, 1_000, &["team"]));
    let mut planner = planner(&formats, keep(1, 8_000));
    for now in [1_000, 5_000, 8_999] {
        let plan = planner.decide(&waiting, &[], now).unwrap();
        let kept = HoldReason::KeptFor {
            format: "team".into(),
        };
        assert_eq!(held(&plan, "duel"), (9_000, &kept));
        assert!(matches!(
            plan.decision("team"),
            Some(Decision::NoMatch(NoMatchReason::NotEnoughPlayers {
                waiting: 7,
                needed: 8
            }))
        ));
    }
    let plan = planner.decide(&waiting, &[], 9_000).unwrap();
    assert_eq!(started(&plan, "duel").0.players, 2);
}

#[test]
fn l6_how_near_is_set_by_the_host_and_others_play_on() {
    let formats = [even("duel", 1, 1), even("team", 4, 4)];
    let mut waiting = crowd("both", 2, 0, &["duel", "team"]);
    waiting.extend(crowd("team", 4, 0, &["team"]));
    // Two are missing.
    let plan = planner(&formats, keep(1, 8_000))
        .decide(&waiting, &[], 0)
        .unwrap();
    assert_eq!(started(&plan, "duel").0.players, 2);
    let plan = planner(&formats, keep(2, 8_000))
        .decide(&waiting, &[], 0)
        .unwrap();
    assert_eq!(held(&plan, "duel").0, 8_000);
    let plan = planner(&formats, keep(2, 0))
        .decide(&waiting, &[], 0)
        .unwrap();
    assert_eq!(started(&plan, "duel").0.players, 2);
    // Players who only want a duel are not kept from it.
    waiting.extend(crowd("duel", 2, 5, &["duel"]));
    let plan = planner(&formats, keep(2, 8_000))
        .decide(&waiting, &[], 5)
        .unwrap();
    let ids: Vec<&str> = started(&plan, "duel").0.player_ids().collect();
    assert_eq!(ids, ["duel0", "duel1"]);
}

/// A random queue for three formats of different sizes.
fn random_entry(rng: &mut Rng, id: &str, at: u64) -> Entry {
    let size = [1, 1, 1, 2][rng.below(4) as usize];
    let members = (0..size)
        .map(|i| Player::new(&format!("{id}.{i}"), 900 + rng.below(200) as i32))
        .collect();
    let mut formats: Vec<&str> = ["duel", "pairs", "team"]
        .into_iter()
        .filter(|_| rng.below(2) == 0)
        .collect();
    if formats.is_empty() {
        formats.push("pairs");
    }
    Entry::new(Group::new(id, members, at).unwrap(), &formats)
}

fn three_formats() -> [Format; 3] {
    let limit = RelaxingLimit::new(20, 10, 80).unwrap();
    [
        even("duel", 1, 1).with_balance_limit(limit),
        even("pairs", 2, 3),
        even("team", 4, 5).with_balance_limit(limit),
    ]
}

/// Nobody twice, everyone in a format they asked for, matches from the queue.
fn check_plan(plan: &Plan, waiting: &[Entry]) {
    let mut seen = BTreeSet::new();
    for decision in &plan.decisions {
        let found = match &decision.decision {
            Decision::Start { found, .. } => found,
            Decision::Hold {
                possible_now: Some(found),
                ..
            } => found,
            _ => continue,
        };
        for id in found.group_ids() {
            let entry = waiting.iter().find(|e| e.group.id() == id).unwrap();
            assert!(entry.formats.contains(&decision.format));
        }
        for id in found.player_ids() {
            assert!(seen.insert(id.to_string()), "{id} is proposed twice");
        }
    }
    assert!(plan.work.steps <= plan.work.limit);
    assert!(plan.work.arrangements <= plan.work.steps);
}

#[test]
fn l4_l5_l6_hold_in_a_long_random_run() {
    let formats = three_formats();
    let mut holds = 0;
    let mut starts = 0;
    for seed in 1..=12 {
        let mut rng = Rng(0xabc0 + seed);
        // From always patient to far longer than any wait here.
        let formats = formats
            .clone()
            .map(|f| f.with_patience_ms(rng.below(30) * 5_000));
        let (max_hold_ms, max_keep_ms) = (rng.below(12) * 1_000, rng.below(12) * 1_000);
        let longest = max_hold_ms.max(max_keep_ms);
        let mut planner = planner(
            &formats,
            LookAhead {
                hold: Some(HoldPolicy {
                    max_hold_ms,
                    min_balance_gain: 5,
                }),
                keep: Some(KeepPolicy {
                    max_missing: 3,
                    max_keep_ms,
                }),
            },
        );
        let mut waiting: Vec<Entry> = Vec::new();
        // Measured by the test itself: since when a match has been possible.
        let mut possible: BTreeMap<&str, u64> = BTreeMap::new();
        for tick in 0..150 {
            let now = 10_000 + tick * 1_000;
            if rng.below(3) == 0 {
                waiting.push(random_entry(&mut rng, &format!("g{tick}"), now));
            }
            if rng.below(15) == 0 && !waiting.is_empty() {
                let at = rng.below(waiting.len() as u64) as usize;
                waiting.remove(at);
            }
            // None of these ever arrive.
            let coming: Vec<Entry> = (0..rng.below(4))
                .map(|i| {
                    let at = now + 500 + rng.below(4_000);
                    random_entry(&mut rng, &format!("ghost{tick}-{i}"), at)
                })
                .collect();
            loop {
                for format in &formats {
                    let own: Vec<Group> = waiting
                        .iter()
                        .filter(|e| e.formats.iter().any(|f| f == format.name()))
                        .map(|e| e.group.clone())
                        .collect();
                    let alone = form_match(format, &own, now, SearchLimit::default()).unwrap();
                    match alone.outcome {
                        Outcome::Match(_) => {
                            possible.entry(format.name()).or_insert(now);
                        }
                        Outcome::NoMatch(_) => {
                            possible.remove(format.name());
                        }
                    }
                }
                let plan = planner.decide(&waiting, &coming, now).unwrap();
                check_plan(&plan, &waiting);
                for decision in &plan.decisions {
                    if let Decision::Hold { until_ms, .. } = &decision.decision {
                        holds += 1;
                        let since = possible[decision.format.as_str()];
                        assert!(*until_ms > now);
                        assert!(
                            *until_ms <= since + longest,
                            "{} possible since {since}, held at {now} until {until_ms}",
                            decision.format
                        );
                    }
                }
                let gone: BTreeSet<String> = plan
                    .starts()
                    .flat_map(|m| m.group_ids().map(str::to_string))
                    .collect();
                if gone.is_empty() {
                    break;
                }
                starts += plan.starts().count();
                waiting.retain(|e| !gone.contains(e.group.id()));
            }
        }
    }
    println!("{holds} holds, {starts} starts");
    assert!(holds > 50 && starts > 50);
}

#[test]
fn l5_input_order_never_matters() {
    let mut rng = Rng(0xdef1);
    let look_ahead = LookAhead {
        keep: keep(2, 9_000).keep,
        ..hold(9_000, 3)
    };
    for case in 0..60 {
        let mut formats = three_formats().to_vec();
        let mut waiting: Vec<Entry> = (0..12)
            .map(|i| {
                let at = 10_000 + rng.below(4) * 1_000;
                random_entry(&mut rng, &format!("g{case}-{i}"), at)
            })
            .collect();
        let mut coming: Vec<Entry> = (0..4)
            .map(|i| {
                let at = 14_000 + rng.below(4) * 1_000;
                random_entry(&mut rng, &format!("c{case}-{i}"), at)
            })
            .collect();
        let first = planner(&formats, look_ahead)
            .decide(&waiting, &coming, 13_000)
            .unwrap();
        for _ in 0..3 {
            rng.shuffle(&mut formats);
            rng.shuffle(&mut waiting);
            rng.shuffle(&mut coming);
            for entry in waiting.iter_mut().chain(&mut coming) {
                rng.shuffle(&mut entry.formats);
            }
            let again = planner(&formats, look_ahead)
                .decide(&waiting, &coming, 13_000)
                .unwrap();
            assert_eq!(again, first);
        }
    }
}

#[test]
fn l7_without_look_ahead_the_answer_is_that_of_form_match() {
    let mut rng = Rng(0xfeed);
    for case in 0..200 {
        for format in three_formats() {
            let name = format.name().to_string();
            let waiting: Vec<Entry> = (0..rng.below(12))
                .map(|i| {
                    let at = rng.below(9_000);
                    let entry = random_entry(&mut rng, &format!("g{case}-{i}"), at);
                    Entry::new(entry.group, &[&name])
                })
                .collect();
            let coming = crowd("coming", 6, 11_000, &[&name]);
            let groups: Vec<Group> = waiting.iter().map(|e| e.group.clone()).collect();
            let alone = form_match(&format, &groups, 10_000, SearchLimit::default()).unwrap();
            let plan = planner(&[format], LookAhead::default())
                .decide(&waiting, &coming, 10_000)
                .unwrap();
            let decision = &plan.decisions[0];
            assert_eq!(decision.search, alone.search);
            assert_eq!(decision.too_large, alone.too_large);
            match (&decision.decision, alone.outcome) {
                (Decision::Start { found, reason }, Outcome::Match(expected)) => {
                    assert_eq!(found, &expected);
                    assert_eq!(*reason, StartReason::LookAheadOff);
                }
                (Decision::NoMatch(reason), Outcome::NoMatch(expected)) => {
                    assert_eq!(reason, &expected);
                }
                other => panic!("{other:?}"),
            }
        }
    }
}

#[test]
fn expected_players_who_are_already_here_or_overdue_are_ignored() {
    let waiting = crowd("p", 8, 0, &["hockey"]);
    let mut planner = planner(&[even("hockey", 4, 6)], hold(50_000, 0));
    // Overdue.
    let plan = planner
        .decide(&waiting, &crowd("late", 4, 1_000, &["hockey"]), 1_000)
        .unwrap();
    assert_eq!(started(&plan, "hockey").1, StartReason::NobodyExpected);
    // Already waiting, once under the group's id and once inside a group.
    let inside = Group::new("friends", vec![Player::new("p1", 1000)], 2_000).unwrap();
    let coming = [
        entry("p0", 1000, 2_000, &["hockey"]),
        Entry::new(inside, &["hockey"]),
    ];
    let plan = planner.decide(&waiting, &coming, 1_000).unwrap();
    assert_eq!(started(&plan, "hockey").1, StartReason::NobodyExpected);
}

#[test]
fn refused_requests_change_nothing() {
    assert_eq!(
        Planner::new(vec![], LookAhead::OFF, SearchLimit::default()).unwrap_err(),
        FormationError::FormatCount { formats: 0 }
    );
    let many: Vec<Format> = (0..=MAX_FORMATS)
        .map(|i| even(&format!("f{i}"), 1, 1))
        .collect();
    assert_eq!(
        Planner::new(many, LookAhead::OFF, SearchLimit::default()).unwrap_err(),
        FormationError::FormatCount {
            formats: MAX_FORMATS + 1
        }
    );
    let twice = vec![even("duel", 1, 1), even("duel", 1, 2)];
    assert_eq!(
        Planner::new(twice, LookAhead::OFF, SearchLimit::default()).unwrap_err(),
        FormationError::DuplicateFormat("duel".into())
    );

    let mut planner = planner(&[even("duel", 1, 1)], hold(1_000, 0));
    let waiting = [
        entry("p0", 1000, 0, &["duel"]),
        entry("p1", 1100, 0, &["duel"]),
    ];
    let coming = [entry("coming", 1000, 600, &["duel"])];
    planner.decide(&waiting, &coming, 500).unwrap();
    let since = planner.possible_since("duel");
    assert_eq!(since, Some(0));
    let refusals = [
        (
            planner.decide(&waiting, &[], 499),
            FormationError::TimeWentBack { previous_ms: 500 },
        ),
        (
            planner.decide(&[entry("a", 0, 0, &["golf"])], &[], 900),
            FormationError::UnknownFormat {
                group: "a".into(),
                format: "golf".into(),
            },
        ),
        (
            planner.decide(&[entry("a", 0, 0, &[])], &[], 900),
            FormationError::NoFormat("a".into()),
        ),
        (
            planner.decide(&[entry("a", 0, 901, &["duel"])], &[], 900),
            FormationError::JoinedInFuture("a".into()),
        ),
        (
            planner.decide(&waiting, &[waiting[0].clone(), waiting[0].clone()], 900),
            FormationError::DuplicateGroup("p0".into()),
        ),
    ];
    for (result, error) in refusals {
        assert_eq!(result.unwrap_err(), error);
    }
    assert_eq!(planner.possible_since("duel"), since);
    planner.decide(&waiting, &[], 500).unwrap();
}

#[test]
fn extreme_times_and_policies_do_not_overflow() {
    let look_ahead = LookAhead {
        hold: Some(HoldPolicy {
            max_hold_ms: u64::MAX,
            min_balance_gain: u32::MAX,
        }),
        keep: Some(KeepPolicy {
            max_missing: usize::MAX,
            max_keep_ms: u64::MAX,
        }),
    };
    let formats = [even("duel", 1, 1), even("team", 4, 5)];
    let mut planner = planner(&formats, look_ahead);
    let start = u64::MAX - 10;
    let waiting: Vec<Entry> = (0..6)
        .map(|i| {
            let rating = if i % 2 == 0 { i32::MIN } else { i32::MAX };
            entry(&format!("p{i}"), rating, start, &["duel", "team"])
        })
        .collect();
    let coming = crowd("coming", 4, u64::MAX, &["duel", "team"]);
    for now in start..=u64::MAX {
        let plan = planner.decide(&waiting, &coming, now).unwrap();
        check_plan(&plan, &waiting);
    }
}

#[test]
fn m8_patience_counts_when_formats_compete() {
    // Two who only want a duel, or who want both, against a fuller team match.
    let formats = [
        even("duel", 1, 1).with_patience_ms(10_000),
        even("team", 4, 4).with_patience_ms(50_000),
    ];
    let mut waiting = vec![entry("old", 1000, 0, &["duel"])];
    waiting.extend(crowd("both", 8, 5_000, &["duel", "team"]));
    let mut planner = planner(&formats, LookAhead::OFF);
    let plan = planner.decide(&waiting, &[], 9_999).unwrap();
    assert_eq!(started(&plan, "team").0.players, 8);
    let plan = planner.decide(&waiting, &[], 10_000).unwrap();
    assert!(started(&plan, "duel").0.group_ids().any(|id| id == "old"));
    assert_eq!(
        plan.decision("team"),
        Some(&Decision::NoMatch(NoMatchReason::PlayersTaken {
            format: "duel".into()
        }))
    );
    // Two more, and both can start: the patient one is listed first.
    waiting.extend(crowd("more", 2, 6_000, &["duel", "team"]));
    let plan = planner.decide(&waiting, &[], 10_001).unwrap();
    let order: Vec<&str> = plan.starts().map(|m| m.format.as_str()).collect();
    assert_eq!(order, ["duel", "team"]);
    // Both out of patience: the longer wait first, whatever the size.
    waiting[0] = entry("old", 1000, 7_000, &["duel"]);
    waiting.truncate(9);
    let plan = planner.decide(&waiting, &[], 60_000).unwrap();
    assert_eq!(started(&plan, "team").0.players, 8);
}

#[test]
fn m8_a_match_for_a_patient_group_is_never_held() {
    let formats = [even("hockey", 4, 6).with_patience_ms(5_000)];
    let waiting = crowd("here", 8, 0, &["hockey"]);
    for (now, arrival, holds) in [
        (0, 5_000, true),
        (0, 5_001, false),
        (4_999, 5_000, true),
        (5_000, 5_500, false),
    ] {
        let coming = crowd("coming", 4, arrival, &["hockey"]);
        let plan = planner(&formats, hold(60_000, 0))
            .decide(&waiting, &coming, now)
            .unwrap();
        if holds {
            assert_eq!(held(&plan, "hockey").0, arrival);
        } else {
            let reason = started(&plan, "hockey").1;
            assert_eq!(reason == StartReason::OutOfPatience, now == 5_000);
        }
    }
}

#[test]
fn m8_the_host_is_asked_again_when_somebody_runs_out_of_patience() {
    // The trio is passed over while pairs make four against four, and a hold
    // for more pairs must not run past its patience.
    let formats = [even("hockey", 3, 5).with_patience_ms(10_000)];
    let trio = |id: &str, at| {
        let members = (0..3)
            .map(|i| Player::new(&format!("{id}.{i}"), 1000))
            .collect();
        Entry::new(Group::new(id, members, at).unwrap(), &["hockey"])
    };
    let mut waiting = vec![trio("trio-a", 0), trio("trio-b", 0)];
    for i in 0..4 {
        let members = (0..2)
            .map(|m| Player::new(&format!("pair{i}.{m}"), 1000))
            .collect();
        let pair = Group::new(&format!("pair{i}"), members, 6_000).unwrap();
        waiting.push(Entry::new(pair, &["hockey"]));
    }
    let coming = crowd("coming", 2, 12_000, &["hockey"]);
    let mut planner = planner(&formats, hold(60_000, 0));
    waiting.truncate(6);
    let plan = planner.decide(&waiting[2..], &coming, 8_000).unwrap();
    assert_eq!(held(&plan, "hockey").0, 12_000);
    // The same with a patient-soon solo who fits no match of pairs.
    waiting.push(entry("alone", 1000, 1_000, &["hockey"]));
    let plan = planner.decide(&waiting[2..], &coming, 8_000).unwrap();
    assert_eq!(held(&plan, "hockey").0, 11_000);
}

/// A patient player who only wants duels meets a stream of partners who are
/// always about to be used, kept or held for something larger.
#[test]
fn m8_restarting_holds_and_keeps_cannot_pass_a_group_over_forever() {
    for (hold_ms, keep_ms) in [(0, 20_000), (20_000, 0), (20_000, 20_000)] {
        let look_ahead = LookAhead {
            hold: Some(HoldPolicy {
                max_hold_ms: hold_ms,
                min_balance_gain: 0,
            }),
            keep: Some(KeepPolicy {
                max_missing: 7,
                max_keep_ms: keep_ms,
            }),
        };
        let formats = [
            even("duel", 1, 1).with_patience_ms(60_000),
            even("team", 4, 4),
        ];
        let mut planner = planner(&formats, look_ahead);
        let old = entry("old", 1000, 0, &["duel"]);
        let mut served = None;
        for round in 0..200 {
            let now = 5_000 + round * 5_000;
            // A new partner each time; the one before has given up, so the
            // hold and the keep start again.
            let partner = entry(&format!("p{round}"), 1200, now, &["duel", "team"]);
            let waiting = [old.clone(), partner];
            let better = [entry(&format!("x{round}"), 1100, now + 1_000, &["duel"])];
            let plan = planner.decide(&waiting, &better, now).unwrap();
            if plan.starts().count() > 0 {
                served = Some(now);
                break;
            }
            planner.decide(&waiting[..1], &[], now + 1).unwrap();
        }
        println!("hold {hold_ms}, keep {keep_ms}: served at {served:?}");
        assert_eq!(served, Some(60_000));
    }
}

#[test]
fn m8_the_longest_wait_stays_bounded_with_three_formats_and_look_ahead() {
    // Two hours, one start every ten seconds, the first the plan lists.
    let look_ahead = LookAhead {
        hold: hold(15_000, 5).hold,
        keep: keep(3, 15_000).keep,
    };
    let run = |formats: &[Format], seed: u64| {
        let mut rng = Rng(0xfa1e + seed);
        let mut planner = planner(formats, look_ahead);
        let mut waiting: Vec<Entry> = Vec::new();
        let (mut longest, mut starts) = (0, 0);
        for tick in 1..=720 {
            let now = tick * 10_000;
            for i in 0..rng.below(5) {
                let entry = random_entry(&mut rng, &format!("g{tick}-{i}"), now);
                // A pair that only wants a duel is reported as too large.
                if entry.group.members().len() == 1 || entry.formats != ["duel"] {
                    waiting.push(entry);
                }
            }
            let ghosts: Vec<Entry> = (0..3)
                .map(|i| random_entry(&mut rng, &format!("ghost{tick}-{i}"), now + 3_000))
                .collect();
            let plan = planner.decide(&waiting, &ghosts, now).unwrap();
            check_plan(&plan, &waiting);
            if let Some(found) = plan.starts().next() {
                longest = longest.max(found.longest_wait_ms);
                starts += 1;
                let gone: BTreeSet<&str> = found.group_ids().collect();
                waiting.retain(|e| !gone.contains(e.group.id()));
            }
        }
        let left = waiting
            .iter()
            .map(|e| 7_200_000 - e.group.joined_ms())
            .max();
        (longest.max(left.unwrap_or(0)), starts)
    };
    let patient = three_formats().map(|f| f.with_patience_ms(60_000));
    let off = three_formats().map(Format::without_patience);
    for seed in 1..=4 {
        let (with, starts) = run(&patient, seed);
        let (without, _) = run(&off, seed);
        println!(
            "seed {seed}: longest wait {} s with patience, {} s without, {starts} starts",
            with / 1000,
            without / 1000
        );
        assert!(with <= 600_000, "waited {with} ms");
    }
}

#[test]
fn m8_two_duelists_are_served_although_team_matches_are_always_fuller() {
    // Eight new team players and one start each minute.
    let run = |duel: Format| -> Option<u64> {
        let formats = [duel, even("team", 4, 4)];
        let mut planner = planner(&formats, LookAhead::OFF);
        let mut waiting = crowd("duelist", 2, 0, &["duel"]);
        for minute in 0..240 {
            let now = minute * 60_000;
            waiting.extend(crowd(&format!("t{minute}-"), 8, now, &["duel", "team"]));
            let plan = planner.decide(&waiting, &[], now).unwrap();
            let found = plan.starts().next().unwrap();
            if found.format == "duel" {
                assert!(found.group_ids().all(|id| id.starts_with("duelist")));
                return Some(now);
            }
            let gone: BTreeSet<&str> = found.group_ids().collect();
            waiting.retain(|e| !gone.contains(e.group.id()));
        }
        None
    };
    assert_eq!(run(even("duel", 1, 1)), Some(120_000));
    assert_eq!(run(even("duel", 1, 1).without_patience()), None);
}

#[test]
fn a_format_can_be_added_later_without_moving_the_clocks_of_others() {
    let mut planner = Planner::new(
        vec![even("squad", 1, 2)],
        hold(5_000, 0),
        SearchLimit::default(),
    )
    .unwrap();
    let waiting = crowd("p", 2, 0, &["squad"]);
    let late = crowd("late", 2, 3_000, &["squad"]);
    planner.decide(&waiting, &late, 1_000).unwrap();
    let since = planner.possible_since("squad");
    assert_eq!(since, Some(0));
    planner.add_format(even("duel", 1, 1)).unwrap();
    planner.add_format(even("zone", 1, 1)).unwrap();
    assert_eq!(planner.possible_since("squad"), since);
    assert_eq!(planner.possible_since("duel"), None);
    let names: Vec<&str> = planner.formats().iter().map(Format::name).collect();
    assert_eq!(names, ["duel", "squad", "zone"]);
    assert_eq!(
        planner.add_format(even("squad", 1, 1)),
        Err(FormationError::DuplicateFormat("squad".into()))
    );
}
