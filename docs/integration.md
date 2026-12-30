# Integration guide

How to connect a game server to Match Engine. It assumes you have run the quick start in the [README](../README.md). All names below are in `match_engine::engine` unless another module is named.

## Who does what

| Your program | The engine |
| --- | --- |
| Knows who the players are and what their ratings were | Keeps the queue and the matches |
| Supplies the time | Ends ready checks and start times that ran out |
| Tells players about their match and collects answers | Decides who plays whom, on which side |
| Runs the game and decides the result | Records the result once and works out new ratings |
| Stores what must survive a restart | Reports every change as an event |

Keep one `Engine` in one place, for example behind a lock or in one task. Calls do no input or output and never wait for anything. Most are quick, but `form_matches` can work for seconds when the queue is very large; see [Large queues](#large-queues).

Ids of players, groups, formats and places are 1 to 64 bytes without control characters. They are compared exactly, so give each player one id everywhere.

## 1. Create the engine

```rust
let mut engine = Engine::new("zone-2026-05-01T18:00", EngineOptions::default())?;
```

The name becomes part of every `MatchRef`. **Use a new name for every run**, so that match 1 of today is never taken for match 1 of yesterday. The engine cannot check this.

`EngineOptions` holds the look-ahead rules, the search limit, the penalty rules and two memory limits. By default there is no look-ahead and there are no penalties.

## 2. Register formats

```rust
engine.register(FormatSettings::new(Format::equal_sides("duel", 2, 1, 1)?))?;
engine.register(
    FormatSettings::new(Format::equal_sides("hockey", 2, 4, 6)?)
        .with_ready_ms(20_000)                  // time to accept; default 15 s
        .with_start_ms(60_000)                  // time for you to start; default 60 s
        .with_rating(RatingPolicy::Elo)         // default: unrated
        .with_after_match(AfterMatch::Requeue), // default: players leave
)?;
```

You can add up to 16 formats at any time. They cannot be changed or removed. [Forming matches](formation.md) explains the formats themselves.

## 3. Players join

```rust
engine.join(JoinRequest::solo("pilot-a", 1500, &["duel", "hockey"]))?;
engine.join(JoinRequest::group("wing", vec![Player::new("pilot-b", 1400), Player::new("pilot-c", 1600)], &["hockey"]))?;
```

A player is in one place only: absent, in the queue, or in a match. `engine.player(id)` says which.

- A solo player queues as a group named after the player, so a group must not have the id of a player: that player could not join alone and would get `DuplicateGroup`. If players choose the names of groups, add a prefix such as `group:`.
- `EngineError::Blocked` lists the blocked players and until when. Show it to them.
- `leave_queue` takes the whole group out, because it is no longer the group that joined. It returns the entry so that the others can join again.
- `update_rating` changes a waiting player's rating and keeps the waiting time.
- The queue and the running matches together hold up to 1,024 groups.

## 4. Move time and form matches

Do this whenever something changed, and about once a second:

```rust
engine.advance_to(now_ms)?;
let round = engine.form_matches(Room::Places(&free_places), &[])?;
for reference in &round.formed {
    let record = engine.match_record(reference)?;
    // Ask the players on record.found.sides whether they are ready.
}
```

Time is in milliseconds and never goes back. Use a steady clock, not the time of day. Deadlines are only acted on in `advance_to`; a deadline itself is already too late.

`Room` says how many matches you can take on:

- `Room::Places(&[...])` names free places. The best match gets the first one. Use this if the engine should watch your places.
- `Room::Matches(n)` is a number. You find the places yourself.

If a place in the list is still taken, the whole call is refused.

`round.remaining` explains what happens now in each format. `Hold` has a time at which to ask again, `NoMatch` has the reason, and `Start` is a match that had no room.

The second argument lists groups you expect soon. It only matters if you turned on holding in the look-ahead rules.

### Large queues

The work of `form_matches` always has a bound, but at the maximum it can take seconds, and the engine can do nothing else meanwhile. Measured on one desktop computer, in a release build, with 1,024 groups of one to four that all wait for the same 16 formats of 4 against 4, without look-ahead:

| Queue and settings | Room for 1 | Room for 20 | Room for all |
| --- | --- | --- | --- |
| Ratings 800 to 2200, default search limit | 0.15 s | 0.4 s | 2.6 s |
| The same, search limit 20,000 | 0.11 s | 0.2 s | 0.8 s |
| The same, default search limit, rating limits that relax | 0.06 s | 0.1 s | 0.2 s |
| Extremely spread ratings, default search limit | 0.8 s | 2.1 s | 7.8 s |

Look-ahead adds to this: the last case took 1.7 s with room for one match and up to 16 s with room for all. Debug builds are many times slower. If your queue can grow large:

- offer room for a few matches in each call, and call again;
- lower the `search_limit` in `EngineOptions`, which can give less balanced or fewer matches;
- give your formats rating limits;
- run the engine away from the game loop, for example in a thread of its own.

The ready time counts from the engine's clock when the match was formed, so a slow call uses up part of it. If your program has stalled, first pass on the answers that arrived meanwhile with `answer`, and only then call `advance_to`. If you move the clock past a ready deadline first, the check fails and players who did answer in time count as `NoAnswer`.

## 5. The ready check

```rust
engine.answer(&reference, "pilot-a", ReadyAnswer::Accepted)?;
```

It returns the state of the match. When the last player accepts, the state is `Ready`.

Any other answer ends the match at once, also after everyone accepted and until it starts:

| Answer | Player | Penalty points |
| --- | --- | --- |
| `Declined` | Leaves | As for a decline |
| `NoAnswer`, or nothing before the time is over | Leaves | As for no answer |
| `Disconnected` | Leaves | None |

Other groups go back to the queue with their waiting time. A group with a member who did not accept is dissolved. The event `Dissolved` lists its innocent members. They are not in the queue; ask them and let them join again with `JoinRequest::with_waiting_since`.

## 6. Start and play

```rust
let capability = engine.start(&reference)?;
```

Keep the `HostCapability` until the match is over: it is the only way to report the result, and it is given once. If it is lost, you can only cancel. It works for its own match in its own engine. It protects against mix-ups inside your program and is not a secret to send over a network.

If you do not start in time, the match is cancelled, nobody is penalized and everyone goes back with their waiting time.

If a player leaves for good, call `report_left_early`. It records the penalty points. The match goes on, and the player belongs to it until it ends. Whether a short disconnect counts is up to you.

A match being played has no time limit. Call `cancel` for one that will never finish.

## 7. The result

A result is a ranking of sides, in the order of `record.found.sides`:

```rust
let winner = engine.match_record(&reference)?.found.side_of("pilot-a").ok_or("not in this match")?;
engine.report_result(&capability, &Ranking::winner(winner, 2)?)?;  // one winner
// Ranking::draw(2)                        everyone tied
// Ranking::from_places(&[2, 1, 2, 4])     any order, lowest is best, equal is tied
```

| Reported again | Answer |
| --- | --- |
| The same ranking | `AlreadyRecorded`, nothing changes |
| A different ranking | `ResultConflict` with the recorded one |
| After the match was forgotten (see Memory) | `ForgottenMatch` |

New ratings are in `match_record(..).settlement`. **Store them**: the engine keeps ratings only for players in the queue. They are worked out from the ratings that players had when the match was formed.

What happens to the players depends on the format. With `Leave` they are absent. With `Requeue` whole groups go back with new ratings and a waiting time that starts now, except a group with a member who left early. The same rule applies if you cancel a match that is being played.

## 8. Clear the place

```rust
engine.confirm_clear(&reference)?;
```

Call this when the place is really empty. Until then the engine does not accept it for another match, even though the match is over. If you never call it, the place stays taken. Calling it twice is harmless.

## Ratings

| Policy | Rule |
| --- | --- |
| `Unrated` | Nothing changes |
| `FixedStep { step }` | For each pair of sides, the better placed side takes an equal share of the step from the other, rounded to a whole point and at least one point unless the step is zero |
| `Elo` | The same in pairs, but the change depends on how likely the result was. At most 32 points with two sides |
| `Custom { version }` | Your own function, added with `register_rating_model` |

Each pair is rounded on its own, so with more than two sides the total for a side can differ from the step or go past 32. A step of 16 can give 20 points with 11 sides, a step of 1 gives the winner 15 with 16 sides, and `Elo` can give up to 36.

Every member of a side gets the same change. The changes of all sides add up to zero. With sides of equal size, no points are made or lost.

With sides of different size, the built-in rules compare averages and do not know that being outnumbered is harder, and the total of all ratings can change. Leave such formats unrated or supply your own function.

A custom function gets the ratings of each side and the ranking, and returns new ratings in the same shape. If it reports a failure or returns another shape, the result is not recorded and you can try again or cancel. It must be quick, give the same answer each time and not panic.

## Events

```rust
let mut newest = 0;
for event in engine.events() {
    // store it, show it, send it
    newest = event.number;
}
engine.mark_read(newest)?;
```

Every change is one event, numbered from 1 without gaps. Calls that change nothing add none; neither does the clock alone.

## Memory

| What | Limit |
| --- | --- |
| Ended matches | `max_ended_matches`, 1,000 by default. The oldest are forgotten first |
| Unread events | `max_events`, 10,000 by default. The oldest are dropped first, and `lost_events` counts them |
| Queue and running matches | 1,024 groups |
| Penalty records | One for each player with points or a block. Call `remove_settled_standings` now and then |
| Places | One for each place not yet cleared |

Read events more often than the limit fills. If `lost_events` has grown, read the state again with `queue`, `live_matches` and `ended_matches`.

Remember enough ended matches to cover the longest time in which a result may be reported twice.

## Errors

A call that returns an error has changed nothing, so it is always safe to correct it and try again. Errors that come from a mistake in your program, such as `WrongInstance` or `TimeWentBack`, are worth logging.

## After a restart

Everything is gone: queue, matches, penalties, history. Start with a new name and let players join again. Results of old matches cannot be reported to the new engine. If penalties or ratings must survive, store them from the events and the match records.

## What the engine does not do

It does not check who is calling, keep different places from disturbing each other, judge whether a result is true, move players between servers, or store anything.
