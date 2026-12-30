//! One engine, many kinds of match at the same time: duels, four against four,
//! ten against ten, one against three, a free-for-all, and hockey that waits a
//! moment for a fuller game.
use match_engine::conduct::ReadyAnswer;
use match_engine::engine::{
    Engine, EngineOptions, FormatSettings, JoinRequest, MatchRef, RatingPolicy, Room, Round,
};
use match_engine::format::{Format, RelaxingLimit, SideSize};
use match_engine::formation::{Decision, Entry, Group, HoldPolicy, LookAhead, Player};
use match_engine::ratings::Ranking;

type Failure = Box<dyn std::error::Error>;

fn formats() -> Result<Vec<FormatSettings>, Failure> {
    let duel = Format::equal_sides("duel", 2, 1, 1)?
        // Up to 50 points apart at first, 10 more for each second of waiting.
        .with_balance_limit(RelaxingLimit::new(50, 10, 400)?);
    let hunt = Format::new("hunt", &[SideSize::exactly(1), SideSize::exactly(3)], 2)?;
    Ok(vec![
        FormatSettings::new(duel).with_rating(RatingPolicy::Elo),
        FormatSettings::new(Format::equal_sides("4v4", 2, 4, 4)?).with_rating(RatingPolicy::Elo),
        // Ten a side, able to start at seven.
        FormatSettings::new(Format::equal_sides("ball-game", 2, 7, 10)?).with_ready_ms(30_000),
        FormatSettings::new(hunt),
        FormatSettings::new(Format::equal_sides("free-for-all", 8, 1, 1)?)
            .with_rating(RatingPolicy::FixedStep { step: 14 }),
        FormatSettings::new(Format::equal_sides("hockey", 2, 4, 6)?),
    ])
}

fn join_many(engine: &mut Engine, format: &str, count: u32) -> Result<(), Failure> {
    for i in 0..count {
        let rating = 1000 + (i * 379 % 900) as i32;
        engine.join(JoinRequest::solo(
            &format!("{format}-{i:02}"),
            rating,
            &[format],
        ))?;
    }
    Ok(())
}

/// Everyone accepts, the match is played, and the sides finish in order.
fn play(engine: &mut Engine, reference: &MatchRef) -> Result<(), Failure> {
    let found = engine.match_record(reference)?.found.clone();
    println!(
        "{}: {} players, average gap {}, rating spread {}",
        found.format, found.players, found.balance_gap, found.rating_spread
    );
    for player in found.player_ids() {
        engine.answer(reference, player, ReadyAnswer::Accepted)?;
    }
    let capability = engine.start(reference)?;
    let places: Vec<u32> = (1..=found.sides.len() as u32).collect();
    engine.report_result(&capability, &Ranking::from_places(&places)?)?;
    if let Some(settlement) = &engine.match_record(reference)?.settlement {
        for (side, changes) in found.sides.iter().zip(&settlement.ratings) {
            let change = changes[0].after - changes[0].before;
            println!("  {change:+} for {}", side.groups.join(", "));
        }
    }
    Ok(())
}

fn hockey(round: &Round) -> Option<&Decision> {
    let decision = round.remaining.iter().find(|d| d.format == "hockey");
    decision.map(|d| &d.decision)
}

fn main() -> Result<(), Failure> {
    let options = EngineOptions {
        look_ahead: LookAhead {
            hold: Some(HoldPolicy {
                max_hold_ms: 15_000,
                min_balance_gain: 25,
            }),
            keep: None,
        },
        ..EngineOptions::default()
    };
    let mut engine = Engine::new("example-run-1", options)?;
    for settings in formats()? {
        engine.register(settings)?;
    }

    engine.join(JoinRequest::solo("pilot-a", 1500, &["duel"]))?;
    engine.join(JoinRequest::solo("pilot-b", 1540, &["duel", "hunt"]))?;
    let trio = ["ann", "ben", "cyd"].map(|p| Player::new(p, 1400)).to_vec();
    engine.join(JoinRequest::group("trio", trio, &["4v4"]).with_bonus(40))?;
    join_many(&mut engine, "4v4", 6)?;
    join_many(&mut engine, "ball-game", 26)?;
    join_many(&mut engine, "hunt", 4)?;
    join_many(&mut engine, "free-for-all", 9)?;
    let round = engine.form_matches(Room::Matches(10), &[])?;
    for reference in &round.formed {
        play(&mut engine, reference)?;
    }

    // Eight could play hockey now. Four more are expected, but never arrive.
    join_many(&mut engine, "hockey", 8)?;
    for now_ms in (1_000..=31_000).step_by(6_000) {
        engine.advance_to(now_ms)?;
        let late = (0..4)
            .map(|i| {
                let group = Group::solo(&format!("late-{i}"), 1300, now_ms + 4_000)?;
                Ok(Entry::new(group, &["hockey"]))
            })
            .collect::<Result<Vec<_>, Failure>>()?;
        let round = engine.form_matches(Room::Matches(1), &late)?;
        if let Some(reference) = round.formed.first() {
            println!("at {now_ms} ms:");
            play(&mut engine, reference)?;
            break;
        }
        if let Some(Decision::Hold {
            until_ms, reason, ..
        }) = hockey(&round)
        {
            println!("at {now_ms} ms: hockey waits until {until_ms} ms, {reason:?}");
        }
    }
    Ok(())
}
