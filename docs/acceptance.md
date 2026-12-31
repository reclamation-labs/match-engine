# What is tested

Each requirement in [foundation.md](foundation.md) has tests that carry its number in their name, so `e4_` finds everything about E4. Tests cover what must work and what must be refused. All players are invented; nothing here is evidence about a live server.

## Run the checks

```sh
cargo fmt --all -- --check
cargo clippy --offline --all-targets -- -D warnings
cargo test --offline --all-targets
cargo test --offline --release --all-targets
cargo test --offline --doc
```

The simulations make the debug tests take about a minute.

## Where to look

| Requirements | File in `tests` | What is checked |
| --- | --- | --- |
| F1 to F3 | `format_contract.rs`, `formation_contract.rs` | Every example format, the bounds and one step past them |
| G1 to G4, M1 to M8 | `formation_contract.rs` | Small queues against a brute-force search written for the test; large queues against every rule; patience over eight hours of arrivals |
| L1 to L7 | `look_ahead_contract.rs` | Holds always end, no player in two matches, long random runs |
| R1 to R6 | `conduct_contract.rs` | The host's weights and ladder, recovery, pardons, failed ready checks |
| E1 to E14 | `engine_contract.rs` | See below |
| E9 | `ratings_contract.rs` | Known cases, 6,003 pairs of averages and results, and 20,000 random matches of 2 to 16 sides |
| The MMR | `skill_contract.rs` | 15,000 duels against Glicko written out a second time, OpenSkill against the answers of the JavaScript library openskill 4.1 to nine decimals, Elo against the rule of the engine, 5,000 random matches of 2 to 16 sides in every system, and that doing what is expected leads nowhere |
| Even teams | `teams_contract.rs` | Every possible split up to ten players, groups that stay together, 64 players, and groups that cannot be split |
| Ladders | `ladder_contract.rs` | Reports in any order, taken back and corrected ones, new rules, changes the past cannot take, text there and back, boards and seasons |
| SubSpace modes | `subspace_contract.rs` | Every mode with the engine and a ladder |
| E2 to E13 together | `engine_simulation.rs` | See below |

## The engine, requirement by requirement

| | Main tests in `engine_contract.rs` |
| --- | --- |
| E1 | Settings are checked, cannot be replaced, and stay with a match. A new format does not disturb a running hold |
| E2 | Nobody joins twice, alone or in a group. Group ids are unique while in use. Leaving takes the whole group |
| E3 | A blocked player is refused alone and in a group, up to the last millisecond, with the names and times |
| E4 | No more matches than there is room, the preferred match first. A place is refused while it is held, and a late second confirmation never frees it from a newer match |
| E5 | One missing answer is enough to fail. The deadline itself is too late. A decline harms nobody else |
| E6 | A start that never comes costs nobody anything. A match starts once |
| E7 | A capability is refused by another match and by another engine with the same name. Uneven sides and sixteen sides use the same path |
| E8 | The same result again changes nothing, even when its players are in a new match. A different one is refused |
| E9 | Each policy, failing functions, answers of the wrong shape, and the ends of the number range |
| E10 | Players leave, or return with new ratings and a fresh waiting time |
| E11 | The match goes on when a player leaves. The others are not blamed |
| E12 | The events of a whole match in order. History and events stay within their limits, and lost events are counted |
| E13 | Wherever a call is refused, the complete private state is compared before and after |
| E14 | References and capabilities of another run are refused by every call |

## The simulations

`engine_simulation.rs` drives the engine with random calls, sensible and not, and predicts the outcome with a small model that shares no code with it. After every call it compares where each player is, how long each has waited, penalties, matches, places, events and limits. It does not predict which match is chosen; it checks that the choice is allowed.

- **Random calls:** 12 runs of 4,000 steps with five formats and up to six places.
- **A whole evening:** two hours with 160 people, duels, 4v4, 10v10, a free-for-all and hockey that can start smaller. People decline, do not answer, disconnect and leave early; starts come late or never; matches are cancelled; every result is reported twice and then contradicted.
- **A long run:** more than 800 matches between 24 people, to show that memory stops growing.

## What is not shown

- Behavior with a real game server, a real network or real players.
- That ratings predict anything in your game.
- Speed. The figures in [forming matches](formation.md) are measurements on one computer.
- That a match from a bounded search is the best one. The engine says when that applies.
