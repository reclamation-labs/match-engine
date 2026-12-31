//! The MMR: each system against its published form, and what must hold for all.
use match_engine::ratings::{Ranking, elo};
use match_engine::skill::{
    Elo, Glicko, InvalidSkills, Mmr, OpenSkill, Outcome, Seat, Skill, System, Teammates, WengLin,
    clearness,
};

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n
    }
    fn skill(&mut self) -> Skill {
        skill(
            500.0 + self.below(2000) as f64,
            30.0 + self.below(270) as f64,
        )
    }
    fn side(&mut self, most: u64) -> Vec<Seat> {
        (0..1 + self.below(most))
            .map(|_| self.skill().into())
            .collect()
    }
}

fn skill(rating: f64, uncertainty: f64) -> Skill {
    Skill {
        rating,
        uncertainty,
        matches: 20,
    }
}

fn seats(skills: &[Skill]) -> Vec<Seat> {
    skills.iter().copied().map(Seat::from).collect()
}

fn close(a: f64, b: f64, within: f64) {
    assert!((a - b).abs() <= within, "{a} is not {b}");
}

fn places(places: &[u32]) -> Outcome {
    Outcome::new(Ranking::from_places(places).unwrap())
}

fn all() -> [Mmr; 4] {
    let pairs = OpenSkill {
        model: WengLin::BradleyTerry,
        ..OpenSkill::default()
    };
    [
        Mmr::elo(),
        Mmr::glicko(),
        Mmr::openskill(),
        Mmr::new(System::OpenSkill(pairs)),
    ]
}

/// Glicko written out a second time, from the paper, for one match.
fn glicko(player: Skill, opponent: Skill, score: f64) -> (f64, f64) {
    let q = 10_f64.ln() / 400.0;
    let pi = std::f64::consts::PI;
    let g = 1.0 / (1.0 + 3.0 * (q * opponent.uncertainty / pi).powi(2)).sqrt();
    let e = 1.0 / (1.0 + 10_f64.powf(-g * (player.rating - opponent.rating) / 400.0));
    let d2 = 1.0 / (q * q * g * g * e * (1.0 - e));
    let precision = 1.0 / player.uncertainty.powi(2) + 1.0 / d2;
    (
        player.rating + q / precision * g * (score - e),
        (1.0 / precision).sqrt(),
    )
}

#[test]
fn a_glicko_duel_is_glickmans() {
    let mmr = Mmr::new(System::Glicko(Glicko {
        least_uncertainty: 1.0,
        ..Glicko::default()
    }));
    let mut rng = Rng(7);
    for _ in 0..5_000 {
        let (a, b) = (rng.skill(), rng.skill());
        for (ranks, score) in [([1, 2], 1.0), ([1, 1], 0.5), ([2, 1], 0.0)] {
            let after = mmr
                .rate(&[seats(&[a]), seats(&[b])], &places(&ranks))
                .unwrap();
            for (got, want) in [
                (after[0][0], glicko(a, b, score)),
                (after[1][0], glicko(b, a, 1.0 - score)),
            ] {
                close(got.rating, want.0, 1e-6);
                close(got.uncertainty, want.1, 1e-6);
            }
        }
    }
}

#[test]
fn glicko_expects_what_glickmans_example_does() {
    // "The Glicko system": a player of 1500 against 1400 (30), 1550 (100) and
    // 1700 (300) is expected to score 0.639, 0.432 and 0.303.
    for (rating, uncertainty, expected) in [
        (1400.0, 30.0, 0.639),
        (1550.0, 100.0, 0.432),
        (1700.0, 300.0, 0.303),
    ] {
        let p = Mmr::glicko()
            .win_chance(&[skill(1500.0, 0.001)], &[skill(rating, uncertainty)])
            .unwrap();
        close(p, expected, 0.0006);
    }
}

#[test]
fn elo_is_the_rule_of_the_engine_without_the_rounding() {
    let mmr = Mmr::new(System::Elo(Elo {
        newcomer_matches: 0,
        ..Elo::default()
    }));
    let mut rng = Rng(11);
    for _ in 0..5_000 {
        let count = 2 + rng.below(5) as usize;
        let sides: Vec<Vec<i32>> = (0..count)
            .map(|_| {
                (0..1 + rng.below(5))
                    .map(|_| 800 + rng.below(1200) as i32)
                    .collect()
            })
            .collect();
        let ranking = Ranking::winner(rng.below(count as u64) as usize, count).unwrap();
        let whole = elo(&sides, &ranking).unwrap();
        let mine: Vec<Vec<Seat>> = sides
            .iter()
            .map(|s| s.iter().map(|&r| skill(f64::from(r), 0.0).into()).collect())
            .collect();
        let exact = mmr.rate(&mine, &Outcome::new(ranking)).unwrap();
        for (w, e) in whole.iter().flatten().zip(exact.iter().flatten()) {
            // The engine rounds each pair of sides.
            close(f64::from(*w), e.rating, 0.5 * (count - 1) as f64 + 1e-9);
        }
    }
}

type Numbers = Vec<Vec<(f64, f64)>>;

/// What the JavaScript library openskill 4.1 answers, with `tau` 0 but for the
/// last one. In its units.
#[test]
fn openskill_is_the_usual_openskill() {
    let start = (25.0, 25.0 / 3.0);
    let duel: Numbers = vec![vec![start], vec![start]];
    let twos: Numbers = vec![
        vec![(25.0, 8.333), (32.444, 5.123)],
        vec![(43.381, 2.421), (25.188, 6.211)],
    ];
    let four: Numbers = vec![
        vec![(20.0, 4.0)],
        vec![(30.0, 3.0)],
        vec![(27.0, 7.0)],
        vec![(25.0, 2.0)],
    ];
    let uneven: Numbers = vec![
        vec![(20.0, 4.0), (22.0, 5.0), (31.0, 2.0), (25.0, 8.0)],
        vec![(30.0, 3.0), (24.0, 6.0), (19.0, 1.5)],
    ];
    let twos_after: Numbers = vec![
        vec![
            (28.66942793976098, 8.071215667735022),
            (33.83089732831456, 5.0627721918513044),
        ],
        vec![
            (43.071268640572974, 2.4166898625922744),
            (23.149462719022246, 6.137857581593215),
        ],
    ];
    let uneven_after: Numbers = vec![
        vec![
            (19.00515820987374, 3.984660491125385),
            (20.445559702927717, 4.9700075132220265),
            (30.751289552468435, 1.9980853214630188),
            (21.020632839494958, 7.876566997910291),
        ],
        vec![
            (30.55959850694602, 2.995744432261766),
            (26.238394027784086, 5.965882604848837),
            (19.139899626736504, 1.4994683370995903),
        ],
    ];
    let one_each = |all: [(f64, f64); 4]| -> Numbers { all.iter().map(|&p| vec![p]).collect() };
    use WengLin::{BradleyTerry, PlackettLuce};
    let cases: Vec<(WengLin, f64, &Numbers, Vec<u32>, Numbers)> = vec![
        (
            PlackettLuce,
            0.0,
            &duel,
            vec![1, 2],
            vec![
                vec![(27.63523138347365, 8.065506316323548)],
                vec![(22.36476861652635, 8.065506316323548)],
            ],
        ),
        (
            PlackettLuce,
            0.0,
            &duel,
            vec![1, 1],
            vec![vec![(25.0, 8.065506316323548)]; 2],
        ),
        (PlackettLuce, 0.0, &twos, vec![1, 2], twos_after.clone()),
        (BradleyTerry, 0.0, &twos, vec![1, 2], twos_after),
        (PlackettLuce, 0.0, &uneven, vec![2, 1], uneven_after.clone()),
        (BradleyTerry, 0.0, &uneven, vec![2, 1], uneven_after),
        (
            PlackettLuce,
            0.0,
            &four,
            vec![4, 1, 3, 2],
            one_each([
                (19.018150908143596, 3.9613360063371164),
                (30.484049010450992, 2.994870390575491),
                (25.683767996486413, 6.534858278043521),
                (25.13777688992123, 1.9981891295935421),
            ]),
        ),
        (
            PlackettLuce,
            0.0,
            &four,
            vec![1, 2, 2, 3],
            one_each([
                (21.117042158582343, 3.990761263112489),
                (29.810133066911668, 2.9893870933801248),
                (26.634256155408252, 6.7159487287737),
                (24.834981404324065, 1.9983253720894925),
            ]),
        ),
        (
            BradleyTerry,
            0.0,
            &four,
            vec![4, 1, 3, 2],
            one_each([
                (18.293927369486614, 3.8512425801556285),
                (31.071153139452655, 2.9466197669019176),
                (23.581844013896582, 5.967366555680686),
                (25.22948323737212, 1.9878027099687317),
            ]),
        ),
        (
            PlackettLuce,
            25.0 / 300.0,
            &twos,
            vec![1, 2],
            vec![
                vec![
                    (28.669429560893384, 8.071629666701718),
                    (33.83112618963457, 5.063434351174128),
                ],
                vec![
                    (43.070932540648755, 2.4181162208424),
                    (23.14929873253211, 6.138400853657848),
                ],
            ],
        ),
    ];
    let points = 36.0;
    for (model, tau, before, ranks, want) in cases {
        let mmr = Mmr::new(System::OpenSkill(OpenSkill {
            model,
            growth_per_match: tau * points,
            ..OpenSkill::default()
        }));
        let sides: Vec<Vec<Seat>> = before
            .iter()
            .map(|side| {
                let one = |&(mu, sigma): &(f64, f64)| {
                    skill(1500.0 + (mu - 25.0) * points, sigma * points).into()
                };
                side.iter().map(one).collect()
            })
            .collect();
        let after = mmr.rate(&sides, &places(&ranks)).unwrap();
        for (got, want) in after.iter().flatten().zip(want.iter().flatten()) {
            close((got.rating - 1500.0) / points + 25.0, want.0, 1e-9);
            close(got.uncertainty / points, want.1, 1e-9);
        }
    }
}

#[test]
fn four_hundred_points_are_ten_to_one() {
    for mmr in [Mmr::elo(), Mmr::glicko()] {
        let p = mmr
            .win_chance(&[skill(1900.0, 0.0); 4], &[skill(1500.0, 0.0); 4])
            .unwrap();
        close(p, 10.0 / 11.0, 1e-9);
    }
}

#[test]
fn in_every_system_winners_gain_and_losers_lose() {
    let mut rng = Rng(42);
    for _ in 0..5_000 {
        let sides = [rng.side(8), rng.side(8)];
        for mmr in all() {
            let after = mmr.rate(&sides, &places(&[1, 2])).unwrap();
            for (at, (before, after)) in sides.iter().zip(&after).enumerate() {
                for (b, a) in before.iter().zip(after) {
                    let moved = a.rating - b.skill.rating;
                    assert!(a.rating.is_finite() && a.uncertainty >= 0.0);
                    assert!(if at == 0 { moved >= 0.0 } else { moved <= 0.0 }, "{mmr:?}");
                    assert!(moved.abs() < 3.0 * b.skill.uncertainty.max(64.0));
                    assert_eq!(a.matches, b.skill.matches + 1);
                }
            }
        }
    }
}

#[test]
fn any_match_gives_sane_numbers_and_the_order_of_sides_does_not_matter() {
    let mut rng = Rng(9);
    for _ in 0..5_000 {
        let count = 2 + rng.below(15) as usize;
        let sides: Vec<Vec<Seat>> = (0..count).map(|_| rng.side(4)).collect();
        let ranks: Vec<u32> = (0..count)
            .map(|_| 1 + rng.below(count as u64) as u32)
            .collect();
        let turned: Vec<Vec<Seat>> = sides.iter().rev().cloned().collect();
        let ranks_turned: Vec<u32> = ranks.iter().rev().copied().collect();
        for mmr in all() {
            let after = mmr.rate(&sides, &places(&ranks)).unwrap();
            let back = mmr.rate(&turned, &places(&ranks_turned)).unwrap();
            for (a, b) in after.iter().flatten().zip(back.iter().rev().flatten()) {
                assert!(a.rating.is_finite() && a.uncertainty.is_finite());
                close(a.rating, b.rating, 1e-6);
                close(a.uncertainty, b.uncertainty, 1e-6);
            }
            let chances = mmr.chances(&sides).unwrap();
            close(chances.iter().sum(), 1.0, 1e-9);
            let chances_turned = mmr.chances(&turned).unwrap();
            for (a, b) in chances.iter().zip(chances_turned.iter().rev()) {
                close(*a, *b, 1e-9);
            }
        }
    }
}

#[test]
fn newcomers_move_and_regulars_stay() {
    for mmr in all() {
        let new = mmr.newcomer();
        let old = Skill {
            matches: 100,
            uncertainty: new.uncertainty.min(50.0),
            ..new
        };
        let after = mmr
            .rate(&[seats(&[new, old]), seats(&[old, old])], &places(&[1, 2]))
            .unwrap();
        let gained = |i: usize| after[0][i].rating - 1500.0;
        assert!(gained(0) > 1.9 * gained(1), "{} {}", gained(0), gained(1));
    }
}

#[test]
fn a_player_more_counts_in_openskill_and_as_you_say_in_glicko() {
    let one = skill(1500.0, 50.0);
    let chance = |mmr: Mmr| mmr.win_chance(&[one; 4], &[one; 3]).unwrap();
    close(chance(Mmr::glicko()), 0.5, 1e-12);
    close(chance(Mmr::elo()), 0.5, 1e-12);
    assert!(chance(Mmr::openskill()) > 0.9);
    let hundred = Glicko {
        extra_player: 100.0,
        ..Glicko::default()
    };
    let hundred = chance(Mmr::new(System::Glicko(hundred)));
    assert!((0.6..0.7).contains(&hundred));
}

#[test]
fn a_clear_win_counts_more_but_not_for_a_favorite() {
    let gain = |mmr: Mmr, winner: f64, margin: f64| {
        let sides = [
            seats(&[skill(winner, 80.0); 4]),
            seats(&[skill(1500.0, 80.0); 4]),
        ];
        let outcome = places(&[1, 2]).with_margin(margin);
        mmr.rate(&sides, &outcome).unwrap()[0][0].rating - winner
    };
    for mmr in all() {
        assert_eq!(
            gain(mmr, 1500.0, 0.0),
            gain(mmr, 1500.0, 1.0),
            "off unless asked for"
        );
        let mmr = mmr.with_margin(0.5);
        close(gain(mmr, 1500.0, 1.0) / gain(mmr, 1500.0, 0.0), 1.5, 1e-9);
        close(gain(mmr, 1300.0, 1.0) / gain(mmr, 1300.0, 0.0), 1.5, 1e-9);
        let favorite = gain(mmr, 1900.0, 1.0) / gain(mmr, 1900.0, 0.0);
        assert!((1.0..1.2).contains(&favorite), "{favorite}");
    }
    assert_eq!(clearness(6, 0), 1.0);
    assert_eq!(clearness(0, 0), 0.0);
    close(clearness(5, 6), 1.0 / 6.0, 1e-12);
}

#[test]
fn a_casual_match_counts_as_much_as_you_say() {
    for mmr in all() {
        let sides = [
            seats(&[skill(1500.0, 100.0)]),
            seats(&[skill(1600.0, 100.0)]),
        ];
        let at = |stake| {
            mmr.rate(&sides, &places(&[1, 2]).with_stake(stake))
                .unwrap()[0][0]
        };
        assert_eq!(at(0.0), sides[0][0].skill);
        close(
            at(0.5).rating - 1500.0,
            (at(1.0).rating - 1500.0) / 2.0,
            1e-9,
        );
        assert_eq!(at(0.5).matches, 21);
    }
}

#[test]
fn who_came_late_moves_less() {
    for mmr in all() {
        let regular = skill(1500.0, 100.0);
        let part = |share| Seat {
            share,
            ..Seat::from(regular)
        };
        // Four fly at a time. The fifth came in for the last quarter.
        let with_sub = vec![part(1.0), part(1.0), part(1.0), part(0.75), part(0.25)];
        let after = mmr
            .rate(&[with_sub, seats(&[regular; 4])], &places(&[1, 2]))
            .unwrap();
        let gain = |at: usize| after[0][at].rating - 1500.0;
        assert!(gain(0) > gain(3) && gain(3) > 2.0 * gain(4) && gain(4) > 0.0);
        // Four on the field are four on the field.
        let chances = mmr
            .chances(&[
                vec![part(1.0), part(1.0), part(1.0), part(0.75), part(0.25)],
                seats(&[regular; 4]),
            ])
            .unwrap();
        close(chances[0], 0.5, 0.01);
    }
}

#[test]
fn teammates_who_do_more_than_expected_gain_from_the_others() {
    let did = |rating: f64, performance: f64| Seat {
        performance: Some(performance),
        ..Seat::from(skill(rating, 100.0))
    };
    for mmr in all() {
        let with = mmr.with_teammates(Teammates::default());
        let foes = seats(&[skill(1500.0, 100.0); 2]);
        let gain = |mmr: Mmr, side: [Seat; 2]| {
            let after = mmr
                .rate(&[side.to_vec(), foes.clone()], &places(&[1, 2]))
                .unwrap();
            [0, 1].map(|at| after[0][at].rating - side[at].skill.rating)
        };
        // Alike and did alike: as if nothing had been measured.
        let alike = [did(1500.0, 7.0), did(1500.0, 7.0)];
        close(gain(with, alike)[0], gain(mmr, alike)[0], 1e-6);
        // The same rating, but one did three times as much.
        let carried = [did(1500.0, 9.0), did(1500.0, 3.0)];
        let (plain, compared) = (gain(mmr, carried), gain(with, carried));
        assert!(compared[0] > plain[0] && compared[1] < plain[1]);
        // 300 points better is expected to do twice as much, and gets nothing for it.
        if let System::Elo(_) = mmr.system {
            let sure = |rating, performance| {
                let mut seat = did(rating, performance);
                seat.skill.uncertainty = 0.0;
                seat
            };
            let expected = [sure(1800.0, 10.0), sure(1500.0, 5.0)];
            close(gain(with, expected)[0], gain(mmr, expected)[0], 1e-6);
        }
        // Nobody did anything, or only one was measured.
        let nothing = [did(1500.0, 0.0), did(1500.0, 0.0)];
        close(gain(with, nothing)[0], gain(mmr, nothing)[0], 1e-6);
        let one = [did(1500.0, 9.0), skill(1500.0, 100.0).into()];
        assert_eq!(gain(with, one), gain(mmr, one));
    }
}

/// The trap of most rules with statistics: a good player who does what everybody
/// expects of them climbs for ever.
#[test]
fn doing_what_is_expected_leads_nowhere() {
    for mmr in all() {
        let mmr = mmr.with_teammates(Teammates::default());
        // One is worth 300 points more, does twice as much, and wins half the time.
        let mut side = [skill(1650.0, 100.0), skill(1350.0, 100.0)];
        let mut foes = side;
        for game in 0..4_000 {
            let seat = |s: [Skill; 2]| -> Vec<Seat> {
                let one = |(skill, did)| Seat {
                    performance: Some(did),
                    ..Seat::from(skill)
                };
                s.into_iter().zip([10.0, 5.0]).map(one).collect()
            };
            let ranks = if game % 2 == 0 { [1, 2] } else { [2, 1] };
            let after = mmr
                .rate(&[seat(side), seat(foes)], &places(&ranks))
                .unwrap();
            side = [after[0][0], after[0][1]];
            foes = [after[1][0], after[1][1]];
        }
        let apart = side[0].rating - side[1].rating;
        assert!((250.0..350.0).contains(&apart), "{apart} in {mmr:?}");
    }
}

#[test]
fn time_away_brings_doubt_back_but_never_more_than_a_newcomer_has() {
    let regular = skill(1800.0, 50.0);
    assert_eq!(Mmr::elo().after_days_away(regular, 90.0), regular);
    for mmr in [Mmr::glicko(), Mmr::openskill()] {
        assert_eq!(mmr.after_days_away(regular, 0.0), regular);
        assert_eq!(mmr.after_days_away(regular, -5.0), regular);
        assert_eq!(mmr.after_days_away(regular, f64::NAN), regular);
        let month = mmr.after_days_away(regular, 30.0);
        assert!(month.uncertainty > 50.0 && month.uncertainty < 150.0);
        let twice = mmr.after_days_away(mmr.after_days_away(regular, 15.0), 15.0);
        close(twice.uncertainty, month.uncertainty, 1e-9);
        let years = mmr.after_days_away(regular, 10_000.0);
        assert_eq!((years.rating, years.uncertainty), (1800.0, 300.0));
    }
}

#[test]
fn the_leaderboard_waits_for_proof() {
    let (lucky, regular) = (skill(1750.0, 250.0), skill(1650.0, 60.0));
    assert!(lucky.matchmaking() > regular.matchmaking());
    assert!(lucky.proven() < regular.proven());
    assert_eq!(Mmr::glicko().newcomer().proven(), 900);
}

#[test]
fn your_own_system_gets_the_rest_for_free() {
    fn ten(sides: &[Vec<Seat>], ranking: &Ranking) -> Result<Vec<Vec<Skill>>, InvalidSkills> {
        let step = |place: u32| if place == 1 { 10.0 } else { -10.0 };
        let one = |(side, &place): (&Vec<Seat>, &u32)| {
            let moved = |seat: &Seat| Skill {
                rating: seat.skill.rating + step(place),
                ..seat.skill
            };
            side.iter().map(moved).collect()
        };
        Ok(sides.iter().zip(ranking.places()).map(one).collect())
    }
    let mmr = Mmr::new(System::Custom {
        newcomer: skill(100.0, 0.0),
        rate: ten,
    })
    .with_margin(1.0);
    let sides = [seats(&[skill(100.0, 0.0)]), seats(&[skill(100.0, 0.0)])];
    let outcome = places(&[1, 2]).with_margin(1.0).with_stake(0.5);
    let after = mmr.rate(&sides, &outcome).unwrap();
    assert_eq!((after[0][0].rating, after[1][0].rating), (110.0, 90.0));
    assert_eq!(after[0][0].matches, 21);

    let broken = Mmr::new(System::Custom {
        newcomer: skill(100.0, 0.0),
        rate: |_, _| Ok(vec![vec![]]),
    });
    assert_eq!(broken.rate(&sides, &places(&[1, 2])), Err(InvalidSkills));
}

#[test]
fn what_is_out_of_range_is_refused() {
    let one = skill(1500.0, 100.0);
    let ok = seats(&[one]);
    let two = [ok.clone(), ok.clone()];
    let seat = |change: fn(&mut Seat)| {
        let mut seat = Seat::from(one);
        change(&mut seat);
        vec![seat]
    };
    for mmr in all() {
        let refused = |sides: &[Vec<Seat>], outcome: Outcome| {
            assert_eq!(mmr.rate(sides, &outcome), Err(InvalidSkills));
        };
        refused(&two[..1], places(&[1, 2]));
        refused(&[ok.clone(), vec![]], places(&[1, 2]));
        refused(&[ok.clone(), seats(&[one; 33])], places(&[1, 2]));
        refused(&two, places(&[1, 2, 3]));
        refused(&vec![ok.clone(); 17], places(&[1; 16]));
        for bad in [-0.1, 1.1, f64::NAN] {
            refused(&two, places(&[1, 2]).with_margin(bad));
            refused(&two, places(&[1, 2]).with_stake(bad));
        }
        for bad in [
            seat(|s| s.skill.rating = f64::NAN),
            seat(|s| s.skill.rating = 2e6),
            seat(|s| s.skill.uncertainty = -1.0),
            seat(|s| s.skill.uncertainty = f64::INFINITY),
            seat(|s| s.share = 0.0),
            seat(|s| s.share = 1.5),
            seat(|s| s.share = f64::NAN),
            seat(|s| s.performance = Some(-1.0)),
            seat(|s| s.performance = Some(f64::NAN)),
        ] {
            refused(&[ok.clone(), bad.clone()], places(&[1, 2]));
            assert_eq!(mmr.chances(&[ok.clone(), bad]), Err(InvalidSkills));
        }
    }
    let rules = [
        Mmr::elo().with_margin(-1.0),
        Mmr::elo().with_teammates(Teammates {
            weight: f64::NAN,
            points_for_double: 300.0,
        }),
        Mmr::new(System::Elo(Elo {
            k: -1.0,
            ..Elo::default()
        })),
        Mmr::new(System::Glicko(Glicko {
            least_uncertainty: 400.0,
            ..Glicko::default()
        })),
        Mmr::new(System::OpenSkill(OpenSkill {
            form: 0.0,
            ..OpenSkill::default()
        })),
    ];
    for mmr in rules {
        assert_eq!(mmr.rate(&two, &places(&[1, 2])), Err(InvalidSkills));
    }
}
