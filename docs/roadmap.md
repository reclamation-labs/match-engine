# Scope and roadmap

Match Engine is a foundation for matchmaking and competition in any SubSpace zone: duels, team matches, hockey, ball games, free-for-all and formats nobody has made yet. It does not require a particular game client, server, account provider, website or database, and games other than SubSpace can use it too.

This is the intended scope, not a compatibility claim or a release schedule.

## Order of work

| Stage | What a zone gets | State |
| --- | --- | --- |
| 1. Match lifecycle | Queue, ready checks, one match per player, places, results that count once, simple ratings | Working for every format |
| 2. Any format | Formats described as data, groups, sides of 1 to 32, uneven sides, free-for-all, look-ahead, renegs | Working |
| 3. One engine | Stages 1 and 2 as one, from the queue to the result; see [the requirements](foundation.md) | Working, tested with invented players |
| 4. Ratings | An MMR with uncertainty, for any number of sides, tested with invented players | Working; the host keeps the numbers |
| 5. Team building | Captains and picking, positions such as a goalkeeper, substitutes and refilling a side | Next |
| 6. Any server | Ratings that survive a restart, and a language-neutral interface for servers not written in Rust | Working, as [Match Engine Server](https://github.com/reclamation-labs/match-engine-server). Saving the queue and running matches is planned |
| 7. First server adapter | A tested connection to one public SubSpace server | Planned |

Replays and events stay separate. The library offers match references that other tools can link to; it does not record games or schedule tournaments.

## Boundaries

The host owns gameplay, arenas, adjudication and player identity. The engine decides who plays whom, tracks the match around the game and settles the reported result once. Networking, accounts, storage and websites belong outside the core.

## Release principles

Match Engine is original software under the MIT License. Names, logos and game art are separate; see [BRAND.md](../BRAND.md). Only working features are described as features, results can be reproduced, and compatibility is claimed only where a test shows it.
