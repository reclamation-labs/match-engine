//! Synthetic, paired rating experiment. Not a live calibration study.
use match_engine::ratings::{Ranking, elo, expected_score, fixed_step};

const N: usize = 24;
const ROUNDS: usize = 600;
const SEEDS: [u64; 12] = [1, 7, 13, 19, 29, 42, 53, 61, 73, 89, 97, 101];

#[derive(Clone, Copy, Debug)]
enum World {
    Logistic,
    NormalLike,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Game {
    players: Vec<usize>,
    a_wins: bool,
}
fn random(s: &mut u64) -> u64 {
    *s = s
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *s >> 32
}
fn unit(s: &mut u64) -> f64 {
    random(s) as f64 / 4294967296.0
}
fn truth() -> Vec<i32> {
    (0..N).map(|i| 700 + 40 * i as i32).collect()
}
fn sides(values: &[i32], game: &Game) -> (Vec<i32>, Vec<i32>) {
    let n = game.players.len() / 2;
    let v: Vec<_> = game.players.iter().map(|&i| values[i]).collect();
    (v[..n].to_vec(), v[n..].to_vec())
}
fn schedule(seed: u64, team: usize, world: World) -> Vec<Game> {
    let mut rng = seed;
    let latent = truth();
    let mut games = Vec::with_capacity(ROUNDS);
    for _ in 0..ROUNDS {
        let mut pool: Vec<_> = (0..N).collect();
        for i in 0..2 * team {
            let j = i + (random(&mut rng) as usize % (N - i));
            pool.swap(i, j);
        }
        pool.truncate(2 * team);
        let mut game = Game {
            players: pool,
            a_wins: false,
        };
        let (a, b) = sides(&latent, &game);
        let gap = (a.iter().sum::<i32>() - b.iter().sum::<i32>()) as f64 / team as f64;
        game.a_wins = match world {
            World::Logistic => unit(&mut rng) < 1.0 / (1.0 + 10_f64.powf(-gap / 400.0)),
            // Alternative world: sum of six uniform noises, centered, bounded.
            World::NormalLike => {
                gap + (0..6).map(|_| unit(&mut rng) - 0.5).sum::<f64>() * 400.0 > 0.0
            }
        };
        games.push(game);
    }
    games
}
fn centered_rmse(ratings: &[i32], latent: &[i32]) -> f64 {
    let errors: Vec<_> = ratings
        .iter()
        .zip(latent)
        .map(|(&r, &t)| f64::from(r) - f64::from(t))
        .collect();
    let mean = errors.iter().sum::<f64>() / errors.len() as f64;
    (errors.iter().map(|e| (e - mean).powi(2)).sum::<f64>() / errors.len() as f64).sqrt()
}
#[derive(Debug, PartialEq)]
struct Report {
    brier: f64,
    late_brier: f64,
    initial: f64,
    middle: f64,
    final_rmse: f64,
    cohort: [f64; 3],
}
fn run(games: &[Game], use_elo: bool, reversed: bool) -> Report {
    let latent = truth();
    // Same starting center for both models. Reversal is intentionally severe.
    let mut ratings = if reversed {
        latent.iter().rev().copied().collect()
    } else {
        vec![1160; N]
    };
    let initial = centered_rmse(&ratings, &latent);
    let mut middle = initial;
    let mut brier = 0.0;
    let mut late = 0.0;
    for (i, g) in games.iter().enumerate() {
        let (a, b) = sides(&ratings, g);
        let p = expected_score(&a, &b).unwrap();
        let actual = f64::from(u8::from(g.a_wins));
        let loss = (p - actual).powi(2);
        brier += loss;
        if i >= games.len() / 2 {
            late += loss;
        }
        let ranking = Ranking::winner(usize::from(!g.a_wins), 2).unwrap();
        let after = if use_elo {
            elo(&[a, b], &ranking)
        } else {
            fixed_step(&[a, b], &ranking, 16)
        }
        .unwrap()
        .concat();
        for (&id, &r) in g.players.iter().zip(&after) {
            ratings[id] = r;
        }
        if i + 1 == games.len() / 2 {
            middle = centered_rmse(&ratings, &latent);
        }
    }
    let center = ratings.iter().sum::<i32>() as f64 / N as f64
        - latent.iter().sum::<i32>() as f64 / N as f64;
    let mut cohort = [0.0; 3];
    for (i, (&r, &t)) in ratings.iter().zip(&latent).enumerate() {
        cohort[i / 8] += (f64::from(r) - f64::from(t) - center).abs() / 8.0;
    }
    Report {
        brier: brier / games.len() as f64,
        late_brier: late / (games.len() - games.len() / 2) as f64,
        initial,
        middle,
        final_rmse: centered_rmse(&ratings, &latent),
        cohort,
    }
}
fn main() {
    println!(
        "synthetic rating study players={N} games_per_seed={ROUNDS} seeds={}",
        SEEDS.len()
    );
    for world in [World::Logistic, World::NormalLike] {
        for team in [1, 4] {
            let inputs: Vec<_> = SEEDS
                .iter()
                .map(|&seed| schedule(seed, team, world))
                .collect();
            for reversed in [false, true] {
                for elo in [false, true] {
                    let r: Vec<_> = inputs
                        .iter()
                        .map(|games| run(games, elo, reversed))
                        .collect();
                    let avg = |f: fn(&Report) -> f64| r.iter().map(f).sum::<f64>() / r.len() as f64;
                    println!(
                        "world={world:?} team={team} initial={} model={} brier={:.5} late_brier={:.5} initial_rmse={:.2} midpoint_rmse={:.2} final_rmse={:.2} low_mae={:.2} mid_mae={:.2} high_mae={:.2}",
                        if reversed { "reversed" } else { "flat" },
                        if elo { "elo" } else { "fixed" },
                        avg(|r| r.brier),
                        avg(|r| r.late_brier),
                        avg(|r| r.initial),
                        avg(|r| r.middle),
                        avg(|r| r.final_rmse),
                        avg(|r| r.cohort[0]),
                        avg(|r| r.cohort[1]),
                        avg(|r| r.cohort[2])
                    );
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn schedules_are_repeatable_unique_and_seeded() {
        for world in [World::Logistic, World::NormalLike] {
            for team in [1, 4] {
                let a = schedule(42, team, world);
                assert_eq!(a, schedule(42, team, world));
                assert_ne!(a, schedule(73, team, world));
                assert_eq!(a.len(), ROUNDS);
                for g in a {
                    let unique: std::collections::BTreeSet<_> = g.players.iter().collect();
                    assert_eq!(unique.len(), 2 * team);
                    assert!(g.players.iter().all(|&i| i < N));
                }
            }
        }
    }
    #[test]
    fn error_is_invariant_to_common_rating_offset() {
        assert_eq!(centered_rmse(&[100, 200, 300], &[500, 600, 700]), 0.0);
        assert_eq!(centered_rmse(&[0, 0], &[-10, 10]), 10.0);
    }
    #[test]
    fn pre_match_brier_uses_no_future_outcome() {
        let g = Game {
            players: vec![0, 1],
            a_wins: true,
        };
        for elo in [false, true] {
            let r = run(std::slice::from_ref(&g), elo, false);
            assert_eq!(r.brier, 0.25);
            assert_eq!(r.late_brier, 0.25);
        }
    }
    #[test]
    fn results_repeat_and_metrics_are_finite() {
        let games = schedule(42, 4, World::NormalLike);
        for elo in [false, true] {
            for reversed in [false, true] {
                let r = run(&games, elo, reversed);
                assert_eq!(r, run(&games, elo, reversed));
                assert!((0.0..=1.0).contains(&r.brier));
                assert!((0.0..=1.0).contains(&r.late_brier));
                assert!(r.final_rmse.is_finite());
            }
        }
    }
}
