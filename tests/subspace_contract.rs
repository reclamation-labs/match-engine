//! The ready-made SubSpace modes.
use match_engine::engine::{Engine, EngineOptions, FormatSettings};
use match_engine::ladder::{Ladder, Pilot, Report};
use match_engine::ratings::Ranking;
use match_engine::subspace;

#[test]
fn every_mode_works_with_the_engine_and_a_ladder() {
    let modes = subspace::modes();
    for key in [
        "svs-1v1",
        "svs-2v2",
        "svs-4v4",
        "svs-5v5",
        "tw-warbird-1v1",
        "tw-warbird-5v5",
        "tw-javelin-2v2",
        "tw-javelin-4v4",
        "tw-basing-8v8",
        "eg-baseduel-1v1",
        "eg-baseduel-2v2",
        "eg-baseduel-4v4",
        "eg-baseduel-5v5",
        "eg-flags-10v10",
        "pb-1v1",
        "pb-4v4",
        "pb-16v16",
        "hockey-6v6",
        "ffa-16",
    ] {
        assert!(subspace::mode(key).is_some(), "{key}");
    }
    for (at, mode) in modes.iter().enumerate() {
        assert!(
            modes[..at].iter().all(|m| m.key != mode.key),
            "{}",
            mode.key
        );
        let mut engine = Engine::new("t", EngineOptions::default()).unwrap();
        engine
            .register(FormatSettings::new(mode.format().unwrap()))
            .unwrap();
        let mut l = Ladder::new(mode.ladder_rules()).unwrap();
        let sides: Vec<Vec<Pilot>> = (0..mode.sides)
            .map(|s| {
                (0..mode.most)
                    .map(|p| Pilot::new(&format!("{s}-{p}")))
                    .collect()
            })
            .collect();
        let ranking = Ranking::winner(0, mode.sides).unwrap();
        let margin = if mode.margin.is_empty() { 0.0 } else { 0.4 };
        l.record(Report::new("m", 0, sides, ranking).with_margin(margin))
            .unwrap();
        assert!(l.standing("0-0").unwrap().skill.rating > 1500.0);
    }
    assert!(subspace::mode("nothing").is_none());
}
