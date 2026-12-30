# Forming matches of any shape

This guide explains how matches are chosen and what the settings do: formats and their limits, patience, looking ahead and penalties. The requirements behind them are in [foundation.md](foundation.md).

Most hosts use all of this through the `Engine`, which keeps the queue and acts on the decisions; see the [integration guide](integration.md). There you give a `Format` to `FormatSettings`, and a `LookAhead`, a `SearchLimit` and a `ConductPolicy` to `EngineOptions`.

The code below calls the parts directly: `format` describes a kind of match, `formation` decides who plays whom, and `conduct` keeps track of broken commitments. You can use them like this if you have a queue of your own. They decide and do not act. Times are `u64` milliseconds on one clock chosen by the host.

A complete program with six formats in one engine is in `examples/any_zone.rs`:

    cargo run --offline --example any_zone

## Describe the match

```rust
use match_engine::format::{Format, RelaxingLimit, SideSize};

let ball_game = Format::equal_sides("ball-game", 2, 7, 10)?;      // 10v10, can start at 7v7
let everyone = Format::equal_sides("free-for-all", 8, 1, 1)?;     // eight sides of one
let uneven = Format::new(
    "one-against-many",
    &[SideSize::exactly(1), SideSize::between(3, 5)],
    4,                                                            // largest size difference
)?
.with_balance_limit(RelaxingLimit::new(50, 10, 300)?);            // 50, +10 a second, up to 300
```

A format has 2 to 16 sides of 1 to 32 players and at most 64 players with every side at its largest. It is checked when it is created and cannot change.

The two optional limits are in rating points. The balance limit applies to the gap between the strongest and weakest side average. The spread limit applies to the difference between the highest and lowest rated player. Both relax with the wait of the longest-waiting group in the match. A match outside a limit is never returned.

## Form a match

```rust
use match_engine::formation::{Group, Outcome, Player, SearchLimit, form_match};

let waiting = [
    Group::solo("pilot-a", 1500, 0)?,
    Group::new("pair", vec![Player::new("pilot-b", 1400), Player::new("pilot-c", 1600)], 2_000)?,
    // ...
];
let formation = form_match(&ball_game, &waiting, now_ms, SearchLimit::default())?;
match formation.outcome {
    Outcome::Match(found) => { /* found.sides, found.balance_gap, ... */ }
    Outcome::NoMatch(reason) => { /* tell the players why */ }
}
```

Every player is in exactly one group, and a solo player is a group of one. A group is placed whole on one side or not at all. Groups that fit no side are listed in `too_large`. A group's wait counts from its own joining time. `with_bonus` makes every member count as that many points stronger for balance; it does not change the spread.

Matches are preferred in this order:

1. more players;
2. the longest single wait;
3. the smallest balance gap;
4. the smallest rating spread;
5. queue position: joining time, then id.

### Patience

With that order alone, a group that only fits a smaller match could wait forever while fuller ones keep forming without it. So every format has a patience time, two minutes unless the host sets another. Once a group has waited that long, the first two points swap: the longest-waiting group that can be placed is served, in the fullest match that has it. `out_of_patience` on the match says so.

```rust
let hockey = Format::equal_sides("hockey", 2, 4, 6)?.with_patience_ms(180_000);
let always_full_first = Format::equal_sides("event", 2, 4, 6)?.without_patience();
```

- A patient group that cannot be placed is passed by, and the next one is tried. It blocks nobody.
- Patience never breaks a rating limit. A player whom the limits keep from everyone waits until the limits relax enough or someone suitable joins. Set a ceiling that you can accept for your rarest players.
- Patience does not keep players back. A group that wants only a large format can still wait while others who want it too leave for smaller matches. `KeepPolicy` below is for that.
- When more players arrive than matches can start, waits grow whatever the order.
- Zero patience always serves the longest wait first. A very short patience gives up fuller matches; a very long one makes some groups wait that long.

### What the search promises

`SearchLimit` counts steps. A step is one arrangement examined or one comparable unit of preparation. The default is 200,000 and one search never goes over its limit.

| `search.method` | Meaning |
| --- | --- |
| `Complete` | Proven. This is the preferred match, or there is no acceptable match |
| `Bounded` | The limit was too small for a proof. A returned match obeys every rule, but a better one may exist. With no match, the reason is `SearchLimitReached` and one may still exist |

The tests compare complete answers with an independent brute-force search. Bounded answers are checked against every rule and against simple baselines, but they carry no guarantee of quality.

Measured with the default limit on one desktop computer, in a release build, with synthetic ratings:

| Queue of 64 players, 10 against 10 | Mean time | Longest | Mean arrangements | Mean balance gap |
| --- | --- | --- | --- | --- |
| Solo players, 200 queues | 0.5 ms | 1.7 ms | 30,349 | 0.00 points |
| Groups of one to five, 200 queues | 1.3 ms | 5.2 ms | 38,572 | 0.00 points |

In these queues nobody was out of patience yet. With everybody out of patience the figures were about the same.

For groups out of patience, a complete search always serves the longest-waiting one that can be placed. A bounded search tries them first, longest wait first, and gives the early tries a large part of its steps; the rest is spread over all later tries. That is an effort, not a guarantee. It was compared with a search given 100 times more steps, on queues of 64 players in mixed groups, 60 for each case:

| Format and fixed balance limit | Same longest wait served | Shorter wait served | No match found |
| --- | --- | --- | --- |
| Two sides, 4 to 6 or 7 to 10 each, 1 to 50 points | all | none | none |
| Four sides of 5, 50 points | 54 of 60 | 6 | 0 |
| Four sides of 5, 20 points | 37 of 60 | 21 | 2 |
| Four sides of 5, 5 points | 8 of 52 | 16 | 28 |

With many sides, use limits that relax, or a larger search limit.

These are measurements, not promises. Debug builds are many times slower. Formats with many sides and many groups are the hardest: with eight sides of four, a much larger limit still improved the balance clearly.

A single call accepts at most 1,024 waiting groups. These figures are for one search. Many formats and many matches need many searches: the work is always bounded, but one `form_matches` call at the maximum of 1,024 groups and 16 formats took from 0.2 to 8 seconds without look-ahead, and up to 16 with it. The [integration guide](integration.md#large-queues) has the figures and what a host can do.

## Look ahead and serve several formats

A `Planner` decides for up to 16 formats at once. An `Entry` is a group and the formats it wants. No player is proposed for two matches.

```rust
use match_engine::formation::{Decision, Entry, HoldPolicy, KeepPolicy, LookAhead, Planner};

let look_ahead = LookAhead {
    hold: Some(HoldPolicy { max_hold_ms: 15_000, min_balance_gain: 25 }),
    keep: Some(KeepPolicy { max_missing: 1, max_keep_ms: 20_000 }),
};
let mut planner = Planner::new(vec![duel, ball_game], look_ahead, SearchLimit::default())?;
let plan = planner.decide(&waiting_entries, &expected_entries, now_ms)?;
```

In the list of expected groups, the joining time of a group is the time it is expected to arrive. Entries whose time has passed, or whose players are already waiting, are ignored.

Each format gets one decision:

- `Start`: start this match now.
- `Hold`: wait, and ask again at `until_ms` or when the queue changes. The reason is a fuller match, a better balance, or players being kept for another format.
- `NoMatch`: nothing can start, with the reason.

`LookAhead::OFF`, which is also the default, never holds. With one format it gives exactly the answer of `form_match`.

**How to call it.** The engine does this for you in `form_matches`; only call that at each `until_ms` as well. On its own: keep one planner for as long as its queue. Call it when the queue changes, at each `until_ms`, and again right after starting matches until nothing more starts. A plan names at most one match for each format, so the repeated call finds the next one.

**How a hold ends.** The planner remembers since when each format has had a possible match. A hold never goes past that time plus `max_hold_ms`. Changing the queue, renaming expected players or moving their arrival does not reset it. Only a proof that no match is possible does, or a start that leaves too few players. In a queue that is never without a possible match, holds therefore stop after the first limit until there is a break. If a held match shares waiting players with another format, the limit of that format counts too.

The limit is only as good as the calls: the planner cannot act by itself if the host does not ask at `until_ms`.

**Patience.** Across formats, a match that serves a group out of patience comes before one that does not, and among those the longest wait comes first. Each format uses its own patience time. A match for a patient group is never held, and its players are never kept for a larger format, so holds and keeps that start again and again cannot pass a group over forever. `until_ms` can be earlier than the expected arrival, because the host must ask again when the next group runs out of patience.

If the host cannot start every match of a plan, it must take them in the order of `plan.starts()`. The `decisions` list is sorted by name and is not an order of preference.

**How players are kept.** With `KeepPolicy`, when a larger format misses at most `max_missing` players for its smallest match, its waiting players are kept from smaller formats. That ends after `max_keep_ms`, counted from when the larger format became nearly full or from when the smaller one had a match, whichever was first.

**Work.** The search limit applies to each search. A plan runs one search for each format, may search the others again after each match it settles, and may use one more limit for the look ahead of each match. At most the first eight different arrival times are examined. `plan.work` has the totals.

## Broken commitments

`ConductPolicy` holds the host's rules: points for each kind of reneg, a ladder of waits, a credit for clean matches and a rate of recovery with time. The library has no punishment of its own; with an empty ladder nobody is ever blocked.

```rust
let mut ledger = ConductLedger::new(policy);
ledger.record_reneg("pilot-a", RenegKind::LeftEarly, now_ms)?;
if !ledger.standing("pilot-a", now_ms)?.may_queue() { /* refuse, and say until when */ }
```

- A block starts at the reneg and is never shortened by a later one. Clean matches lower the points but do not end a running block. A pardon clears both.
- The ledger only knows what the host records. A lost connection is not a reneg unless the host records one.
- `remove_settled` deletes records with no points and no running block. Without a recovery rate, points stay until clean matches or a pardon remove them.
- The formation functions do not consult the ledger. The engine checks standing when a player joins; a host with its own queue does that itself.

After a failed ready check, `after_failed_ready_check` takes the groups and one answer for each player:

- Everyone in the group accepted, or was `Undecided` because the check ended early: `Requeue`, with the original joining time.
- Someone did not: `Dissolved`. The group leaves the queue. Members who accepted are listed as `released`, have no penalty, and keep their waiting time if the host lets them join again with `waiting_since_ms`.
- Players who declined or did not answer are listed in `renegs`. The engine records them; a host with its own queue does that itself. `Disconnected` players are not.

## Not guaranteed

- The best match in a `Bounded` search, or that one is found.
- A longest waiting time. Patience decides who is next; it cannot create players, starts or acceptable ratings. In a bounded search it is an effort, as measured above.
- That a rating means anything. Ratings come from the host.
- Behavior on a live server. All evidence so far is synthetic.
- Storage. The planner's times and the ledger are in memory only and are lost with the process.
