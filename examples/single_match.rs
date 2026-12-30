//! One duel from the queue to the result, with a place to play it in and a
//! report that arrives twice.
use match_engine::conduct::ReadyAnswer;
use match_engine::engine::{
    Engine, EngineOptions, FormatSettings, JoinRequest, Place, RatingPolicy, ReportStatus, Room,
};
use match_engine::format::Format;
use match_engine::ratings::Ranking;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut engine = Engine::new("example-run-1", EngineOptions::default())?;
    let duel = Format::equal_sides("duel", 2, 1, 1)?;
    engine.register(FormatSettings::new(duel).with_rating(RatingPolicy::Elo))?;

    engine.join(JoinRequest::solo("pilot-a", 1500, &["duel"]))?;
    engine.join(JoinRequest::solo("pilot-b", 1450, &["duel"]))?;

    // The host has one free place.
    let free = [Place::new("server-1", "arena-1", "slot-1")];
    let round = engine.form_matches(Room::Places(&free), &[])?;
    let duel = &round.formed[0];
    for player in ["pilot-a", "pilot-b"] {
        engine.answer(duel, player, ReadyAnswer::Accepted)?;
    }

    // The game itself is the host's business.
    let capability = engine.start(duel)?;
    engine.advance_to(95_000)?;

    // Pilot-a won. A result names sides, so look up which one that is.
    let found = &engine.match_record(duel)?.found;
    let winner = found.side_of("pilot-a").ok_or("not in this match")?;
    let ranking = Ranking::winner(winner, 2)?;
    let first = engine.report_result(&capability, &ranking)?;
    let again = engine.report_result(&capability, &ranking)?;
    assert_eq!(first, ReportStatus::Recorded);
    assert_eq!(again, ReportStatus::AlreadyRecorded);

    let settlement = engine.match_record(duel)?.settlement.as_ref();
    for change in settlement
        .into_iter()
        .flat_map(|s| s.ratings.iter().flatten())
    {
        println!("{}: {} -> {}", change.player, change.before, change.after);
    }
    assert!(engine.confirm_clear(duel)?);

    for event in engine.events() {
        println!(
            "{:>2} at {:>5} ms: {:?}",
            event.number, event.at_ms, event.kind
        );
    }
    Ok(())
}
