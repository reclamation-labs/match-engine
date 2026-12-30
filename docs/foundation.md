# A foundation for any zone: requirements

This document says what Match Engine must do to serve any SubSpace zone or similar multiplayer game. Each requirement needs a test. It describes behavior, not a particular implementation. The status table at the end says what exists.

## Principles

1. **The zone owns the game.** Match Engine decides who plays whom and what happens around a match. Hits, goals, flags, scores and the end of a match belong to the host.
2. **A format is data.** A new format needs a description, not new engine code. The engine never contains the name of a game mode.
3. **Same input, same answer.** The caller supplies the time. Results never depend on input order, a random source or the machine's clock.
4. **Bounded work.** Every search has a stated limit and reports how much of it was used.
5. **Say why.** Every decision carries the reasons a host needs to explain it to players.
6. **No dependencies.** Standard library only, no unsafe code, no storage, no network.

## 1. Formats

A format has a name and a list of sides. Each side has a smallest and largest size.

| Example | Sides |
| --- | --- |
| Duel | 1 and 1 |
| Team match | 4 and 4 |
| Hockey | 6 and 6, able to start at 4 and 4 |
| Ball game | 10 and 10, able to start at 7 and 7 |
| Free-for-all | eight sides of 1 |
| Uneven event | 1 against 3 to 5 |

- **F1** Two to sixteen sides, 1 to 32 players on a side, at most 64 players in a match. Anything else is refused with a typed error when the format is created.
- **F2** A format states the largest allowed difference in size between sides. Zero means equal sides. A format whose rules can never be met is refused when it is created.
- **F3** When enough players are waiting, a fuller match is preferred over a smaller one.

## 2. Groups

- **G1** Players may queue alone or as a group. A group is always placed whole on one side, or not placed.
- **G2** A group too large for every side of a format is reported as such, not left waiting silently.
- **G3** A group's waiting time counts from when the group joined.
- **G4** A host may add rating points to a group for playing together. The default is none.

## 3. Forming a match

- **M1** Balance compares the average rating of the sides. With more than two sides, it compares the strongest and weakest.
- **M2** A format may limit the balance gap and the spread between the highest and lowest player. Each limit starts strict, relaxes with waiting time at a stated rate and stops at a stated ceiling. A match outside its limits is never proposed.
- **M3** Among equally full matches, the one that serves the longest-waiting group comes first. Once a group is out of patience (M8), the longest wait comes before a fuller match. A group that cannot be placed must not block everyone else.
- **M4** Candidates do not have to be neighbors in the queue.
- **M5** Among acceptable matches the order of preference is: more players, then serves the longest wait, then best balance, then smallest spread, then a stable tie-break by identity.
- **M6** Small cases are searched completely and tests compare them with a brute-force answer. Large cases may use a bounded search. The result says which was used and how many arrangements were examined.
- **M7** A 10 against 10 match from a queue of 64 finishes within the default limit.
- **M8** Nobody is passed over forever. A format states a patience time. Once a group has waited that long, serving the longest-waiting group that can be placed comes before a fuller match. The time has a sensible default and can be turned off only on purpose. It also applies when several formats compete for the same players, and look-ahead may not hold or keep players in a way that defeats it.

## 4. Looking ahead

Starting the first possible match is not always the best choice. A better one may be seconds away.

- **L1** The host may supply players expected soon, for example from a match about to end, each with an estimated time.
- **L2** The answer is one of: start now, hold until a stated time with a reason, or not enough players.
- **L3** Holding is chosen only when the expected match is fuller, or better balanced by at least a margin set by the host.
- **L4** A match that could start is never held longer than the host's limit, counted from the moment it first became possible. Expected players who never arrive cannot extend it.
- **L5** Players may wait for several formats at once. No player is proposed for two matches.
- **L6** When a larger format is nearly full, its waiting players may be kept from smaller formats for a limited time. How near and how long are set by the host.
- **L7** With look-ahead turned off, the answer is exactly that of section 3.

## 5. Renegs

A reneg is a player who breaks a commitment: declines a match, does not answer the ready check, or leaves early.

- **R1** The host sets the weight of each kind and a ladder of waiting penalties. The library contains no fixed punishment.
- **R2** Standing improves after clean matches, and with time, at rates set by the host.
- **R3** The host may pardon a player. A disconnect is not a reneg unless the host reports it as one.
- **R4** After a failed ready check, those who accepted keep their waiting time. Those who declined or did not answer are not returned to the queue automatically, so the same failed match cannot repeat.
- **R5** If one member of a group reneges, only that player is penalized. The group leaves the queue, because it is no longer the group that joined.
- **R6** Records that no longer matter can be removed, so memory does not grow without limit.

## 6. Running a match

One engine runs every format from the queue to the result. There is no second, smaller path for some team sizes.

- **E1** The host registers formats, each with its own settings: ready time, start time, rating policy, and what happens to players afterwards. Settings are fixed for a match once it is formed.
- **E2** A player has one place in the engine: queued (alone or in a group, for one or more formats), in a match, or absent. A player can never be in two matches.
- **E3** A blocked player cannot queue, alone or in a group, until the penalty ends. The refusal says who is blocked and until when.
- **E4** The host asks for decisions and says how many matches it can start, or names the free places. Matches are formed in the planner's order. A place is never given to two matches and stays taken until the host confirms it is clear.
- **E5** Every member must accept before the ready time ends. When a check fails, section 5 decides who returns to the queue, and renegs are recorded.
- **E6** A match everyone accepted has a start time limit. If the host does not start it, it is cancelled, nobody is penalized and everyone keeps their waiting time.
- **E7** Only the holder of the match's own capability can report its result. A result is a ranking of the sides, with ties allowed, so it fits two sides, many sides and free-for-all.
- **E8** A result counts once. An identical retry changes nothing and says so. A different second result is refused.
- **E9** Ratings may be unrated, a fixed step or a function the host supplies, for any number and size of sides. The rules for more than two sides and for unequal sides are stated and tested. A failing function changes nothing.
- **E10** After a match, players leave the queue by default. A format can return them to it with a fresh waiting time.
- **E11** A player can be reported as having left early during a match. The match goes on until the host reports a result or cancels it.
- **E12** Every change emits one typed event in order. The host reads events and marks them read. History and events are kept within limits the host sets, and advancing the clock alone emits nothing.
- **E13** A failed call changes nothing.
- **E14** The engine a server uses covers all of this, with references that cannot be confused between two runs of the engine.

## Later stages

Ratings with uncertainty for any number of sides, positions such as a goalkeeper, captains and picking, substitutes and refilling a side, saving and restoring state, and a language-neutral interface so that servers written in C, C# or anything else can use the engine without Rust.

## Status

| Section | State |
| --- | --- |
| 1. Formats | Implemented in `format`, with tests |
| 2. Groups | Implemented in `formation`, with tests |
| 3. Forming a match | Implemented in `formation`, with tests. Cases too large for a complete search return a good match, not a proven best one, and can miss the longest-waiting group (M8) when many sides meet tight limits |
| 4. Looking ahead | Implemented in `formation`, with tests |
| 5. Renegs | Implemented in `conduct`, with tests |
| 6. Running a match | Implemented in `engine` and `ratings`, with tests. Tested with invented players only |
| Later stages | Not started |
