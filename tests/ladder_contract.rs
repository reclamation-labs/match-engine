//! Ladders: reports, corrections, ranks, boards, seasons and saving.
use match_engine::ladder::{
    Ladder, LadderError, LadderRules, Order, Pilot, Rank, Report, Standing,
};
use match_engine::ratings::Ranking;
use match_engine::skill::{Elo, Mmr, Outcome, Skill, System, Teammates};

const DAY: u64 = 86_400_000;

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n
    }
}

fn won(side: usize) -> Ranking {
    Ranking::winner(side, 2).unwrap()
}

fn duel(id: &str, at_ms: u64, winner: &str, loser: &str) -> Report {
    let sides = vec![vec![Pilot::new(winner)], vec![Pilot::new(loser)]];
    Report::new(id, at_ms, sides, won(0))
}

fn ladder(mmr: Mmr) -> Ladder {
    Ladder::new(LadderRules::new(mmr)).unwrap()
}

/// A season of 3v3 with everything that can be in a report.
fn season(rng: &mut Rng, count: u64) -> Vec<Report> {
    (0..count)
        .map(|n| {
            let mut pool: Vec<u64> = (0..12).collect();
            for i in 0..6 {
                pool.swap(i, i + rng.below(12 - i as u64) as usize);
            }
            let pilot = |p: &u64| {
                let mut pilot = Pilot::new(&format!("pilot-{p}"));
                pilot.performance = Some((p + 1) as f64);
                pilot
            };
            let sides = pool[..6]
                .chunks(3)
                .map(|s| s.iter().map(pilot).collect())
                .collect();
            let ranking = Ranking::from_places(&[1 + rng.below(2) as u32, 1 + rng.below(2) as u32]);
            Report::new(&format!("m{n}"), n * DAY / 4, sides, ranking.unwrap())
                .with_margin(rng.below(5) as f64 / 4.0)
                .with_stake([1.0, 0.5, 0.0][rng.below(3) as usize])
        })
        .collect()
}

fn same(a: &Ladder, b: &Ladder) {
    assert!(a.standings().eq(b.standings()));
}

#[test]
fn records_streaks_and_pairs() {
    let mut l = ladder(Mmr::glicko());
    for (n, (w, x)) in [("a", "b"), ("a", "c"), ("b", "a"), ("a", "b")]
        .iter()
        .enumerate()
    {
        l.record(duel(&format!("m{n}"), n as u64, w, x)).unwrap();
    }
    let a = l.standing("a").unwrap();
    assert_eq!((a.record.wins, a.record.losses, a.streak), (3, 1, 1));
    assert_eq!(l.standing("b").unwrap().streak, -1);
    let pair = l.pair("a", "b");
    assert_eq!((pair.against.wins, pair.against.losses), (2, 1));
    assert_eq!(pair.together.matches(), 0);
    // A tie is a draw for both.
    let sides = vec![vec![Pilot::new("a")], vec![Pilot::new("b")]];
    l.record(Report::new("tie", 9, sides, Ranking::draw(2).unwrap()))
        .unwrap();
    assert_eq!(l.standing("a").unwrap().record.draws, 1);
    assert_eq!(l.standing("a").unwrap().streak, 0);
}

#[test]
fn a_match_counts_once_and_a_bad_report_changes_nothing() {
    let mut l = ladder(Mmr::openskill());
    l.record(duel("m", 5, "a", "b")).unwrap();
    let before = l.clone();
    assert_eq!(
        l.record(duel("m", 6, "a", "b")),
        Err(LadderError::AlreadyCounted)
    );
    for bad in [
        duel("", 6, "a", "b"),
        duel("x", 6, "a", "a"),
        duel("x", 6, "a\t", "b"),
        duel("x", 6, "a", "b").with_margin(2.0),
        Report::new("x", 6, vec![vec![Pilot::new("a")]], won(0)),
    ] {
        assert_eq!(l.record(bad), Err(LadderError::Invalid));
    }
    assert_eq!(l.take_back("nothing"), Err(LadderError::UnknownMatch));
    same(&l, &before);
}

#[test]
fn a_match_without_a_stake_is_kept_and_moves_nothing() {
    let mut l = ladder(Mmr::glicko());
    let receipt = l.record(duel("bots", 1, "a", "b").with_stake(0.0)).unwrap();
    assert_eq!(receipt.sides[0][0].before, receipt.sides[0][0].after);
    assert!(l.standing("a").is_none());
    assert_eq!(l.matches().count(), 1);
}

#[test]
fn reports_in_any_order_give_the_same_ladder() {
    let mut rng = Rng(5);
    for mmr in [
        Mmr::elo(),
        Mmr::glicko().with_margin(0.5),
        Mmr::openskill().with_teammates(Teammates::default()),
    ] {
        let reports = season(&mut rng, 60);
        let mut in_order = ladder(mmr);
        for r in &reports {
            in_order.record(r.clone()).unwrap();
        }
        let mut mixed = ladder(mmr);
        let mut left = reports.clone();
        while !left.is_empty() {
            let next = left.remove(rng.below(left.len() as u64) as usize);
            mixed.record(next).unwrap();
        }
        same(&in_order, &mixed);
    }
}

#[test]
fn a_match_taken_back_or_corrected_leaves_no_trace() {
    let mut rng = Rng(8);
    let reports = season(&mut rng, 40);
    let play = |reports: &[Report]| {
        let mut l = ladder(Mmr::openskill().with_margin(0.5));
        for r in reports {
            l.record(r.clone()).unwrap();
        }
        l
    };
    let mut l = play(&reports);
    let taken = l.take_back("m17").unwrap();
    let without: Vec<Report> = reports.iter().filter(|r| r.id != "m17").cloned().collect();
    same(&l, &play(&without));
    l.record(taken).unwrap();
    same(&l, &play(&reports));

    let mut other = reports.clone();
    other[20].outcome = Outcome::new(won(1));
    l.correct("m20", Outcome::new(won(1))).unwrap();
    same(&l, &play(&other));
    assert_eq!(
        l.correct("m20", Outcome::new(Ranking::draw(3).unwrap())),
        Err(LadderError::Invalid)
    );
    same(&l, &play(&other));
}

#[test]
fn new_rules_work_out_the_past() {
    let mut rng = Rng(13);
    let mut l = ladder(Mmr::elo());
    let mut other = ladder(Mmr::openskill());
    for r in season(&mut rng, 40) {
        l.record(r.clone()).unwrap();
        other.record(r).unwrap();
    }
    l.set_rules(LadderRules::new(Mmr::openskill())).unwrap();
    same(&l, &other);
    let before = l.clone();
    let broken = LadderRules::new(Mmr::elo().with_margin(-1.0));
    assert_eq!(l.set_rules(broken), Err(LadderError::Invalid));
    same(&l, &before);
}

#[test]
fn text_brings_everything_back() {
    let mut rng = Rng(21);
    let mut l = ladder(Mmr::glicko().with_margin(0.5));
    let known = Skill {
        rating: 1712.25,
        uncertainty: 81.5,
        matches: 44,
    };
    l.seed(0, "old hand", known).unwrap();
    for r in season(&mut rng, 30) {
        l.record(r).unwrap();
    }
    l.new_season(3 * DAY, 0.5).unwrap();
    l.record(duel("last", 90 * DAY, "old hand", "pilot-3"))
        .unwrap();
    let text = l.to_text();
    let back = Ladder::from_text(&text, l.rules().clone()).unwrap();
    same(&l, &back);
    assert_eq!(back.to_text(), text);

    // Not a line may be broken and go unnoticed.
    let unreadable = |text: &str| {
        let found = Ladder::from_text(text, l.rules().clone());
        assert!(
            matches!(found, Err(LadderError::Unreadable { .. })),
            "{text:?}"
        );
    };
    unreadable("");
    unreadable("ladder 2\n");
    for (at, line) in text.lines().enumerate().skip(1) {
        let cut: Vec<&str> = text.lines().collect();
        let mut cut: Vec<String> = cut.iter().map(|l| l.to_string()).collect();
        cut[at] = line.rsplit_once('\t').unwrap().0.to_string();
        let found = Ladder::from_text(&cut.join("\n"), l.rules().clone());
        assert_eq!(found.err(), Some(LadderError::Unreadable { line: at + 1 }));
    }
    unreadable("ladder 1\nseed\t1\ta\tNaN\t50\t3");
    unreadable("ladder 1\nseason\t1\t2");
    unreadable("ladder 1\nseason\t5\t1\nseason\t4\t1");
}

#[test]
fn placement_matches_ranks_and_boards() {
    let mut l = ladder(Mmr::openskill());
    for n in 0..12 {
        // Everybody meets everybody in turns, and the better one wins.
        let pairs = [("a", "b"), ("a", "c"), ("b", "c")];
        for (k, (w, x)) in pairs.iter().enumerate() {
            let at = n * DAY + k as u64;
            let receipt = l.record(duel(&format!("{n}-{k}"), at, w, x)).unwrap();
            let change = &receipt.sides[0][0];
            assert_eq!(change.rank_after.is_some(), change.after.matches >= 10);
        }
        // Two matches a day: the fifth day completes the ten.
        assert_eq!(l.board(0).len(), if n >= 4 { 3 } else { 0 });
    }
    l.record(duel("late", 11 * DAY + 9, "new", "a")).unwrap();
    let board = l.board(0);
    let names: Vec<&str> = board.iter().map(|r| r.player).collect();
    assert_eq!(names, ["a", "b", "c"], "the newcomer is not placed yet");
    assert_eq!((board[0].place, board[0].record.wins), (1, 24));
    assert!(board.windows(2).all(|w| w[0].value > w[1].value));
    assert!(board[0].rank.is_some());
    assert!(l.board(12 * DAY).is_empty());
    // One day of it.
    let day = l.board_between(3 * DAY, 4 * DAY, 1);
    assert_eq!(day[0].record.matches(), 2);
    assert!(l.board_between(3 * DAY, 4 * DAY, 3).is_empty());
    assert!(l.standing("a").unwrap().best >= Some(board[0].value));
}

#[test]
fn equal_values_share_a_place_and_the_order_is_a_choice() {
    let mut rules = LadderRules::new(Mmr::glicko());
    rules.placement_matches = 1;
    rules.order = Order::Rating;
    rules.ranks = vec![
        Rank {
            name: "good".into(),
            from: 1500,
        },
        Rank {
            name: "other".into(),
            from: i32::MIN,
        },
    ];
    let mut l = Ladder::new(rules).unwrap();
    l.record(duel("1", 0, "a", "b")).unwrap();
    l.record(duel("2", 0, "c", "d")).unwrap();
    let board = l.board(0);
    let lines: Vec<_> = board
        .iter()
        .map(|r| (r.place, r.player, r.rank.unwrap()))
        .collect();
    assert_eq!(
        lines,
        [
            (1, "a", "good"),
            (1, "c", "good"),
            (3, "b", "other"),
            (3, "d", "other")
        ]
    );
    assert_eq!(board[0].value, board[0].skill.matchmaking());
}

#[test]
fn a_season_moves_everybody_towards_the_start() {
    for (keep, part) in [(1.0, 1.0), (0.5, 0.5), (0.0, 0.0)] {
        let mut l = ladder(Mmr::glicko());
        for n in 0..12 {
            l.record(duel(&format!("m{n}"), n, "a", "b")).unwrap();
        }
        let before = l.standing("a").unwrap().skill.rating;
        l.new_season(20, keep).unwrap();
        let a = l.standing("a").unwrap();
        assert!((a.skill.rating - 1500.0 - part * (before - 1500.0)).abs() < 1e-9);
        assert_eq!((a.skill.uncertainty, a.skill.matches), (300.0, 0));
        assert_eq!((a.record.matches(), a.best), (0, None));
        assert!(l.board(0).is_empty());
    }
    assert_eq!(
        ladder(Mmr::elo()).new_season(0, 1.5),
        Err(LadderError::Invalid)
    );
}

#[test]
fn doubt_grows_between_matches() {
    let mut l = ladder(Mmr::glicko());
    for n in 0..30 {
        l.record(duel(
            &format!("m{n}"),
            n,
            ["a", "b"][n as usize % 2],
            ["b", "a"][n as usize % 2],
        ))
        .unwrap();
    }
    let now = l.skill("a", 30);
    let later = l.skill("a", 100 * DAY);
    assert!(later.uncertainty > 1.5 * now.uncertainty);
    assert_eq!(later.rating, now.rating);
    assert_eq!(l.skill("nobody", 0), Mmr::glicko().newcomer());
}

#[test]
fn the_review_finds_the_rules_that_fit() {
    // Skill decides, and matches are many.
    let mut rng = Rng(77);
    let mut l = ladder(Mmr::glicko());
    for n in 0..1_500_u64 {
        let a = rng.below(20);
        let b = (a + 1 + rng.below(19)) % 20;
        let chance = 1.0 / (1.0 + 10_f64.powf((b as f64 - a as f64) * 40.0 / 400.0));
        let a_wins = (rng.below(1 << 40) as f64 / (1_u64 << 40) as f64) < chance;
        let (w, x) = if a_wins { (a, b) } else { (b, a) };
        l.record(duel(&format!("m{n}"), n, &w.to_string(), &x.to_string()))
            .unwrap();
    }
    let fit = l.review(&Mmr::glicko(), 300).unwrap();
    assert_eq!(fit.matches, 1_200);
    assert!(fit.loss < 0.2 && fit.favorite_won > 0.65, "{fit:?}");
    // An Elo that hardly moves knows less.
    let mut slow = match_engine::skill::Elo::default();
    (slow.k, slow.newcomer_k) = (1.0, 1.0);
    let slow = Mmr::new(match_engine::skill::System::Elo(slow));
    assert!(l.review(&slow, 300).unwrap().loss > fit.loss + 0.01);
    // It leaves the ladder alone.
    assert_eq!(
        l.standing("3").unwrap().record.matches(),
        l.standing("3").unwrap().skill.matches
    );
}

/// A skill at the edge of what is allowed makes the matches after it fail.
#[test]
fn a_change_the_past_cannot_take_changes_nothing() {
    let mut ladder = Ladder::new(LadderRules::new(Mmr::elo())).unwrap();
    let duel = |id: &str, at: u64| {
        let sides = vec![vec![Pilot::new("a")], vec![Pilot::new("b")]];
        Report::new(id, at, sides, Ranking::winner(0, 2).unwrap())
    };
    let edge = Skill {
        rating: 1e6,
        uncertainty: 0.0,
        matches: 0,
    };
    ladder.record(duel("m1", 10)).unwrap();
    ladder.record(duel("m2", 20)).unwrap();
    let (text, table) = (ladder.to_text(), all(&ladder));

    // Both at the edge: the first match lifts one of them over it.
    ladder.seed(5, "a", edge).unwrap();
    let (text_a, table_a) = (ladder.to_text(), all(&ladder));
    assert_eq!(ladder.seed(6, "b", edge), Err(LadderError::Invalid));
    assert_eq!((ladder.to_text(), all(&ladder)), (text_a, table_a));

    // The same for rules.
    let mut ladder = Ladder::from_text(&text, LadderRules::new(Mmr::elo())).unwrap();
    let over = System::Elo(Elo {
        start_rating: 1e6,
        ..Elo::default()
    });
    let rules = LadderRules::new(Mmr::new(over));
    assert_eq!(ladder.set_rules(rules), Err(LadderError::Invalid));
    assert_eq!((ladder.to_text(), all(&ladder)), (text, table));
}

fn all(ladder: &Ladder) -> Vec<(String, Standing)> {
    let own = |(name, s): (&str, &Standing)| (name.to_string(), s.clone());
    ladder.standings().map(own).collect()
}
