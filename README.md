# Match Engine

**RECLAMATION LABS / COMPETITION INFRASTRUCTURE**

A Rust library that runs matchmaking for multiplayer games: who plays whom, on which side, in which place, and what the result changes. It is made for SubSpace zones, and nothing in it depends on one game.

You describe a kind of match, such as a duel, four against four, ten against ten, hockey that can start with fewer players, or a free-for-all. The engine keeps the queue, forms the matches, asks everyone if they are ready, records the result once and updates the ratings. Your server does the rest: players, networking, storage and the game itself.

**Status:** 0.2.0, a developer preview. The interface may change before 1.0. Rust 2024, no dependencies.

## Quick start

You need Rust 1.100.0. The library is distributed as source and is not in a package registry. In the source folder:

```sh
cargo run --offline --example single_match
```

To use it from your own project, add the release you want:

```toml
[dependencies]
match-engine = { git = "https://github.com/reclamation-labs/match-engine", tag = "v0.2.0" }
```

Not writing Rust? [Match Engine Server](https://github.com/reclamation-labs/match-engine-server) offers the same to bots and servers in any language.

A whole duel:

```rust
use match_engine::conduct::ReadyAnswer;
use match_engine::engine::{Engine, EngineOptions, FormatSettings, JoinRequest, Room};
use match_engine::format::Format;
use match_engine::ratings::Ranking;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Use a new name each time your server starts.
    let mut engine = Engine::new("my-zone-run-1", EngineOptions::default())?;
    engine.register(FormatSettings::new(Format::equal_sides("duel", 2, 1, 1)?))?;

    engine.join(JoinRequest::solo("pilot-a", 1500, &["duel"]))?;
    engine.join(JoinRequest::solo("pilot-b", 1540, &["duel"]))?;

    // There is room for one match.
    let round = engine.form_matches(Room::Matches(1), &[])?;
    let duel = &round.formed[0];
    engine.answer(duel, "pilot-a", ReadyAnswer::Accepted)?;
    engine.answer(duel, "pilot-b", ReadyAnswer::Accepted)?;

    let capability = engine.start(duel)?;
    // ... the game is played on your server ...
    engine.advance_to(90_000)?;

    let winner = engine.match_record(duel)?.found.side_of("pilot-a").unwrap();
    engine.report_result(&capability, &Ranking::winner(winner, 2)?)?;
    Ok(())
}
```

## What it does

| Part | What you get |
| --- | --- |
| Formats | 2 to 16 sides of 1 to 32 players, up to 64 in a match. Sides may differ in size and may start smaller. Up to 16 formats at once |
| Groups | Friends who queue together play on the same side |
| Forming matches | Full and balanced matches, rating limits that relax with waiting, and patience: after a set time, the longest wait comes before a fuller match |
| Looking ahead | A short wait for a better match when more players are expected, always with an end |
| Ready checks | Everyone must accept in time. If someone does not, the others return to the queue with their waiting time |
| Broken commitments | Points and waiting penalties for declining, not answering or leaving early. You set the rules; by default there are none |
| Places | A server, arena or slot is never given to two matches and stays taken until you say it is clear |
| Results | A ranking of the sides, with ties. It counts once, however often it is reported |
| Ratings | None, a fixed step, a simple Elo-style rule, or your own function |
| MMR | Elo, Glicko, OpenSkill or your own, for 1v1 to 32v32 and free-for-all. Clear wins, substitutes, casual matches and what each player did can count. See the [MMR guide](docs/mmr.md) |
| Ladders | Placement matches, ranks, leaderboards for a month or for ever, seasons, records with and against each other. Wrong results can be taken back, and new rules work out the past again |
| SubSpace | 35 ready-made modes: SVS, Trench Wars, Extreme Games, Powerball, Hockey and free-for-all, from 1v1 to 16v16 |
| Even teams | The fairest split of whoever is there |
| Events | Every change, in order, for your logs, displays or storage |

The same calls always give the same answers on the same build. Between platforms, an MMR may differ in the last digits. A call that fails changes nothing.

## Examples

```sh
cargo run --offline --example NAME
```

| Name | Shows |
| --- | --- |
| `single_match` | One duel, from the queue to a cleared place |
| `team_match` | Four against four with a group, a decline, a penalty and a player who leaves early |
| `mmr` | An evening of 4v4 base duels: balanced teams, a leaderboard, and which rules fit best |
| `any_zone` | Six kinds of match in one engine, and hockey that waits for a fuller game |
| `external_links` | Following events, and linking matches to recordings of your own |
| `population_sim` | [A study](docs/population-study.md) of how settings change waiting and balance (use `--release`) |
| `rating_sim` | [A study](docs/rating-study.md) of the two built-in rating rules |
| `skill_sim` | [A study](docs/rating-study.md#mmr) of the rating systems for every size of team (use `--release`) |

## Limits

- State is in memory only. A restart loses the queue, running matches, penalties and history.
- There is no network interface in the library. Your program must check who players and servers are before it calls the engine.
- No game server integration is included, and compatibility with any server is not claimed.
- Everything has been tested with invented players only. The ratings and the MMR are not calibrated for any game.
- Very large or strict formats may get a good match rather than a proven best one. The engine says which it is.
- Rust 1.100.0 is the only version that is tested.

## Documentation

- [MMR guide](docs/mmr.md): rating systems, ladders and SubSpace modes.
- [Integration guide](docs/integration.md): how to connect a server, step by step.
- [Forming matches](docs/formation.md): formats, limits, patience, looking ahead and penalties in detail.
- [What is tested](docs/acceptance.md): every requirement and its evidence.
- [Requirements](docs/foundation.md) and [roadmap](docs/roadmap.md).
- [Contributing](CONTRIBUTING.md), [security](SECURITY.md) and [changelog](CHANGELOG.md).

`cargo doc --offline --open` builds the reference for every type and function.

## License and brand

Match Engine and its documentation are under the [MIT License](LICENSE). Copyright (c) 2026 Reclamation Labs LLC. The separate [brand policy](BRAND.md) covers names and marks and does not restrict the rights the license grants. The license does not extend to other software, services or assets.

---

[Reclamation Labs](https://github.com/reclamation-labs) · support@subspacereclamation.com

Preserving SubSpace's heritage. Engineering its future.
