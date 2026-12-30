//! Follow the engine's events and link settled matches to something of your
//! own, such as a recording. The engine knows nothing about the links.
use std::collections::BTreeMap;

use match_engine::conduct::ReadyAnswer;
use match_engine::engine::{
    EndReason, Engine, EngineError, EngineOptions, EventKind, FormatSettings, JoinRequest,
    MatchRef, Room,
};
use match_engine::format::Format;
use match_engine::ratings::Ranking;

#[derive(Debug, PartialEq, Eq)]
enum LinkError {
    NotSettled,
    AlreadyLinked,
}

/// Recordings by match. The key includes the name of the run, so match 1 of
/// today is not match 1 of yesterday.
#[derive(Default)]
struct Recordings(BTreeMap<MatchRef, String>);

impl Recordings {
    /// Returns false if exactly this link exists already.
    fn link(
        &mut self,
        engine: &Engine,
        reference: &MatchRef,
        recording: &str,
    ) -> Result<bool, LinkError> {
        if let Some(known) = self.0.get(reference) {
            return if known == recording {
                Ok(false)
            } else {
                Err(LinkError::AlreadyLinked)
            };
        }
        if self.0.values().any(|known| known == recording) {
            return Err(LinkError::AlreadyLinked);
        }
        match engine.match_record(reference) {
            Ok(record) if record.settlement.is_some() => {
                self.0.insert(reference.clone(), recording.to_string());
                Ok(true)
            }
            _ => Err(LinkError::NotSettled),
        }
    }
}

/// Read the new events and mark them as read.
fn newly_settled(engine: &mut Engine) -> Result<Vec<MatchRef>, EngineError> {
    let mut settled = Vec::new();
    let mut newest = 0;
    for event in engine.events() {
        newest = event.number;
        if let EventKind::MatchEnded {
            number,
            reason: EndReason::Settled,
        } = event.kind
        {
            settled.push(engine.reference(number));
        }
    }
    engine.mark_read(newest)?;
    Ok(settled)
}

fn engine_with_duels(run: &str, duels: usize) -> Result<Engine, Box<dyn std::error::Error>> {
    let mut engine = Engine::new(run, EngineOptions::default())?;
    engine.register(FormatSettings::new(Format::equal_sides("duel", 2, 1, 1)?))?;
    for i in 0..2 * duels {
        engine.join(JoinRequest::solo(&format!("pilot-{i}"), 1000, &["duel"]))?;
    }
    engine.form_matches(Room::Matches(duels), &[])?;
    Ok(engine)
}

fn play(engine: &mut Engine, number: u64) -> Result<MatchRef, Box<dyn std::error::Error>> {
    let reference = engine.reference(number);
    let found = engine.match_record(&reference)?.found.clone();
    for player in found.player_ids() {
        engine.answer(&reference, player, ReadyAnswer::Accepted)?;
    }
    let capability = engine.start(&reference)?;
    engine.report_result(&capability, &Ranking::winner(0, 2)?)?;
    Ok(reference)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut engine = engine_with_duels("example-run-1", 3)?;
    play(&mut engine, 2)?;
    play(&mut engine, 1)?;
    engine.cancel(&engine.reference(3))?;

    let mut recordings = Recordings::default();
    for reference in newly_settled(&mut engine)? {
        let recording = format!("recording-{}", 100 + reference.number);
        let new = recordings.link(&engine, &reference, &recording);
        println!(
            "{} / {}: {recording}, {new:?}",
            reference.instance, reference.number
        );
    }
    let cancelled = recordings.link(&engine, &engine.reference(3), "recording-9");
    println!("the cancelled match: {cancelled:?}");
    assert_eq!(engine.events().count(), 0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_settled_matches_can_be_linked_and_only_once() {
        let mut engine = engine_with_duels("run-1", 2).unwrap();
        let mut recordings = Recordings::default();
        let first = engine.reference(1);
        let refused = recordings.link(&engine, &first, "r-1");
        assert_eq!(refused, Err(LinkError::NotSettled));
        play(&mut engine, 1).unwrap();
        let second = play(&mut engine, 2).unwrap();
        let before = format!("{engine:?}");
        assert_eq!(recordings.link(&engine, &first, "r-1"), Ok(true));
        assert_eq!(recordings.link(&engine, &first, "r-1"), Ok(false));
        for (reference, recording) in [(&first, "r-2"), (&second, "r-1")] {
            assert_eq!(
                recordings.link(&engine, reference, recording),
                Err(LinkError::AlreadyLinked)
            );
        }
        assert_eq!(before, format!("{engine:?}"));
    }

    #[test]
    fn events_are_seen_once_and_in_order() {
        let mut engine = engine_with_duels("run-1", 2).unwrap();
        let second = play(&mut engine, 2).unwrap();
        let first = play(&mut engine, 1).unwrap();
        assert_eq!(newly_settled(&mut engine), Ok(vec![second, first]));
        assert_eq!(newly_settled(&mut engine), Ok(vec![]));
    }

    #[test]
    fn a_restart_does_not_mix_up_matches() {
        let mut yesterday = engine_with_duels("run-1", 1).unwrap();
        let mut today = engine_with_duels("run-2", 1).unwrap();
        let old = play(&mut yesterday, 1).unwrap();
        let new = play(&mut today, 1).unwrap();
        assert_eq!(old.number, new.number);
        let mut recordings = Recordings::default();
        assert_eq!(
            recordings.link(&today, &old, "r-1"),
            Err(LinkError::NotSettled)
        );
        assert_eq!(recordings.link(&yesterday, &old, "r-1"), Ok(true));
        assert_eq!(recordings.link(&today, &new, "r-2"), Ok(true));
    }
}
