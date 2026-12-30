//! How the settings of a format change waiting, balance and the number of
//! matches, with invented players. See docs/population-study.md.
use match_engine::conduct::ReadyAnswer;
use match_engine::engine::{Engine, EngineOptions, FormatSettings, JoinRequest, PlayerPlace, Room};
use match_engine::format::{Format, RelaxingLimit};
use match_engine::ratings::Ranking;

type Failure = Box<dyn std::error::Error>;

const SECONDS: u64 = 600;
const MATCH_SECONDS: u64 = 30;
const SEEDS: [u64; 6] = [1, 7, 13, 42, 73, 101];

#[derive(Clone, Copy)]
struct Scenario {
    name: &'static str,
    side: usize,
    rooms: usize,
    every_s: u64,
    arrivals: usize,
}

const fn scenario(
    name: &'static str,
    side: usize,
    rooms: usize,
    every_s: u64,
    arrivals: usize,
) -> Scenario {
    Scenario {
        name,
        side,
        rooms,
        every_s,
        arrivals,
    }
}

const SCENARIOS: [Scenario; 4] = [
    scenario("quiet-duel", 1, 1, 25, 1),
    scenario("steady-2v2", 2, 2, 4, 1),
    scenario("crowded-4v4", 4, 2, 10, 8),
    scenario("roomy-4v4", 4, 4, 10, 8),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Setting {
    /// The defaults: no rating limits.
    Open,
    /// The two averages may differ by 50 points, and 5 more each second.
    BalanceLimit,
    /// All ratings within 200 points, and 10 more each second.
    SpreadLimit,
    /// All ratings within 100 points, and 2 more each second.
    TightSpread,
}

const SETTINGS: [Setting; 4] = [
    Setting::Open,
    Setting::BalanceLimit,
    Setting::SpreadLimit,
    Setting::TightSpread,
];

fn format(side: usize, setting: Setting) -> Result<Format, Failure> {
    let format = Format::equal_sides("study", 2, side, side)?;
    Ok(match setting {
        Setting::Open => format,
        Setting::BalanceLimit => format.with_balance_limit(RelaxingLimit::new(50, 5, 800)?),
        Setting::SpreadLimit => format.with_spread_limit(RelaxingLimit::new(200, 10, 1_000)?),
        Setting::TightSpread => format.with_spread_limit(RelaxingLimit::new(100, 2, 1_000)?),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Arrival {
    id: String,
    rating: i32,
    at_s: u64,
    /// Gives up at this time if still in the queue.
    leaves_s: u64,
}

fn next(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *state >> 32
}

/// Three bands of ratings around 800, 1100 and 1400; patience of 30 to 180 s.
fn arrivals(scenario: Scenario, mut seed: u64) -> Vec<Arrival> {
    let mut list = Vec::new();
    for at_s in (0..SECONDS).step_by(scenario.every_s as usize) {
        for _ in 0..scenario.arrivals {
            let band = (next(&mut seed) % 3) as i32;
            let rating = 700 + 300 * band + (next(&mut seed) % 201) as i32;
            list.push(Arrival {
                id: format!("p{:03}", list.len()),
                rating,
                at_s,
                leaves_s: at_s + 30 + next(&mut seed) % 151,
            });
        }
    }
    list
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Totals {
    arrivals: usize,
    matches: u64,
    gave_up: u64,
    still_waiting: usize,
    waits_s: Vec<u64>,
    /// Sum over the matches of the difference between the side totals.
    gaps: u64,
    spreads: u64,
    arrangements: u64,
}

impl Totals {
    fn add(&mut self, other: Totals) {
        self.arrivals += other.arrivals;
        self.matches += other.matches;
        self.gave_up += other.gave_up;
        self.still_waiting += other.still_waiting;
        self.waits_s.extend(other.waits_s);
        self.gaps += other.gaps;
        self.spreads += other.spreads;
        self.arrangements += other.arrangements;
    }
}

fn simulate(scenario: Scenario, setting: Setting, people: &[Arrival]) -> Result<Totals, Failure> {
    let mut engine = Engine::new("study", EngineOptions::default())?;
    engine.register(FormatSettings::new(format(scenario.side, setting)?))?;
    let mut totals = Totals {
        arrivals: people.len(),
        ..Totals::default()
    };
    let mut playing = Vec::new();
    for now_s in 0..SECONDS {
        engine.advance_to(now_s * 1_000)?;
        for person in people.iter().filter(|p| p.at_s == now_s) {
            engine.join(JoinRequest::solo(&person.id, person.rating, &["study"]))?;
        }
        for person in people.iter().filter(|p| p.leaves_s == now_s) {
            if matches!(engine.player(&person.id), PlayerPlace::Queued { .. }) {
                engine.leave_queue(&person.id)?;
                totals.gave_up += 1;
            }
        }
        while let Some((_, capability)) = playing.pop_if(|(ends_s, _)| *ends_s <= now_s) {
            engine.report_result(&capability, &Ranking::draw(2)?)?;
        }
        let room = Room::Matches(scenario.rooms - playing.len());
        let round = engine.form_matches(room, &[])?;
        totals.arrangements += round.work.arrangements;
        for reference in round.formed {
            let record = engine.match_record(&reference)?.clone();
            for member in record.entries.iter().flat_map(|e| e.group.members()) {
                engine.answer(&reference, &member.id, ReadyAnswer::Accepted)?;
            }
            for entry in &record.entries {
                totals.waits_s.push(now_s - entry.group.joined_ms() / 1_000);
            }
            let side_total = |side: usize| -> i64 {
                record
                    .entries
                    .iter()
                    .flat_map(|e| e.group.members())
                    .filter(|m| record.found.side_of(&m.id) == Some(side))
                    .map(|m| i64::from(m.rating))
                    .sum()
            };
            totals.matches += 1;
            totals.gaps += side_total(0).abs_diff(side_total(1));
            totals.spreads += u64::from(record.found.rating_spread);
            // Newest first, so that the match that ends next is the last one.
            playing.insert(0, (now_s + MATCH_SECONDS, engine.start(&reference)?));
        }
    }
    totals.still_waiting = engine.queue().count();
    Ok(totals)
}

fn study(scenario: Scenario, setting: Setting) -> Result<Totals, Failure> {
    let mut totals = Totals::default();
    for seed in SEEDS {
        totals.add(simulate(scenario, setting, &arrivals(scenario, seed))?);
    }
    Ok(totals)
}

/// One decimal, cut off, without floating point.
fn ratio(sum: u64, count: u64) -> String {
    match (sum * 10).checked_div(count) {
        Some(tenths) => format!("{}.{}", tenths / 10, tenths % 10),
        None => "-".to_string(),
    }
}

/// The smallest wait that at least 95 in 100 players did not exceed.
fn p95(waits: &mut [u64]) -> u64 {
    waits.sort_unstable();
    let rank = (waits.len() * 95).div_ceil(100);
    waits.get(rank.saturating_sub(1)).copied().unwrap_or(0)
}

fn main() -> Result<(), Failure> {
    println!(
        "{} seeds, {SECONDS} s each, matches of {MATCH_SECONDS} s",
        SEEDS.len()
    );
    for scenario in SCENARIOS {
        println!();
        println!(
            "{:<13}{:>8}{:>8}{:>8}{:>9}{:>9}{:>9}{:>8}{:>8}{:>10}",
            scenario.name,
            "people",
            "played",
            "gave up",
            "waiting",
            "mean s",
            "95% s",
            "gap",
            "spread",
            "work"
        );
        for setting in SETTINGS {
            let mut t = study(scenario, setting)?;
            println!(
                "{:<13}{:>8}{:>8}{:>8}{:>9}{:>9}{:>9}{:>8}{:>8}{:>10}",
                format!("{setting:?}"),
                t.arrivals,
                t.waits_s.len(),
                t.gave_up,
                t.still_waiting,
                ratio(t.waits_s.iter().sum(), t.waits_s.len() as u64),
                p95(&mut t.waits_s),
                ratio(t.gaps, t.matches * scenario.side as u64),
                ratio(t.spreads, t.matches),
                t.arrangements,
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrivals_repeat_for_a_seed_and_differ_between_seeds() {
        for scenario in SCENARIOS {
            let people = arrivals(scenario, 42);
            assert_eq!(people, arrivals(scenario, 42));
            assert_ne!(people, arrivals(scenario, 73));
            assert!(people.iter().all(|p| (700..=1500).contains(&p.rating)));
            assert!(people.iter().all(|p| p.leaves_s >= p.at_s + 30));
        }
    }

    #[test]
    fn everybody_is_counted_once() {
        for scenario in SCENARIOS {
            for setting in SETTINGS {
                let people = arrivals(scenario, 42);
                let totals = simulate(scenario, setting, &people).unwrap();
                assert_eq!(
                    people.len(),
                    totals.waits_s.len() + totals.gave_up as usize + totals.still_waiting
                );
                let seats = 2 * scenario.side as u64;
                assert_eq!(totals.waits_s.len() as u64, seats * totals.matches);
                let most = (SECONDS / MATCH_SECONDS) * scenario.rooms as u64;
                assert!(totals.matches <= most);
                assert_eq!(totals, simulate(scenario, setting, &people).unwrap());
            }
        }
    }

    #[test]
    fn a_spread_limit_is_kept() {
        let people = arrivals(SCENARIOS[0], 7);
        let totals = simulate(SCENARIOS[0], Setting::TightSpread, &people).unwrap();
        assert!(totals.matches > 0);
        // Nobody waits longer than 180 seconds: 100 points and 180 times 2.
        assert!(totals.spreads <= totals.matches * 460);
    }

    #[test]
    fn numbers_are_shown_as_described() {
        assert_eq!(ratio(29, 10), "2.9");
        assert_eq!(ratio(299, 100), "2.9");
        assert_eq!(ratio(1, 0), "-");
        assert_eq!(p95(&mut [5; 20]), 5);
        let mut waits: Vec<u64> = (1..=100).rev().collect();
        assert_eq!(p95(&mut waits), 95);
        assert_eq!(p95(&mut []), 0);
    }
}
