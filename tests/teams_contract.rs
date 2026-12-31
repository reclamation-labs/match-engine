//! Two even teams out of whoever is there.
use match_engine::skill::{InvalidSkills, Mmr, Skill};
use match_engine::teams::even_teams;

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n
    }
}

#[test]
fn even_teams_are_as_even_as_can_be() {
    let mut rng = Rng(31);
    let mmr = Mmr::openskill();
    for _ in 0..40 {
        let count = 2 + rng.below(9) as usize;
        let players: Vec<Skill> = (0..count)
            .map(|_| Skill {
                rating: 1000.0 + rng.below(1000) as f64,
                uncertainty: 100.0,
                matches: 9,
            })
            .collect();
        let alone: Vec<usize> = (0..count).collect();
        let split = even_teams(&mmr, &players, &alone).unwrap();
        assert!(split.is_best);
        assert_eq!(split.teams[0].len(), count.div_ceil(2));
        // Every split, written another way.
        let best = (0_u32..1 << count)
            .filter(|bits| bits.count_ones() as usize == count.div_ceil(2))
            .map(|bits| {
                let team = |want: u32| -> Vec<Skill> {
                    let is = |at: &usize| bits >> at & 1 == want;
                    (0..count).filter(is).map(|at| players[at]).collect()
                };
                (mmr.win_chance(&team(1), &team(0)).unwrap() - 0.5).abs()
            })
            .fold(1.0, f64::min);
        assert!(((split.chance - 0.5).abs() - best).abs() < 1e-9);
    }
}

#[test]
fn groups_stay_together_and_many_players_are_no_problem() {
    let mut rng = Rng(4);
    let mmr = Mmr::glicko();
    let players: Vec<Skill> = (0..64)
        .map(|_| Skill {
            rating: 1000.0 + rng.below(1000) as f64,
            uncertainty: 60.0,
            matches: 9,
        })
        .collect();
    let pairs: Vec<usize> = (0..64).map(|at| at / 2).collect();
    let split = even_teams(&mmr, &players, &pairs).unwrap();
    assert!(!split.is_best);
    assert!((split.chance - 0.5).abs() < 0.01, "{}", split.chance);
    for pair in 0..32 {
        let first = split.teams[0].contains(&(2 * pair));
        assert_eq!(split.teams[0].contains(&(2 * pair + 1)), first);
    }
    // Three of four cannot be two against two.
    assert!(even_teams(&mmr, &players[..4], &[0, 0, 0, 1]).is_err());
    assert!(even_teams(&mmr, &players[..1], &[0]).is_err());
    assert!(even_teams(&mmr, &players[..4], &[0, 1]).is_err());
}

/// 31 pairs cannot make two teams of 31, and finding that out by trying them
/// all takes seconds.
#[test]
fn groups_that_cannot_be_split_are_refused_at_once() {
    let mmr = Mmr::glicko();
    let pairs: Vec<usize> = (0..62).map(|at| at / 2).collect();
    let players = vec![mmr.newcomer(); 62];
    assert_eq!(even_teams(&mmr, &players, &pairs), Err(InvalidSkills));
    // With two loners instead of one pair there is a way.
    let mut groups = pairs;
    groups[61] = 99;
    let split = even_teams(&mmr, &players, &groups).unwrap();
    assert_eq!(split.teams.map(|t| t.len()), [31, 31]);
}
