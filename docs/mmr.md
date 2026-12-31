# MMR guide

Three modules, each usable alone:

| Module | For |
| --- | --- |
| `skill` | The rating itself: what a result does to the players |
| `ladder` | Everything around it: standings, ranks, boards, seasons, corrections |
| `subspace` | Ready-made rules for the usual SubSpace matches |

```sh
cargo run --release --example mmr
```

## Start with a mode

```rust
use match_engine::ladder::{Ladder, Pilot, Report};
use match_engine::ratings::Ranking;
use match_engine::skill::clearness;
use match_engine::subspace;

let mode = subspace::mode("tw-javelin-5v5").unwrap();
let mut ladder = Ladder::new(mode.ladder_rules())?;

let team = |names: [&str; 5]| names.map(Pilot::new).to_vec();
let sides = vec![team(["a", "b", "c", "d", "e"]), team(["f", "g", "h", "i", "j"])];
ladder.record(
    Report::new("match-1", 1_798_750_000_000, sides, Ranking::winner(0, 2)?)
        // The winners died 31 times and the losers 50.
        .with_margin(clearness(31, 50)),
)?;
# Ok::<(), Box<dyn std::error::Error>>(())
```

| Keys | Sizes |
| --- | --- |
| `svs-…` | 1v1, 2v2, 3v3, 4v4, 5v5 |
| `tw-warbird-…`, `tw-javelin-…` | 1v1, 2v2, 4v4, 5v5 |
| `tw-basing-…` | 5v5, 8v8 |
| `eg-baseduel-…` | 1v1, 2v2, 4v4, 5v5, 10v10 |
| `eg-flags-…` | 5v5, 10v10 |
| `pb-…` | 1v1, 2v2, 4v4, 5v5, 8v8, 16v16 |
| `hockey-…` | 2v2, 4v4, 6v6, and `hockey-pickup` with 4 to 6 a side |
| `ffa-8`, `ffa-16`, `koth-4x2` | Free-for-all, and four pairs |

Anything else: `Mode::new("my-mode", "My mode", 3, 6)` is three sides of six.

**One ladder for each mode.** A good duelist is not yet a good baser. To give somebody a better start in a new mode, `seed` them with a skill from another one and a higher uncertainty.

## Which rating system

| | Elo | Glicko | OpenSkill |
| --- | --- | --- | --- |
| Easy to explain | Best | Good | Hard |
| Knows how sure it is | No | Yes | Yes |
| Places a strong newcomer in duels | Slow | Fastest | Fast |
| Teams | Average of the players | Average of the players | Sum of the players |
| Four against three | Ignored | A number you set | Counts by itself, a lot |
| Many sides | As pairs | As pairs | The whole order at once |

The modes use Glicko for duels and OpenSkill for the rest. That is a choice, not a law. Once a ladder has a few hundred matches, let them decide:

```rust,ignore
for mmr in [Mmr::elo(), Mmr::glicko(), Mmr::openskill()] {
    println!("{:?}", ladder.review(&mmr, 100)?);
}
ladder.set_rules(LadderRules::new(Mmr::openskill()))?; // the past is worked out again
```

A loss of 0.25 is tossing a coin. If your teams are balanced well, nobody can do much better, so compare the rules with each other and not with zero.

Your own system is a function: `System::Custom`. Margins, casual matches and comparing teammates work with it too.

## What can count besides the result

All of this is off until you report it.

| | Report | What it does |
| --- | --- | --- |
| Clear wins | `margin` from 0 to 1, for example with `clearness` | Up to half as much again. Less for a favorite, who was expected to win clearly |
| Substitutes | `share`, the part of the match somebody played | Someone who came in for a quarter gains and loses about a quarter |
| Casual matches | `stake` from 0 to 1 | 0.5 counts half. 0 is kept, but moves nothing: matches against bots, or a league with ratings of its own |
| What each did | `performance`, any number that is twice as high for twice as much | Compares teammates with each other |

### Comparing teammates

A team result says little about one player of five. If you can measure what each pilot did, ratings become right much sooner: [in the study](rating-study.md#mmr) the error in 4v4 falls from 146 points to 54.

Every pair of teammates is a small duel. Somebody rated 300 points higher is *expected* to do twice as much, and gains nothing by it. So a good pilot who plays as usual stays where they are, and does not climb for ever as with a plain bonus for kills.

**Pilots will chase what you measure.** Kills alone make people leave the flag room. Take something that wins matches, such as kills, assists and time alive in an SVS match, or goals, assists, saves and steals in Powerball. If you have nothing like it, report nothing.

## Ladders

- `record` counts a match once and says what it did: the chances before it, and for each player the skill and rank before and after.
- `skill(player, now)` is what to queue somebody with. Doubt has grown if they were away.
- `board(active_since)` has everybody after their placement matches. `board_between(from, to, least)` is a month or an evening.
- `pair(a, b)` is their record together and against each other.
- `take_back`, `correct` and late reports work out everything since again.
- `new_season(at, keep)` moves everybody towards the start.
- `to_text` and `from_text` save and read all of it. The matches are kept as facts, so nothing is lost when the rules change.

A ladder keeps its matches in memory. A year with 50 matches of 4v4 a day needs about 20 MB.

## What it cannot do

- The numbers have never been tried on a live zone. They are starting points.
- It believes your reports. Who counts as having played, and whether somebody threw a match, is for your referees.
- It knows nothing about who works well together.
- It uses the floating point functions of the platform. The same program gives the same numbers every time, but Windows and Linux may differ in the last digits. Work the ratings out in one place and hand them on.
