//! How the rating systems do for every size of team, with invented players.
//! Not a live calibration study.
//!
//! Every system sees the same matches with the same results. Results depend
//! only on the true skills and chance, never on a rating. Teams are drawn at
//! random. What a player did is their true skill and a lot of luck. The last
//! table shows what happens when it says less than that, or something else.
use match_engine::ladder::{Ladder, LadderRules, Pilot, Report};
use match_engine::ratings::Ranking;
use match_engine::skill::{Elo, Mmr, System, Teammates};

const PLAYERS: usize = 40;
const SEEDS: u64 = 20;
/// Matches that each player has in a run, on average.
const EACH: usize = 60;
/// Joins late, much better than the others.
const LATE: usize = PLAYERS;
const LATE_SKILL: f64 = 1900.0;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 >> 11
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn unit(&mut self) -> f64 {
        self.next() as f64 / (1u64 << 53) as f64
    }
}

/// What the average of a team is worth against the other.
#[derive(Clone, Copy, PartialEq)]
enum World {
    /// 400 points are ten to one for any size, as Elo and Glicko assume.
    Average,
    /// A larger team decides more surely, as OpenSkill assumes.
    Sum,
}

/// How what a player did follows from their skill.
#[derive(Clone, Copy)]
struct Did {
    /// The difference in skill at which one does twice as much.
    double: f64,
    /// The width of the luck. With 0.5, twice as much as usual is one match in twelve.
    luck: f64,
    /// Every second player has a style that shows less in this number, by this
    /// width, and is worth just as much.
    style: f64,
}

const CLEAR: Did = Did {
    double: 300.0,
    luck: 0.5,
    style: 0.0,
};

/// From 1100 to 1900, evenly spread.
fn truth(player: usize) -> f64 {
    if player == LATE {
        LATE_SKILL
    } else {
        1100.0 + 800.0 * player as f64 / (PLAYERS - 1) as f64
    }
}

fn games(
    rng: &mut Rng,
    world: World,
    team: usize,
    did: Did,
    count: usize,
    late: bool,
) -> Vec<Report> {
    let start = if late { count * 1_000 } else { 0 };
    (0..count)
        .map(|n| {
            let mut pool: Vec<usize> = (0..PLAYERS).collect();
            for i in 0..2 * team {
                let j = i + rng.below(PLAYERS - i);
                pool.swap(i, j);
            }
            if late {
                pool[0] = LATE;
            }
            let mean = |s: &[usize]| s.iter().map(|&p| truth(p)).sum::<f64>() / team as f64;
            let size = if world == World::Sum {
                (team as f64).sqrt()
            } else {
                1.0
            };
            let gap = size * (mean(&pool[..team]) - mean(&pool[team..2 * team]));
            let first_wins = rng.unit() < 1.0 / (1.0 + 10_f64.powf(-gap / 400.0));
            let sides = pool[..2 * team].chunks(team).map(|side| {
                let pilot = |&p: &usize| {
                    // The sum of twelve is close to a bell curve of width one.
                    let luck = (0..12).map(|_| rng.unit()).sum::<f64>() - 6.0;
                    let style = if p % 2 == 0 { did.style } else { 0.0 };
                    let doubles = truth(p) / did.double - style;
                    let done = (doubles * std::f64::consts::LN_2 + did.luck * luck).exp();
                    Pilot::new(&format!("p{p}")).with_performance(done)
                };
                side.iter().map(pilot).collect()
            });
            let sides = sides.collect();
            let ranking = Ranking::winner(usize::from(!first_wins), 2).unwrap();
            let id = format!("{}-{n}", if late { "late" } else { "m" });
            Report::new(&id, (start + n) as u64, sides, ranking)
        })
        .collect()
}

/// How far the ratings are from the truth, when both have the same average and
/// the same spread. The systems measure in points of different size.
fn error(ladder: &Ladder) -> f64 {
    let rating = |p: usize| ladder.skill(&format!("p{p}"), u64::MAX / 2).rating;
    let mean = |of: &dyn Fn(usize) -> f64| (0..PLAYERS).map(of).sum::<f64>() / PLAYERS as f64;
    let (r, t) = (mean(&rating), mean(&truth));
    let both = mean(&|p| (rating(p) - r) * (truth(p) - t));
    let own = mean(&|p| (rating(p) - r).powi(2));
    let scale = if own > 0.0 { both / own } else { 0.0 };
    mean(&|p| (scale * (rating(p) - r) - (truth(p) - t)).powi(2)).sqrt()
}

/// Whether the late player stands where they belong: above 36 of the 40.
fn is_found(ladder: &Ladder) -> bool {
    let rating = |p: usize| ladder.skill(&format!("p{p}"), 0).rating;
    let late = rating(LATE);
    (0..PLAYERS).filter(|&p| rating(p) < late).count() >= 36
}

fn main() {
    let flat = Mmr::new(System::Elo(Elo {
        newcomer_matches: 0,
        ..Elo::default()
    }));
    let systems = [
        ("Elo 32", flat),
        ("Elo", Mmr::elo()),
        ("Glicko", Mmr::glicko()),
        ("OpenSkill", Mmr::openskill()),
        (
            "Glicko + teammates",
            Mmr::glicko().with_teammates(Teammates::default()),
        ),
        (
            "OpenSkill + teammates",
            Mmr::openskill().with_teammates(Teammates::default()),
        ),
    ];
    println!("{PLAYERS} invented players, {SEEDS} runs, {EACH} matches for each player");
    for (world, name) in [(World::Average, "average"), (World::Sum, "sum")] {
        for team in [1, 2, 4, 5, 8] {
            println!("\n{team}v{team}, a team is worth the {name}");
            // Nobody has teammates in a duel.
            let count = if team == 1 { 4 } else { systems.len() };
            table(&systems[..count], world, team, CLEAR);
        }
    }
    let worse = [
        (
            "twice as much needs 600 points and not 300",
            Did {
                double: 600.0,
                ..CLEAR
            },
        ),
        (
            "twice as much needs only 150 points",
            Did {
                double: 150.0,
                ..CLEAR
            },
        ),
        ("three times the luck", Did { luck: 1.5, ..CLEAR }),
        (
            "half the pilots have a style that shows half as much",
            Did {
                style: 1.0,
                ..CLEAR
            },
        ),
        (
            "it is nothing but luck",
            Did {
                double: 1e9,
                luck: 1.0,
                style: 0.0,
            },
        ),
    ];
    for (what, did) in worse {
        println!("\n4v4 by the average, but {what}");
        table(
            &[systems[2], systems[4], systems[5]],
            World::Average,
            4,
            did,
        );
    }
}

fn table(systems: &[(&str, Mmr)], world: World, team: usize, did: Did) {
    println!(
        "  {:<22} {:>6} {:>6} {:>6} {:>6}",
        "", "loss", "error", "early", "found"
    );
    let count = EACH * PLAYERS / (2 * team);
    let runs: Vec<_> = (1..=SEEDS)
        .map(|seed| {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let before = games(&mut rng, world, team, did, count, false);
            (before, games(&mut rng, world, team, did, 150, true))
        })
        .collect();
    for &(name, mmr) in systems {
        let (mut loss, mut late_error, mut early, mut found) = (0.0, 0.0, 0.0, 0.0);
        for (before, after) in &runs {
            let mut ladder = Ladder::new(LadderRules::new(mmr)).unwrap();
            let (mut judged, mut sum) = (0.0, 0.0);
            for (n, game) in before.iter().enumerate() {
                let receipt = ladder.record(game.clone()).unwrap();
                if n >= count / 2 {
                    let won = f64::from(u8::from(game.outcome.ranking.places()[0] == 1));
                    sum += (receipt.chances[0] - won).powi(2);
                    judged += 1.0;
                }
                if n + 1 == count / 6 {
                    early += error(&ladder) / SEEDS as f64;
                }
            }
            loss += sum / judged / SEEDS as f64;
            late_error += error(&ladder) / SEEDS as f64;
            let needed = after.iter().position(|game| {
                ladder.record(game.clone()).unwrap();
                is_found(&ladder)
            });
            found += needed.map_or(after.len(), |n| n + 1) as f64 / SEEDS as f64;
        }
        println!("  {name:<22} {loss:>6.4} {late_error:>6.0} {early:>6.0} {found:>6.1}");
    }
}
