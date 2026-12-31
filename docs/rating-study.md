# Synthetic rating study

Reproduce using Rust 1.100.0:

    cargo run --offline --release --example rating_sim
    cargo test --offline --example rating_sim

## Design

Twenty-four synthetic players have static latent skill values from 700 to 1620 in 40-point increments. Each of twelve fixed seeds (1,7,13,19,29,42,53,61,73,89,97,101) generates 600 games per world/team-size combination. A wrapping LCG and partial shuffle form distinct, disjoint equal rosters randomly, not by either rating policy. Modulo selection is a simple reproducible generator, not cryptographic randomness. Outcomes depend only on the latent team-mean difference and seeded noise, never on the estimated ratings. All models and starting conditions within a world/team-size/seed use exactly the same schedule and outcomes.

Two outcome worlds: Logistic samples a binary outcome with probability 1/(1+10^(-D/400)), where D is the latent team-mean gap. This is intentionally aligned with the Elo-style expected-score assumption, and therefore can favor it. NormalLike determines A victory when D plus 400 times the sum of six independent centered uniform variates is positive. This bounded noise is a sensitivity case, not a fitted normal distribution. Schedules between worlds differ because their random draw counts differ. No draws, individual contribution signals, skill changes, player departures, network or matchmaking effects are simulated.

Compare flat initial ratings (all 1160) and a deliberately reversed latent ranking with the same center. Compare the library's `elo` function (32 points at stake) and its `fixed_step` function with a step of 16. Both use expected_score on pre-match ratings to predict the binary outcome. Brier loss is the mean squared difference between that probability and the binary outcome; lower is better. Late Brier uses the final 300 games. Centered RMSE removes the mean rating error before calculating root mean squared deviation from latent skills; it measures relative skill estimation, not absolute calibration. Cohort MAE uses the same global centering and eight players per latent skill band. All measures are averages over equally sized seed runs (RMSE is mean per-run RMSE, not a pooled root). This is 192 model trajectories, 115,200 updates of match rosters over 28,800 unique scheduled games across world/team-size/seed combinations. Every match has two sides of equal size; the rules for more or unequal sides are not studied here.

## Results

| World | Team size | Start | Brier fixed / Elo | Final centered RMSE fixed / Elo |
| --- | ---: | --- | --- | --- |
| Logistic | 1 | Flat | .15987 / .16389 | 163.03 / 108.57 |
| Logistic | 1 | Reversed | .39098 / .30082 | 190.26 / 154.45 |
| Logistic | 4 | Flat | .21975 / .21526 | 344.12 / 121.93 |
| Logistic | 4 | Reversed | .29258 / .25959 | 236.57 / 143.70 |
| NormalLike | 1 | Flat | .15737 / .16206 | 170.49 / 108.60 |
| NormalLike | 1 | Reversed | .38854 / .29929 | 197.38 / 155.13 |
| NormalLike | 4 | Flat | .22189 / .21531 | 348.45 / 114.82 |
| NormalLike | 4 | Reversed | .29431 / .25936 | 238.98 / 138.37 |

The initial centered RMSE is 276.89 for flat and 553.77 for reversed starts. The Elo-style updater has lower final relative skill error in all eight combinations and lower overall and late Brier in six. Fixed-step has slightly better Brier in both flat-start duel scenarios, and lower midpoint error there, despite larger final skill error. In flat-start logistic 4v4, fixed-step midpoint RMSE 157.42 increases to 344.12 at game 600, while Elo moves from 149.33 to 121.93. These finite-horizon results do not establish asymptotic convergence. The fixed-step model lacks expectation-dependent correction and can drift apart; no assertion that this explains all observed differences or applies to live players. The executable also reports band-specific absolute error.

## Interpretation and limits

This evidence supports offering the Elo-style function as an optional, transparent baseline. It does not show that it is the best rule for any game. Formats are unrated unless the host chooses a rule. K32 versus fixed16, team means, the two outcome worlds, random schedules, seed count, equal game counts and starting states are provisional choices. No confidence intervals, parameter tuning, calibrated live data, uncertainty estimates, individual contribution models or causal player-experience claims. Prediction quality and skill recovery are different criteria. Debug and release builds give the same output on one computer; other platforms may differ in the last digits.

## MMR

Reproduce:

    cargo run --offline --release --example skill_sim

Forty invented players, evenly spread from 1100 to 1900, all start at 1500 and play about 60 matches each in random teams. There are 20 runs for each size. Then a forty-first player of 1900 joins and plays every match. "Elo 32" is Elo with the same stake for newcomers.

Results follow the true skills and chance. Nobody knows how much a team adds up in your game, so there are two worlds: in one a team is worth the average of its players, which Elo and Glicko assume, and in the other larger teams decide more surely, which OpenSkill assumes.

What a player did is twice as much for 300 points of skill, times a lot of luck: in one match of twelve they do more than twice their usual.

**How far ratings are from the truth in the end**, in points. Lower is better. Before the first match it is 237.

A team is worth the average:

| | Elo 32 | Elo | Glicko | OpenSkill | Glicko + teammates | OpenSkill + teammates |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1v1 | 65 | 62 | 57 | 62 |  |  |
| 2v2 | 103 | 100 | 97 | 104 | 59 | 67 |
| 4v4 | 148 | 147 | 146 | 150 | 54 | 78 |
| 5v5 | 173 | 172 | 172 | 175 | 52 | 82 |
| 8v8 | 200 | 201 | 200 | 201 | 43 | 79 |

A team is worth the sum:

| | Elo 32 | Elo | Glicko | OpenSkill | Glicko + teammates | OpenSkill + teammates |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1v1 | 65 | 62 | 57 | 62 |  |  |
| 2v2 | 85 | 82 | 79 | 83 | 52 | 57 |
| 4v4 | 111 | 111 | 108 | 109 | 46 | 59 |
| 5v5 | 123 | 122 | 120 | 119 | 44 | 60 |
| 8v8 | 145 | 145 | 143 | 142 | 39 | 59 |

**Matches until the late player stands above 36 of the others.** At most 150 were played.

A team is worth the average:

| | Elo 32 | Elo | Glicko | OpenSkill | Glicko + teammates | OpenSkill + teammates |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1v1 | 31.9 | 25.6 | 8.4 | 15.6 |  |  |
| 2v2 | 40.0 | 35.6 | 22.4 | 22.9 | 14.1 | 12.3 |
| 4v4 | 61.7 | 50.0 | 44.9 | 39.1 | 19.7 | 18.7 |
| 5v5 | 51.4 | 51.4 | 51.0 | 43.0 | 15.6 | 12.4 |
| 8v8 | 53.4 | 51.5 | 46.2 | 39.8 | 18.3 | 9.8 |

A team is worth the sum:

| | Elo 32 | Elo | Glicko | OpenSkill | Glicko + teammates | OpenSkill + teammates |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1v1 | 31.9 | 25.6 | 8.4 | 15.6 |  |  |
| 2v2 | 37.4 | 32.7 | 18.8 | 16.8 | 14.6 | 11.1 |
| 4v4 | 43.1 | 38.5 | 25.5 | 22.7 | 13.5 | 9.4 |
| 5v5 | 53.6 | 48.5 | 40.4 | 32.0 | 15.7 | 11.5 |
| 8v8 | 58.2 | 41.2 | 50.4 | 31.4 | 16.2 | 13.2 |

**When the number for what a player did is worse than that**, error in 4v4 by the average:

| | Glicko | Glicko + teammates | OpenSkill + teammates |
| --- | ---: | ---: | ---: |
| Twice as much needs 600 points and not 300 | 146 | 77 | 101 |
| Twice as much needs only 150 points | 146 | 42 | 64 |
| Three times the luck | 146 | 90 | 108 |
| Half the pilots have a style that shows half as much | 146 | 105 | 106 |
| It is nothing but luck | 146 | 163 | 159 |

### What it says

- In duels every system works. Glicko places newcomers fastest.
- **From 4v4 on, no system that sees nothing but who won knows much after 60 matches.** The difference between Elo, Glicko and OpenSkill is small. One result of eight players says little about each.
- **Comparing teammates helps more than any choice of system**, also with a poor number, and also with one that is unfair to half of the players. With a number that means nothing it does a little harm.
- OpenSkill predicts too boldly where teams are worth the average, and best where they add up.

### What it does not say

The world of the study compares players in the way the rules assume, which favors them. Real players improve, choose their teammates, chase whatever is measured and give up. The start uncertainty, the weight of teammates and the other numbers are choices. Use `Ladder::review` on your own matches.
