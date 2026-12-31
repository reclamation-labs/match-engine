//! An evening of 4v4 base duels: the engine makes balanced teams, and the ladder
//! learns from every result. All pilots are invented.
use match_engine::conduct::ReadyAnswer;
use match_engine::engine::{Engine, EngineOptions, FormatSettings, JoinRequest, PlayerPlace, Room};
use match_engine::ladder::{Ladder, Pilot, Report};
use match_engine::ratings::Ranking;
use match_engine::skill::{Mmr, clearness};
use match_engine::subspace;

/// What the pilots are really worth. Nobody in the program below looks at it
/// except to decide who wins.
const PILOTS: [(&str, f64); 12] = [
    ("anvil", 1900.0),
    ("basalt", 1800.0),
    ("cinder", 1750.0),
    ("dynamo", 1650.0),
    ("ember", 1600.0),
    ("falcon", 1550.0),
    ("gale", 1450.0),
    ("harrow", 1400.0),
    ("ion", 1350.0),
    ("jackdaw", 1250.0),
    ("kestrel", 1200.0),
    ("lumen", 1100.0),
];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mode = subspace::mode("eg-baseduel-4v4").ok_or("no such mode")?;
    let mut ladder = Ladder::new(mode.ladder_rules())?;
    let mut engine = Engine::new("mmr-evening", EngineOptions::default())?;
    // Unrated: the ladder does that.
    engine.register(FormatSettings::new(mode.format()?))?;
    let worth = |name: &str| PILOTS.iter().find(|p| p.0 == name).map_or(0.0, |p| p.1);

    let mut random = 20_270_101_u64;
    let mut chance = || {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random >> 11) as f64 / (1_u64 << 53) as f64
    };
    for round in 1..=60_u64 {
        let now = engine.now_ms();
        for (name, _) in PILOTS {
            let rating = ladder.skill(name, now).matchmaking();
            if engine.player(name) == PlayerPlace::Absent {
                engine.join(JoinRequest::solo(name, rating, &[&mode.key]))?;
            }
        }
        let game = engine.form_matches(Room::Matches(1), &[])?.formed.remove(0);
        let sides = &engine.match_record(&game)?.found.sides;
        let teams: Vec<Vec<String>> = sides.iter().map(|side| side.players.clone()).collect();
        for player in teams.iter().flatten() {
            engine.answer(&game, player, ReadyAnswer::Accepted)?;
        }
        let capability = engine.start(&game)?;

        // Here your zone plays the match, first to five rounds.
        let mean = |team: &[String]| team.iter().map(|p| worth(p)).sum::<f64>() / 4.0;
        let round_odds = 1.0 / (1.0 + 10_f64.powf((mean(&teams[1]) - mean(&teams[0])) / 1_000.0));
        let mut score = [0, 0];
        while score[0] < 5 && score[1] < 5 {
            score[usize::from(chance() >= round_odds)] += 1;
        }
        // What each did: kills and assists, with a good deal of luck.
        let mut pilot = |name: &String| {
            let kills = 6.0 * 2_f64.powf((worth(name) - 1500.0) / 300.0) * (0.5 + chance());
            Pilot::new(name).with_performance(kills.round())
        };
        let sides = teams
            .iter()
            .map(|t| t.iter().map(&mut pilot).collect())
            .collect();

        engine.advance_to(round * 600_000)?;
        let ranking = Ranking::winner(usize::from(score[1] == 5), 2)?;
        engine.report_result(&capability, &ranking)?;
        let report = Report::new(&format!("game-{round}"), engine.now_ms(), sides, ranking)
            .with_margin(clearness(score[0], score[1]));
        let receipt = ladder.record(report)?;
        if round == 1 || round == 60 {
            println!(
                "game {round}: {} vs {}",
                teams[0].join(" "),
                teams[1].join(" ")
            );
            println!(
                "  the first had {:.0} % and it ended {} to {}",
                receipt.chances[0] * 100.0,
                score[0],
                score[1]
            );
        }
    }

    println!("\n     pilot     rank     proven  rating        won lost");
    for rung in ladder.board(0) {
        println!(
            "{:>3}. {:<9} {:<8} {:>6} {:>7} ± {:<3.0} {:>4} {:>4}",
            rung.place,
            rung.player,
            rung.rank.unwrap_or("-"),
            rung.value,
            rung.skill.matchmaking(),
            rung.skill.uncertainty,
            rung.record.wins,
            rung.record.losses
        );
    }

    println!("\nwhich rules would have predicted these games best?");
    for (name, mmr) in [
        ("Elo", Mmr::elo()),
        ("Glicko", Mmr::glicko()),
        ("OpenSkill", Mmr::openskill()),
        ("this ladder", ladder.rules().mmr),
    ] {
        println!("  {name:<12} loss {:.3}", ladder.review(&mmr, 20)?.loss);
    }
    Ok(())
}
