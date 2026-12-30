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
