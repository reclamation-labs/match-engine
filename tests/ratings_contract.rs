//! The rules for rating changes, for any number and size of sides.
use match_engine::ratings::{
    InvalidRanking, Ranking, RatingModelFailure, elo, expected_score, fixed_step,
};

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n
    }
}

type Rule = fn(&[Vec<i32>], &Ranking) -> Result<Vec<Vec<i32>>, RatingModelFailure>;

fn step_ten(sides: &[Vec<i32>], ranking: &Ranking) -> Result<Vec<Vec<i32>>, RatingModelFailure> {
    fixed_step(sides, ranking, 10)
}

const RULES: [Rule; 2] = [elo, step_ten];

fn places(places: &[u32]) -> Ranking {
    Ranking::from_places(places).unwrap()
}

/// What each side gained. Every member must have gained the same.
fn gains(rule: Rule, sides: &[Vec<i32>], ranking: &Ranking) -> Vec<i64> {
    let after = rule(sides, ranking).unwrap();
    assert_eq!(after.len(), sides.len());
    sides
        .iter()
        .zip(&after)
        .map(|(before, after)| {
            assert_eq!(before.len(), after.len());
            let gain = i64::from(after[0]) - i64::from(before[0]);
            for (b, a) in before.iter().zip(after) {
                assert_eq!(i64::from(*a) - i64::from(*b), gain);
            }
            gain
        })
        .collect()
}

#[test]
fn a_ranking_keeps_only_the_order() {
    assert_eq!(places(&[1, 1, 3]), places(&[1, 1, 2]));
    assert_eq!(places(&[70, 5, 5, u32::MAX]).places(), [2, 1, 1, 3]);
    assert_eq!(places(&[0, 1]), Ranking::winner(0, 2).unwrap());
    assert_eq!(places(&[9, 9]), Ranking::draw(2).unwrap());
    assert_eq!(Ranking::winner(1, 3).unwrap().places(), [2, 1, 2]);
    assert_ne!(places(&[1, 2]), places(&[2, 1]));
}

#[test]
fn a_ranking_has_two_to_sixteen_sides() {
    for sides in [0, 1, 17, usize::MAX] {
        assert_eq!(Ranking::draw(sides), Err(InvalidRanking));
        assert_eq!(Ranking::winner(0, sides), Err(InvalidRanking));
    }
    assert_eq!(Ranking::from_places(&[1]), Err(InvalidRanking));
    assert_eq!(Ranking::from_places(&[1; 17]), Err(InvalidRanking));
    assert_eq!(Ranking::winner(2, 2), Err(InvalidRanking));
    assert!(Ranking::winner(15, 16).is_ok());
}

#[test]
fn elo_reference_cases() {
    let sides = |a: i32, b: i32| vec![vec![a], vec![b]];
    for (a, b, ranking, expected) in [
        (1000, 1000, [1, 2], [16, -16]),
        (1000, 1000, [1, 1], [0, 0]),
        (1400, 1000, [1, 2], [3, -3]),
        (1400, 1000, [2, 1], [-29, 29]),
        (1400, 1000, [1, 1], [-13, 13]),
    ] {
        assert_eq!(gains(elo, &sides(a, b), &places(&ranking)), expected);
    }
    // Worked out by hand: 16 points at stake in each pair of three sides.
    let three = vec![vec![1000], vec![1000], vec![1000]];
    assert_eq!(gains(elo, &three, &places(&[1, 2, 3])), [16, 0, -16]);
    assert_eq!(gains(elo, &three, &places(&[1, 2, 2])), [16, -8, -8]);
}

#[test]
fn elo_compares_averages() {
    let sides = vec![vec![1200, 800], vec![1000]];
    assert_eq!(gains(elo, &sides, &places(&[1, 2])), [16, -16]);
    assert_eq!(expected_score(&[1200, 800], &[1000]), Ok(0.5));
    let favourite = expected_score(&[1400, 1400, 1400], &[1000]).unwrap();
    assert!((favourite - 10.0 / 11.0).abs() < 1e-12);
    assert_eq!(expected_score(&[], &[1000]), Err(RatingModelFailure));
    assert_eq!(expected_score(&[0; 33], &[1000]), Err(RatingModelFailure));
}

#[test]
fn elo_is_symmetric_and_conserves_points_over_all_gaps() {
    for gap in -1000..=1000 {
        for ranking in [[1, 2], [1, 1], [2, 1]] {
            let there = gains(elo, &[vec![1000 + gap], vec![1000]], &places(&ranking));
            let back = gains(
                elo,
                &[vec![1000], vec![1000 + gap]],
                &places(&[ranking[1], ranking[0]]),
            );
            assert_eq!(there, [back[1], back[0]]);
            assert_eq!(there[0] + there[1], 0);
            assert!(there[0].abs() <= 32);
        }
    }
}

#[test]
fn a_fixed_step_is_shared_among_the_opponents() {
    let sides = |n: usize| vec![vec![1000]; n];
    let one_to = |n: u32| places(&(1..=n).collect::<Vec<_>>());
    assert_eq!(gains(step_ten, &sides(2), &one_to(2)), [10, -10]);
    assert_eq!(gains(step_ten, &sides(3), &one_to(3)), [10, 0, -10]);
    assert_eq!(gains(step_ten, &sides(5), &one_to(5)), [12, 6, 0, -6, -12]);
    assert_eq!(gains(step_ten, &sides(3), &places(&[1, 1, 2])), [5, 5, -10]);
    assert_eq!(gains(step_ten, &sides(4), &places(&[1; 4])), [0; 4]);
    // Never less than a point for each pair, unless the step is zero.
    let ranking = one_to(16);
    let after = fixed_step(&sides(16), &ranking, 1).unwrap();
    assert_eq!((after[0][0], after[15][0]), (1015, 985));
    assert_eq!(fixed_step(&sides(16), &ranking, 0), Ok(sides(16)));
}

#[test]
fn e9_rounding_each_pair_can_move_a_side_past_the_stake() {
    let first = |n: u32| places(&(1..=n).collect::<Vec<_>>());
    let step = fixed_step(&vec![vec![1000]; 11], &first(11), 16).unwrap();
    assert_eq!(step[0][0], 1020);
    // The most that `elo` can give: an outsider who beats everyone.
    let most = |n: u32| {
        let mut sides = vec![vec![100_000]; n as usize];
        sides[0] = vec![0];
        gains(elo, &sides, &first(n))[0]
    };
    assert_eq!(most(2), 32);
    assert_eq!(most(13), 36);
    assert_eq!((2..=16).map(most).max(), Some(36));
}

#[test]
fn any_number_and_size_of_sides_is_symmetric_and_conserved() {
    let mut rng = Rng(0x9e37_79b9);
    for _ in 0..20_000 {
        let count = 2 + rng.below(15) as usize;
        let equal = rng.below(2) == 0;
        let size = 1 + rng.below(4) as usize;
        let sides: Vec<Vec<i32>> = (0..count)
            .map(|_| {
                let size = if equal {
                    size
                } else {
                    1 + rng.below(32) as usize
                };
                (0..size).map(|_| rng.below(3000) as i32).collect()
            })
            .collect();
        let order: Vec<u32> = (0..count).map(|_| rng.below(5) as u32).collect();
        let mut shuffled: Vec<usize> = (0..count).collect();
        for i in (1..count).rev() {
            shuffled.swap(i, rng.below(i as u64 + 1) as usize);
        }
        for rule in RULES {
            let gained = gains(rule, &sides, &places(&order));
            assert_eq!(gained.iter().sum::<i64>(), 0);
            if equal {
                let total = |s: &[Vec<i32>]| s.iter().flatten().map(|&r| i64::from(r)).sum::<i64>();
                let after = rule(&sides, &places(&order)).unwrap();
                assert_eq!(total(&sides), total(&after));
            }
            let moved: Vec<Vec<i32>> = shuffled.iter().map(|&s| sides[s].clone()).collect();
            let moved_order: Vec<u32> = shuffled.iter().map(|&s| order[s]).collect();
            let moved_gained = gains(rule, &moved, &places(&moved_order));
            for (to, &from) in shuffled.iter().enumerate() {
                assert_eq!(moved_gained[to], gained[from]);
            }
        }
        // Finishing first never costs points, and last never earns any.
        let by_step = gains(step_ten, &sides, &places(&order));
        let ranking = places(&order);
        let last = ranking.places().iter().max().unwrap();
        for (gain, place) in by_step.iter().zip(ranking.places()) {
            assert!(*place != 1 || *gain >= 0);
            assert!(place != last || *gain <= 0);
        }
    }
}

#[test]
fn input_of_the_wrong_shape_is_refused() {
    for rule in RULES {
        for sides in [
            vec![],
            vec![vec![1000]],
            vec![vec![1000]; 3],
            vec![vec![1000], vec![]],
            vec![vec![1000], vec![1000; 33]],
        ] {
            assert_eq!(rule(&sides, &places(&[1, 2])), Err(RatingModelFailure));
        }
    }
}

#[test]
fn extreme_ratings_stop_at_the_limits() {
    let ends = vec![vec![i32::MIN; 32], vec![i32::MAX; 32]];
    for ranking in [[1, 2], [1, 1], [2, 1]] {
        let after = elo(&ends, &places(&ranking)).unwrap();
        assert!(after[0][0] <= i32::MIN + 32);
        assert!(after[1][0] >= i32::MAX - 32);
    }
    let after = fixed_step(&ends, &places(&[2, 1]), u32::MAX).unwrap();
    assert_eq!(after, ends);
    let after = fixed_step(&ends, &places(&[1, 2]), u32::MAX).unwrap();
    assert_eq!((after[0][0], after[1][0]), (i32::MAX, i32::MIN));
}
