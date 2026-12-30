//! Four against four when things go wrong: a player declines, a penalty keeps
//! them out, and somebody leaves before the end.
use match_engine::conduct::{ConductPolicy, PenaltyStep, ReadyAnswer, Weights};
use match_engine::engine::{
    AfterMatch, Engine, EngineError, EngineOptions, EventKind, FormatSettings, JoinRequest,
    MatchRef, PlayerPlace, RatingPolicy, Room,
};
use match_engine::format::Format;
use match_engine::formation::Player;
use match_engine::ratings::Ranking;

type Failure = Box<dyn std::error::Error>;

fn show(engine: &Engine, reference: &MatchRef) -> Result<(), Failure> {
    println!("match {}", reference.number);
    for side in &engine.match_record(reference)?.found.sides {
        println!(
            "  {} (groups {})",
            side.players.join(", "),
            side.groups.join(", ")
        );
    }
    Ok(())
}

fn main() -> Result<(), Failure> {
    let conduct = ConductPolicy::new(
        Weights {
            declined: 1,
            no_answer: 1,
            left_early: 3,
        },
        &[PenaltyStep {
            from_points: 1,
            wait_ms: 60_000,
        }],
    )?;
    let options = EngineOptions {
        conduct,
        ..EngineOptions::default()
    };
    let mut engine = Engine::new("example-run-1", options)?;
    engine.register(
        FormatSettings::new(Format::equal_sides("4v4", 2, 4, 4)?)
            .with_rating(RatingPolicy::FixedStep { step: 12 })
            .with_after_match(AfterMatch::Requeue),
    )?;

    let trio = ["trio-a", "trio-b", "trio-c"].map(|p| Player::new(p, 1400));
    engine.join(JoinRequest::group("trio", trio.to_vec(), &["4v4"]))?;
    for i in 0..6 {
        engine.join(JoinRequest::solo(
            &format!("pilot-{i}"),
            1000 + i * 100,
            &["4v4"],
        ))?;
    }

    // Nine are waiting for eight seats. One of the eight declines.
    let first = engine.form_matches(Room::Matches(1), &[])?.formed.remove(0);
    show(&engine, &first)?;
    engine.advance_to(4_000)?;
    engine.answer(&first, "pilot-0", ReadyAnswer::Declined)?;
    match engine.join(JoinRequest::solo("pilot-0", 1000, &["4v4"])) {
        Err(EngineError::Blocked { players }) => println!("blocked: {players:?}"),
        other => println!("unexpected: {other:?}"),
    }

    // The others kept their waiting time and play with the ninth player.
    let second = engine.form_matches(Room::Matches(1), &[])?.formed.remove(0);
    show(&engine, &second)?;
    let players: Vec<String> = engine
        .match_record(&second)?
        .found
        .player_ids()
        .map(str::to_string)
        .collect();
    for player in &players {
        engine.answer(&second, player, ReadyAnswer::Accepted)?;
    }
    let capability = engine.start(&second)?;
    engine.advance_to(300_000)?;
    engine.report_left_early(&capability, "trio-b")?;
    engine.advance_to(600_000)?;
    engine.report_result(&capability, &Ranking::winner(1, 2)?)?;

    // This format returns players to the queue, except the group of the
    // player who left.
    assert_eq!(engine.player("trio-a"), PlayerPlace::Absent);
    for event in engine.events() {
        if matches!(
            event.kind,
            EventKind::Dissolved { .. } | EventKind::Requeued { .. } | EventKind::Reneged { .. }
        ) {
            println!("{:>7} ms: {:?}", event.at_ms, event.kind);
        }
    }
    Ok(())
}
