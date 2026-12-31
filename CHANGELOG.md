# Changelog

## 0.2.0 (2026-12-31)

- `skill`: an MMR with Elo, Glicko, OpenSkill (Plackett-Luce and Bradley-Terry) or a system of your own, for 2 to 16 sides of any size. Clear wins, substitutes, casual matches and what teammates did can count.
- `ladder`: standings, placement matches, ranks, leaderboards, seasons and records. Results can be taken back or corrected, rules can change, and everything is worked out again. Saves to text and reads it again.
- `ladder::Ladder::review`: which rules would have predicted your own matches best.
- `subspace`: 35 ready-made modes from SVS 1v1 to Powerball 16v16.
- `teams`: two even teams out of whoever is there.
- Example `mmr`, an evening of 4v4, and `skill_sim`, a study with invented players.

Nothing in 0.1.0 has changed.

## 0.1.0 (2026-12-30)

First developer preview.

- One engine from the queue to the settled result, for matches of 2 to 16 sides with 1 to 32 players each.
- Formats described as data: sizes, uneven sides, smaller starts, rating limits that relax with waiting, and patience.
- Groups that stay together, and players who wait for several formats at once.
- A planner that serves up to 16 formats and can wait a limited time for a better match.
- Ready checks and start times that return blameless players to the queue with their waiting time.
- Penalties for broken commitments, with rules set by the host.
- Places that are held by one match until they are cleared.
- Results as a ranking of the sides, counted once, reported only with the match's own capability.
- Ratings: none, a fixed step, a simple Elo-style rule for any number of sides, or a function of the host.
- Numbered events and match history, kept within limits set by the host.
- Examples for each part and two studies with invented players.

Known limits: state in memory only, no network interface, no server integration, ratings not calibrated for any game. Distributed as source under the MIT License; not published to a package registry.
