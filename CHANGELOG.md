# Changelog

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
