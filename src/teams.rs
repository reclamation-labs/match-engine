//! Fair teams out of the players who are there.
//!
//! The [`engine`](crate::engine) balances teams out of a queue. This is for the
//! other evenings: everybody typed `!p`, and now they want two even teams.
//!
//! ```
//! use match_engine::skill::{Mmr, Skill};
//! use match_engine::teams::even_teams;
//!
//! let at = |rating| Skill { rating, uncertainty: 60.0, matches: 50 };
//! let here = [at(1900.0), at(1700.0), at(1500.0), at(1300.0)];
//! let split = even_teams(&Mmr::glicko(), &here, &[0, 1, 2, 3])?;
//! // The best one plays with the weakest.
//! assert_eq!(split.teams, [[0, 3], [1, 2]]);
//! assert!((split.chance - 0.5).abs() < 0.01);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
#![forbid(unsafe_code)]

use crate::format::MAX_SIDE_PLAYERS;
use crate::skill::{InvalidSkills, Mmr, Skill};

/// Up to so many splits are all tried. More players are improved step by step.
const TRY_ALL: usize = 100_000;

/// Two teams.
#[derive(Debug, Clone, PartialEq)]
pub struct Split {
    /// The players of each team, by their place in the list, in order. With an
    /// odd number the first team has one more.
    pub teams: [Vec<usize>; 2],
    /// The chance of the first team to win.
    pub chance: f64,
    /// Whether every possible split was tried.
    pub is_best: bool,
}

/// Split 2 to 64 players into the two teams with the most even chance.
///
/// Players with the same number in `groups` stay together, such as friends or
/// a pilot and their turret. Give everybody their own number if nobody does.
/// Fails if the groups cannot make two teams of the right size.
pub fn even_teams(mmr: &Mmr, players: &[Skill], groups: &[usize]) -> Result<Split, InvalidSkills> {
    let count = players.len();
    if !(2..=2 * MAX_SIDE_PLAYERS).contains(&count) || groups.len() != count {
        return Err(InvalidSkills);
    }
    let size = count.div_ceil(2);
    let mut blocks: Vec<Vec<usize>> = Vec::new();
    for at in 0..count {
        match blocks.iter_mut().find(|b| groups[b[0]] == groups[at]) {
            Some(block) => block.push(at),
            None => blocks.push(vec![at]),
        }
    }
    let judge = |first: &[bool]| -> Result<f64, InvalidSkills> {
        let team = |is_first: bool| -> Vec<Skill> {
            let member = |&at: &usize| first[at] == is_first;
            (0..count).filter(member).map(|at| players[at]).collect()
        };
        mmr.win_chance(&team(true), &team(false))
    };

    let ways = ways_to_fill(&blocks, size);
    if !ways[0][size] {
        return Err(InvalidSkills);
    }
    let mut search = Search {
        blocks: &blocks,
        ways: &ways,
        size,
        // Two teams of the same size are the same split either way round, so
        // the first block may stay in the first team.
        fixed: count.is_multiple_of(2),
        first: vec![false; count],
        tried: 0,
        best: None,
    };
    search.go(0, 0, &judge)?;
    let is_best = search.tried <= TRY_ALL;
    let (mut chance, mut first) = search.best.ok_or(InvalidSkills)?;
    if !is_best {
        improve(&blocks, &judge, &mut chance, &mut first)?;
    }
    let team = |is_first: bool| (0..count).filter(|&at| first[at] == is_first).collect();
    Ok(Split {
        teams: [team(true), team(false)],
        chance,
        is_best,
    })
}

/// `[block][seats]`: whether some of the blocks from this one on have exactly
/// so many players. So the search never enters a branch without a split, such as
/// all the ways to seat 31 pairs in two teams of 31.
fn ways_to_fill(blocks: &[Vec<usize>], size: usize) -> Vec<Vec<bool>> {
    let mut ways = vec![vec![false; size + 1]; blocks.len() + 1];
    ways[blocks.len()][0] = true;
    for (at, block) in blocks.iter().enumerate().rev() {
        for seats in 0..=size {
            let with = seats.checked_sub(block.len());
            ways[at][seats] = ways[at + 1][seats] || with.is_some_and(|s| ways[at + 1][s]);
        }
    }
    ways
}

struct Search<'a> {
    blocks: &'a [Vec<usize>],
    ways: &'a [Vec<bool>],
    size: usize,
    fixed: bool,
    first: Vec<bool>,
    tried: usize,
    best: Option<(f64, Vec<bool>)>,
}

impl Search<'_> {
    fn go(
        &mut self,
        block: usize,
        seated: usize,
        judge: &impl Fn(&[bool]) -> Result<f64, InvalidSkills>,
    ) -> Result<(), InvalidSkills> {
        let can_fill = self
            .size
            .checked_sub(seated)
            .is_some_and(|seats| self.ways[block][seats]);
        if self.tried > TRY_ALL || !can_fill {
            return Ok(());
        }
        if block == self.blocks.len() {
            self.tried += 1;
            let chance = judge(&self.first)?;
            if self
                .best
                .as_ref()
                .is_none_or(|(b, _)| uneven(chance) < uneven(*b))
            {
                self.best = Some((chance, self.first.clone()));
            }
            return Ok(());
        }
        let blocks = self.blocks;
        for is_first in [true, false] {
            if block == 0 && self.fixed && !is_first {
                continue;
            }
            for &at in &blocks[block] {
                self.first[at] = is_first;
            }
            let more = if is_first { blocks[block].len() } else { 0 };
            self.go(block + 1, seated + more, judge)?;
        }
        Ok(())
    }
}

fn uneven(chance: f64) -> f64 {
    (chance - 0.5).abs()
}

/// Swap blocks of the same size as long as that makes the teams more even.
fn improve(
    blocks: &[Vec<usize>],
    judge: &impl Fn(&[bool]) -> Result<f64, InvalidSkills>,
    chance: &mut f64,
    first: &mut Vec<bool>,
) -> Result<(), InvalidSkills> {
    loop {
        let mut better: Option<(f64, Vec<bool>)> = None;
        for one in blocks.iter().filter(|b| first[b[0]]) {
            for other in blocks
                .iter()
                .filter(|b| !first[b[0]] && b.len() == one.len())
            {
                let mut swapped = first.clone();
                one.iter().for_each(|&at| swapped[at] = false);
                other.iter().for_each(|&at| swapped[at] = true);
                let new = judge(&swapped)?;
                let bar = better.as_ref().map_or(*chance, |(b, _)| *b);
                if uneven(new) + 1e-9 < uneven(bar) {
                    better = Some((new, swapped));
                }
            }
        }
        match better {
            Some((new, swapped)) => (*chance, *first) = (new, swapped),
            None => return Ok(()),
        }
    }
}
