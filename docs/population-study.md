# Population study

How the rating limits of a format change waiting, balance and the number of matches. The players are invented, so this shows how the settings work, not how a real zone would do.

    cargo run --offline --release --example population_sim
    cargo test --offline --example population_sim

## Method

Every run uses one `Engine` for ten minutes in steps of one second. In each step people arrive, those who have lost patience leave, finished matches are settled, and the engine forms matches for the free room. Everyone accepts at once and nobody comes back after a match. A match takes 30 seconds.

Ratings fall in three equal bands around 800, 1100 and 1400, up to 100 points either side. Each person is willing to wait between 30 and 180 seconds. A fixed generator makes the same people for every setting. Results are totals over six seeds.

| Scenario | Match | Room for | Arrivals |
| --- | --- | --- | --- |
| quiet-duel | 1 against 1 | 1 match | 1 every 25 s |
| steady-2v2 | 2 against 2 | 2 matches | 1 every 4 s |
| crowded-4v4 | 4 against 4 | 2 matches | 8 every 10 s, more than can play |
| roomy-4v4 | 4 against 4 | 4 matches | 8 every 10 s |

| Setting | Limit |
| --- | --- |
| Open | None. This is the default |
| BalanceLimit | Side averages within 50 points, and 5 more for each second of waiting |
| SpreadLimit | All players within 200 points, and 10 more for each second |
| TightSpread | All players within 100 points, and 2 more for each second |

## Results

*Gap* is the average difference between the two side averages. *Spread* is the average difference between the highest and lowest rated player in a match. *95%* is the wait that 95 in 100 players did not exceed. Waits count only people who played. Numbers are cut off after one decimal.

| Scenario | Setting | People | Played | Gave up | Still waiting | Mean wait (s) | 95% (s) | Gap | Spread |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| quiet-duel | Open | 144 | 144 | 0 | 0 | 12.5 | 25 | 281.3 | 281.3 |
| quiet-duel | BalanceLimit | 144 | 122 | 19 | 3 | 21.9 | 55 | 130.4 | 130.4 |
| quiet-duel | SpreadLimit | 144 | 140 | 2 | 2 | 15.8 | 50 | 271.4 | 271.4 |
| quiet-duel | TightSpread | 144 | 112 | 26 | 6 | 23.2 | 80 | 82.8 | 82.8 |
| steady-2v2 | Open | 900 | 888 | 0 | 12 | 6.0 | 12 | 91.3 | 506.1 |
| steady-2v2 | BalanceLimit | 900 | 888 | 0 | 12 | 7.6 | 20 | 56.1 | 483.6 |
| steady-2v2 | SpreadLimit | 900 | 880 | 2 | 18 | 11.7 | 32 | 52.3 | 299.4 |
| steady-2v2 | TightSpread | 900 | 828 | 37 | 35 | 20.9 | 56 | 14.8 | 115.0 |
| crowded-4v4 | Open | 2880 | 1920 | 665 | 295 | 40.4 | 120 | 0.3 | 163.0 |
| crowded-4v4 | BalanceLimit | 2880 | 1920 | 665 | 295 | 40.4 | 120 | 0.3 | 163.0 |
| crowded-4v4 | SpreadLimit | 2880 | 1920 | 692 | 268 | 43.1 | 120 | 0.0 | 122.4 |
| crowded-4v4 | TightSpread | 2880 | 1880 | 721 | 279 | 44.7 | 120 | 0.0 | 84.1 |
| roomy-4v4 | Open | 2880 | 2880 | 0 | 0 | 0.0 | 0 | 10.4 | 661.4 |
| roomy-4v4 | BalanceLimit | 2880 | 2880 | 0 | 0 | 0.1 | 0 | 10.1 | 661.0 |
| roomy-4v4 | SpreadLimit | 2880 | 2840 | 6 | 34 | 8.7 | 30 | 1.0 | 331.1 |
| roomy-4v4 | TightSpread | 2880 | 2768 | 37 | 75 | 14.2 | 40 | 0.9 | 143.9 |

## What it shows

- **Limits do nothing about people who are not there.** In quiet duels without a limit, matches are 281 points apart on average. A balance limit brings that to 130, but 19 of 144 people give up instead of none, and the average wait grows from 12 to 22 seconds.
- **With a steady stream, a loose limit is cheap.** In 2v2 the balance limit lowers the gap from 91 to 56 for less than two seconds of waiting. The spread limit also brings the levels in a match closer, at twice the wait.
- **A crowd balances itself.** When far more people wait than can play, sides are almost equal without any limit, and the balance limit changes nothing at all. Then only more room lets more people play.
- **Without a crowd, balance is not the same as similar levels.** In roomy 4v4 the sides are within about 10 points, yet strong and weak players share a match: the spread is 661. The spread limit halves that, and the average wait goes from none to 9 seconds.
- **A tight limit costs matches.** TightSpread has the most people giving up in every scenario.

So start without limits, look at the matches you get, and then add the limit that addresses what you see. No setting was best everywhere, and none is recommended for a real zone.

## Limits of this study

It has solo players only, one format at a time, no declines, no returning players and no looking ahead. Patience for groups is not measured here; [forming matches](formation.md) has figures for that. People who gave up or were still waiting are not in the waits, so compare waits together with those columns. Six seeds are enough to see large differences, not small ones.
