//! Private search behind [`crate::formation`].
//!
//! Three stages share one step limit:
//!
//! 1. Match sizes that the sizes of the waiting groups cannot make are ruled
//!    out, whatever the ratings.
//! 2. A complete search walks the matches in order of preference. For groups out
//!    of patience that is the longest wait first and then most players, for the
//!    others most players first and then the longest wait. The first pair of
//!    those two values that has an acceptable match holds the best one, so finishing that pair, or ruling
//!    out every pair, is a proof. It may use a quarter of the limit.
//! 3. If it runs out, a bounded search continues from the pair the complete
//!    search had reached. It slides a window over the ratings, finds side
//!    sizes the groups in the window can fill, builds a start and improves it
//!    by moving and exchanging groups. It proves nothing.
//!
//! Units arrive sorted by joining time and then id. An index into that list is
//! the only identity used here, so the caller's input order cannot matter.
#![forbid(unsafe_code)]

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::ops::Range;

use crate::format::{Format, MAX_SIDE_PLAYERS, MAX_SIDES, SideSize};

/// Share of the limit, as a divisor, for ruling out match sizes that the group
/// sizes cannot make.
const FIT_SHARE: u64 = 8;
/// Share of the limit, as a divisor, that the complete search may use.
const COMPLETE_SHARE: u64 = 4;
/// Share of what is left, as a divisor, for one try of the bounded search.
const TRY_SHARE: u64 = 16;
/// The same for a try that serves a group out of patience.
const PATIENT_TRY_SHARE: u64 = 8;
/// Players' worth of each group size kept as candidates in one bounded try.
const POOL_PLAYERS: usize = 128;
/// Different ways of filling the sides tried for one rating window.
const PATTERNS: usize = 6;
/// Steps one search for a way to fill the sides may use.
const FILL_STEPS: u64 = 4096;
/// Extra rating levels added to the tightest windows.
const WIDENINGS: [usize; 9] = [0, 1, 2, 4, 8, 16, 32, 64, 128];

/// One group as the search sees it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Unit {
    pub size: usize,
    /// Sum of member ratings including any group bonus.
    pub strength: i64,
    pub lowest: i64,
    pub highest: i64,
    pub joined_ms: u64,
}

impl Unit {
    /// Twice the middle of the group's rating range.
    fn position(&self) -> i64 {
        self.lowest + self.highest
    }
}

/// Difference between two side averages as an exact fraction.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Gap {
    pub points: i64,
    pub over: i64,
}

impl Gap {
    fn compare(&self, other: &Self) -> Ordering {
        (self.points * other.over).cmp(&(other.points * self.over))
    }

    fn within(&self, limit: Option<u32>) -> bool {
        limit.is_none_or(|l| self.points <= i64::from(l) * self.over)
    }
}

/// A complete, acceptable match: unit indexes for each side.
#[derive(Debug, Clone)]
pub(crate) struct Candidate {
    pub sides: Vec<Vec<usize>>,
    pub gap: Gap,
    pub spread: i64,
}

/// What a search found and what it cost.
#[derive(Debug, Clone)]
pub(crate) struct Searched {
    pub best: Option<Candidate>,
    /// The answer is proven: the best match, or that there is none.
    pub complete: bool,
    pub steps: u64,
    pub arrangements: u64,
    /// Whether the groups can fill the sides at all, ignoring ratings, if the
    /// search could tell.
    pub fits: Option<bool>,
}

/// Counts work and stops it at a cap.
struct Meter {
    steps: u64,
    arrangements: u64,
    cap: u64,
}

impl Meter {
    fn step(&mut self) -> bool {
        self.steps_by(1)
    }

    fn steps_by(&mut self, count: usize) -> bool {
        let count = count as u64;
        if self.cap.saturating_sub(self.steps) < count {
            self.steps = self.steps.max(self.cap);
            return false;
        }
        self.steps += count;
        true
    }

    fn arrangement(&mut self) -> bool {
        let allowed = self.step();
        self.arrangements += u64::from(allowed);
        allowed
    }

    fn spent(&self) -> bool {
        self.steps >= self.cap
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Side {
    size: i64,
    strength: i64,
}

/// Side rules in the form the search needs.
struct Shape {
    sides: Vec<SideSize>,
    difference: usize,
    /// The closest earlier side with the same rules, if any. Swapping the
    /// players of two such sides gives the same match.
    twin: Vec<Option<usize>>,
    largest_side: usize,
}

impl Shape {
    fn new(format: &Format) -> Self {
        let raw = format.sides();
        Self {
            sides: format.reachable_sides(),
            difference: format.max_size_difference(),
            twin: (0..raw.len())
                .map(|i| (0..i).rev().find(|&j| raw[j] == raw[i]))
                .collect(),
            largest_side: format.largest_group(),
        }
    }

    fn count(&self) -> usize {
        self.sides.len()
    }

    fn sizes_allowed(&self, sides: &[Side]) -> bool {
        let (mut low, mut high) = (usize::MAX, 0);
        for (side, rule) in sides.iter().zip(&self.sides) {
            let size = side.size as usize;
            if size < rule.min || size > rule.max {
                return false;
            }
            low = low.min(size);
            high = high.max(size);
        }
        high - low <= self.difference
    }

    /// Put sides with the same rules in a fixed order.
    fn canonical(&self, mut sides: Vec<Vec<usize>>) -> Vec<Vec<usize>> {
        for side in &mut sides {
            side.sort_unstable();
        }
        // Insertion along each chain of twins; at most sixteen sides.
        for i in 0..sides.len() {
            let mut at = i;
            while let Some(before) = self.twin[at] {
                if sides[before] <= sides[at] {
                    break;
                }
                sides.swap(before, at);
                at = before;
            }
        }
        sides
    }
}

/// Gap between the highest and lowest side average. Sides are never empty.
fn average_gap(sides: &[Side]) -> Gap {
    let (mut top, mut bottom) = (sides[0], sides[0]);
    for side in &sides[1..] {
        if side.strength * top.size > top.strength * side.size {
            top = *side;
        }
        if side.strength * bottom.size < bottom.strength * side.size {
            bottom = *side;
        }
    }
    Gap {
        points: top.strength * bottom.size - bottom.strength * top.size,
        over: top.size * bottom.size,
    }
}

/// The two values a preference level fixes, and the limits that follow.
struct Level {
    players: usize,
    /// Units that joined at the same time; the match needs at least one and
    /// none that joined earlier.
    longest: Range<usize>,
    balance: Option<u32>,
    spread: Option<u32>,
}

/// Keep the better of two matches at the same preference level.
fn keep_better(best: &mut Option<Candidate>, found: Candidate) {
    let better = best.as_ref().is_none_or(|b| {
        found
            .gap
            .compare(&b.gap)
            .then(found.spread.cmp(&b.spread))
            .then_with(|| found.sides.cmp(&b.sides))
            == Ordering::Less
    });
    if better {
        *best = Some(found);
    }
}

/// Find the preferred match. `units` must be sorted by joining time then id,
/// hold no unit larger than the largest side, and have joined by `now_ms`.
pub(crate) fn search(format: &Format, units: &[Unit], now_ms: u64, limit: u64) -> Searched {
    let shape = Shape::new(format);
    let mut suffix = vec![0; units.len() + 1];
    for i in (0..units.len()).rev() {
        suffix[i] = suffix[i + 1] + units[i].size;
    }
    let mut meter = Meter {
        steps: 0,
        arrangements: 0,
        cap: limit / FIT_SHARE,
    };
    let (sizes, fits) = fitting_sizes(format, &shape, units, &mut meter);
    let reach = Reach::new(units);
    meter.cap = meter.steps + (limit / COMPLETE_SHARE).max(1).min(limit - meter.steps);
    let order = preference_order(format, units, &suffix, &sizes, now_ms);
    let mut best = None;
    let mut reached = None;

    for (at, step) in order.iter().enumerate() {
        let level = level_at(format, units, step, now_ms);
        let finished = meter.steps_by(level.longest.len())
            && (!reach.allows(units, &level)
                || !sizes_allow(&shape, units, &level, &mut meter)
                || (!meter.spent()
                    && Complete::run(units, &shape, &suffix, &level, &mut meter, &mut best)));
        if !finished {
            reached = Some(at);
            break;
        }
        if best.is_some() {
            break;
        }
    }

    if let Some(first) = reached {
        let levels: Vec<(Level, bool)> = order[first..]
            .iter()
            .map(|step| (level_at(format, units, step, now_ms), step.patient))
            .filter(|(level, _)| reach.allows(units, level))
            .collect();
        let count = levels.len() as u64;
        // Early tries may use large parts of the first half. The second half is
        // spread evenly, so hopeless early tries cannot use up everything.
        let half = limit.saturating_sub(meter.steps) / 2;
        for (tried, (level, patient)) in levels.iter().enumerate() {
            let left = limit.saturating_sub(meter.steps);
            if left == 0 {
                break;
            }
            let part = if *patient {
                PATIENT_TRY_SHARE
            } else {
                TRY_SHARE
            };
            let share = (left / (count - tried as u64))
                .max(left.saturating_sub(half) / part)
                .max(1);
            meter.cap = meter.steps + share;
            if best.is_none() && !sizes_allow(&shape, units, level, &mut meter) {
                continue;
            }
            Bounded {
                units,
                shape: &shape,
                level,
                limit,
                meter: &mut meter,
                best: &mut best,
            }
            .run();
            if best.is_some() {
                break;
            }
        }
    }

    // Without rating limits, only group sizes can prevent a match.
    let limited = format.balance_limit().is_some() || format.spread_limit().is_some();
    let proven = reached.is_none();
    let fits = fits.or((proven && best.is_none() && !limited).then_some(false));
    Searched {
        // A proof that cannot say why there is no match is not passed on as one.
        complete: proven && (best.is_some() || fits.is_some()),
        best,
        steps: meter.steps,
        arrangements: meter.arrangements,
        fits,
    }
}

/// Match sizes the groups can make when ratings are ignored, largest first, and
/// whether there is one, if that is certain. Sizes that could not be ruled out
/// within the steps allowed are kept.
fn fitting_sizes(
    format: &Format,
    shape: &Shape,
    units: &[Unit],
    meter: &mut Meter,
) -> (Vec<usize>, Option<bool>) {
    let mut tally = Tally::default();
    for unit in units {
        tally.count[unit.size] += 1;
        tally.players += unit.size;
    }
    let mut certain = false;
    let mut sizes = format.match_sizes();
    sizes.retain(|&players| {
        if players > tally.players {
            return false;
        }
        let (patterns, finished) = Fill::run(shape, &tally, players, None, 1, meter);
        certain |= !patterns.is_empty();
        !patterns.is_empty() || !finished
    });
    let fits = match (certain, sizes.is_empty()) {
        (true, _) => Some(true),
        (false, true) => Some(false),
        (false, false) => None,
    };
    (sizes, fits)
}

/// Tells quickly that too few players are close enough in rating.
struct Reach {
    /// Lowest rating of each unit in ascending order, and the players in all
    /// units before it.
    lowest: Vec<i64>,
    players: Vec<usize>,
}

impl Reach {
    fn new(units: &[Unit]) -> Self {
        let mut sorted: Vec<(i64, usize)> = units.iter().map(|u| (u.lowest, u.size)).collect();
        sorted.sort_unstable();
        let mut players = vec![0];
        for (at, unit) in sorted.iter().enumerate() {
            players.push(players[at] + unit.1);
        }
        Self {
            lowest: sorted.into_iter().map(|u| u.0).collect(),
            players,
        }
    }

    /// False only when no match at this level can obey the spread limit.
    fn allows(&self, units: &[Unit], level: &Level) -> bool {
        let Some(limit) = level.spread.map(i64::from) else {
            return true;
        };
        units[level.longest.clone()].iter().any(|unit| {
            let from = self.lowest.partition_point(|&l| l < unit.highest - limit);
            let to = self.lowest.partition_point(|&l| l <= unit.lowest + limit);
            to > from && self.players[to] - self.players[from] >= level.players
        })
    }
}

/// One pair of match size and longest-waiting units, by the first such unit.
struct Preference {
    players: usize,
    start: usize,
    /// These units are out of patience.
    patient: bool,
}

/// Every pair that has enough players, most preferred first.
fn preference_order(
    format: &Format,
    units: &[Unit],
    suffix: &[usize],
    sizes: &[usize],
    now_ms: u64,
) -> Vec<Preference> {
    let mut starts = Vec::new();
    for (at, unit) in units.iter().enumerate() {
        if at == 0 || units[at - 1].joined_ms != unit.joined_ms {
            starts.push(at);
        }
    }
    // Sorted by joining time, so those out of patience come first.
    let patient = starts.partition_point(|&start| {
        format.out_of_patience(now_ms.saturating_sub(units[start].joined_ms))
    });
    let mut order = Vec::new();
    let mut add = |players: usize, start: usize, patient: bool| {
        if suffix[start] >= players {
            order.push(Preference {
                players,
                start,
                patient,
            });
        }
    };
    for &start in &starts[..patient] {
        for &players in sizes {
            add(players, start, true);
        }
    }
    for &players in sizes {
        for &start in &starts[patient..] {
            add(players, start, false);
        }
    }
    order
}

/// False only when group sizes alone rule out every match at this level.
fn sizes_allow(shape: &Shape, units: &[Unit], level: &Level, meter: &mut Meter) -> bool {
    let available = &units[level.longest.start..];
    let solos = available.iter().filter(|u| u.size == 1).count();
    if units[level.longest.clone()].iter().any(|u| u.size == 1) && solos >= level.players {
        return true;
    }
    if !meter.steps_by(available.len()) {
        return true;
    }
    let mut tally = Tally::default();
    for unit in available {
        tally.count[unit.size] += 1;
    }
    for unit in &units[level.longest.clone()] {
        tally.longest[unit.size] += 1;
    }
    (1..=shape.largest_side)
        .filter(|&size| tally.longest[size] > 0)
        .any(|size| {
            let (patterns, finished) =
                Fill::run(shape, &tally, level.players, Some(size), 1, meter);
            !patterns.is_empty() || !finished
        })
}

fn level_at(format: &Format, units: &[Unit], at: &Preference, now_ms: u64) -> Level {
    let (start, players) = (at.start, at.players);
    let joined = units[start].joined_ms;
    let same = units[start..].partition_point(|u| u.joined_ms == joined);
    let waited = now_ms.saturating_sub(joined);
    Level {
        players,
        longest: start..start + same,
        balance: format.balance_limit().map(|l| l.after(waited)),
        spread: format.spread_limit().map(|l| l.after(waited)),
    }
}

// ---------------------------------------------------------------------------
// Complete search
// ---------------------------------------------------------------------------

/// Tries every set of groups in every division between the sides.
struct Complete<'a> {
    units: &'a [Unit],
    shape: &'a Shape,
    suffix: &'a [usize],
    level: &'a Level,
    meter: &'a mut Meter,
    best: &'a mut Option<Candidate>,
    sides: Vec<Side>,
    placed: Vec<(usize, usize)>,
}

impl<'a> Complete<'a> {
    /// Returns false when the steps ran out.
    fn run(
        units: &'a [Unit],
        shape: &'a Shape,
        suffix: &'a [usize],
        level: &'a Level,
        meter: &'a mut Meter,
        best: &'a mut Option<Candidate>,
    ) -> bool {
        let mut this = Self {
            units,
            shape,
            suffix,
            level,
            meter,
            best,
            sides: vec![Side::default(); shape.count()],
            placed: Vec::new(),
        };
        // Units before the first one placed are left out, so every match is
        // met once, under its earliest unit.
        level
            .longest
            .clone()
            .all(|first| this.place(first, 0, i64::MAX, i64::MIN))
    }

    /// Put `unit` on each side in turn and continue with later units.
    fn place(&mut self, index: usize, players: usize, lowest: i64, highest: i64) -> bool {
        let unit = self.units[index];
        let players = players + unit.size;
        if players > self.level.players {
            return true;
        }
        let lowest = lowest.min(unit.lowest);
        let highest = highest.max(unit.highest);
        let spread = highest - lowest;
        if self.level.spread.is_some_and(|l| spread > i64::from(l))
            || self
                .best
                .as_ref()
                .is_some_and(|b| b.gap.points == 0 && spread > b.spread)
        {
            return true;
        }
        for side in 0..self.sides.len() {
            let before = self.sides[side];
            if before.size as usize + unit.size > self.shape.sides[side].max {
                continue;
            }
            // Of several empty sides with the same rules, only try the first.
            if before.size == 0 && self.shape.twin[side].is_some_and(|t| self.sides[t].size == 0) {
                continue;
            }
            if !self.meter.arrangement() {
                return false;
            }
            self.sides[side].size += unit.size as i64;
            self.sides[side].strength += unit.strength;
            self.placed.push((index, side));
            let finished = if players == self.level.players {
                self.judge(spread);
                true
            } else {
                self.extend(index + 1, players, lowest, highest)
            };
            self.placed.pop();
            self.sides[side] = before;
            if !finished {
                return false;
            }
        }
        true
    }

    fn extend(&mut self, from: usize, players: usize, lowest: i64, highest: i64) -> bool {
        let unfilled: usize = self
            .sides
            .iter()
            .zip(&self.shape.sides)
            .map(|(side, rule)| rule.min.saturating_sub(side.size as usize))
            .sum();
        if players + unfilled > self.level.players {
            return true;
        }
        for index in from..self.units.len() {
            if players + self.suffix[index] < self.level.players {
                break;
            }
            if !self.meter.step() || !self.place(index, players, lowest, highest) {
                return false;
            }
        }
        true
    }

    fn judge(&mut self, spread: i64) {
        if !self.shape.sizes_allowed(&self.sides) {
            return;
        }
        let gap = average_gap(&self.sides);
        if !gap.within(self.level.balance)
            || self.best.as_ref().is_some_and(|b| {
                gap.compare(&b.gap).then(spread.cmp(&b.spread)) == Ordering::Greater
            })
        {
            return;
        }
        let mut sides = vec![Vec::new(); self.sides.len()];
        for &(index, side) in &self.placed {
            sides[side].push(index);
        }
        keep_better(
            self.best,
            Candidate {
                sides: self.shape.canonical(sides),
                gap,
                spread,
            },
        );
    }
}

// ---------------------------------------------------------------------------
// Filling the sides by group size only
// ---------------------------------------------------------------------------

/// How many groups of each size there are, and how many of them are among the
/// longest-waiting.
#[derive(Clone)]
struct Tally {
    count: [usize; MAX_SIDE_PLAYERS + 1],
    longest: [usize; MAX_SIDE_PLAYERS + 1],
    players: usize,
}

impl Default for Tally {
    fn default() -> Self {
        Self {
            count: [0; MAX_SIDE_PLAYERS + 1],
            longest: [0; MAX_SIDE_PLAYERS + 1],
            players: 0,
        }
    }
}

/// Group sizes on each side.
type Pattern = Vec<Vec<usize>>;

/// Finds ways to fill the sides exactly from the available group sizes.
struct Fill<'a> {
    shape: &'a Shape,
    count: &'a [usize; MAX_SIDE_PLAYERS + 1],
    players: usize,
    /// A group size the match must use.
    required: Option<usize>,
    wanted: usize,
    meter: &'a mut Meter,
    left: u64,
    /// Group sizes of two or more that are available, largest first, with the
    /// players they and everything smaller could still add.
    sizes: Vec<(usize, usize)>,
    rules: Vec<SideSize>,
    filled: Vec<usize>,
    pattern: Pattern,
    dead_ends: BTreeSet<(usize, Vec<usize>, bool)>,
    found: Vec<Pattern>,
}

impl<'a> Fill<'a> {
    /// Up to `wanted` different patterns, and whether the search was able to
    /// finish or find them all.
    fn run(
        shape: &'a Shape,
        tally: &'a Tally,
        players: usize,
        required: Option<usize>,
        wanted: usize,
        meter: &'a mut Meter,
    ) -> (Vec<Pattern>, bool) {
        let mut sizes = Vec::new();
        let mut reach = tally.count[1];
        let counts = tally.count.iter().enumerate();
        for (size, &count) in counts.take(shape.largest_side + 1).skip(2) {
            if count > 0 {
                reach += size * count;
                sizes.push((size, reach));
            }
        }
        sizes.reverse();
        let mut this = Self {
            shape,
            count: &tally.count,
            players,
            required,
            wanted,
            meter,
            left: FILL_STEPS,
            sizes,
            rules: Vec::new(),
            filled: vec![0; shape.count()],
            pattern: vec![Vec::new(); shape.count()],
            dead_ends: BTreeSet::new(),
            found: Vec::new(),
        };
        // Equal sides first, then as much difference as the format allows.
        for difference in 0..=shape.difference.min(shape.largest_side - 1) {
            for smallest in 1..=shape.largest_side {
                this.rules = shape
                    .sides
                    .iter()
                    .map(|s| {
                        SideSize::between(s.min.max(smallest), s.max.min(smallest + difference))
                    })
                    .collect();
                let low: usize = this.rules.iter().map(|r| r.min).sum();
                let high: usize = this.rules.iter().map(|r| r.max).sum();
                if this.rules.iter().any(|r| r.min > r.max) || players < low || players > high {
                    continue;
                }
                this.dead_ends.clear();
                if !this.next_size(0, 0, false) {
                    let complete = this.found.len() >= this.wanted;
                    return (this.found, complete);
                }
            }
        }
        (this.found, true)
    }

    fn step(&mut self) -> bool {
        self.left = self.left.saturating_sub(1);
        self.left > 0 && self.meter.step()
    }

    /// Returns false to stop: enough patterns, or no steps left.
    fn next_size(&mut self, at: usize, players: usize, used: bool) -> bool {
        if !self.step() {
            return false;
        }
        let Some(&(size, reach)) = self.sizes.get(at) else {
            return self.finish(players, used);
        };
        if players + reach < self.players {
            return true;
        }
        let key = (at, self.filled.clone(), used);
        if self.dead_ends.contains(&key) {
            return true;
        }
        let already = self.found.len();
        let mut taken = vec![0; self.filled.len()];
        let available = self.count[size];
        if !self.next_side(at, 0, available, &key.1, &mut taken, (players, used)) {
            return false;
        }
        if self.found.len() == already {
            self.dead_ends.insert(key);
        }
        true
    }

    fn next_side(
        &mut self,
        at: usize,
        side: usize,
        available: usize,
        before: &[usize],
        taken: &mut [usize],
        (players, used): (usize, bool),
    ) -> bool {
        let size = self.sizes[at].0;
        if side == before.len() {
            let uses = self.required == Some(size) && taken.iter().any(|&t| t > 0);
            return self.next_size(at + 1, players, used || uses);
        }
        let mut most = available
            .min((self.rules[side].max - before[side]) / size)
            .min((self.players - players) / size);
        if let Some(twin) = self.shape.twin[side]
            && before[twin] == before[side]
        {
            most = most.min(taken[twin]);
        }
        for groups in (0..=most).rev() {
            if !self.step() {
                return false;
            }
            taken[side] = groups;
            self.filled[side] = before[side] + groups * size;
            let length = self.pattern[side].len();
            self.pattern[side].extend(std::iter::repeat_n(size, groups));
            let go_on = self.next_side(
                at,
                side + 1,
                available - groups,
                before,
                taken,
                (players + groups * size, used),
            );
            self.pattern[side].truncate(length);
            self.filled[side] = before[side];
            taken[side] = 0;
            if !go_on {
                return false;
            }
        }
        true
    }

    /// Complete the sides with solo players, if there are enough.
    fn finish(&mut self, players: usize, used: bool) -> bool {
        let solos = self.players - players;
        let used = match self.required {
            None => true,
            Some(1) => solos > 0,
            Some(_) => used,
        };
        let needed: usize = self
            .filled
            .iter()
            .zip(&self.rules)
            .map(|(&f, r)| r.min.saturating_sub(f))
            .sum();
        let room: usize = self
            .filled
            .iter()
            .zip(&self.rules)
            .map(|(&f, r)| r.max - f)
            .sum();
        if !used || solos > self.count[1] || solos < needed || solos > room {
            return true;
        }
        let mut pattern = self.pattern.clone();
        let mut sizes = self.filled.clone();
        for _ in 0..solos {
            // Sides below their minimum come first, then the smallest side.
            let Some(side) = (0..sizes.len())
                .filter(|&s| sizes[s] < self.rules[s].max)
                .min_by_key(|&s| (sizes[s] >= self.rules[s].min, sizes[s], s))
            else {
                return true;
            };
            sizes[side] += 1;
            pattern[side].push(1);
        }
        if !self.found.contains(&pattern) {
            self.found.push(pattern);
        }
        self.found.len() < self.wanted
    }
}

// ---------------------------------------------------------------------------
// Bounded search
// ---------------------------------------------------------------------------

/// One try at one preference level.
struct Bounded<'a> {
    units: &'a [Unit],
    shape: &'a Shape,
    level: &'a Level,
    /// The whole limit, available once an acceptable match is known.
    limit: u64,
    meter: &'a mut Meter,
    best: &'a mut Option<Candidate>,
}

impl Bounded<'_> {
    fn run(mut self) {
        self.raise_cap();
        let Some(pool) = self.pool() else { return };
        // With one player on every side and no bonus, the gap is the spread,
        // and the tightest window is already the answer.
        let singles = self.shape.largest_side == 1
            && pool
                .iter()
                .all(|&i| self.units[i].strength * 2 == self.units[i].position());
        let windows = self.windows(&pool, singles);
        for (width, low) in windows {
            // Later windows are at least this wide, and a match in one is only
            // better than an even match if its spread is smaller.
            let settled = self
                .best
                .as_ref()
                .is_some_and(|b| b.spread <= width && (singles || b.gap.points == 0));
            if settled || self.meter.spent() {
                return;
            }
            self.search_window(&pool, low, low + width);
            self.raise_cap();
        }
    }

    fn raise_cap(&mut self) {
        if self.best.is_some() {
            self.meter.cap = self.limit;
        }
    }

    fn is_longest(&self, index: usize) -> bool {
        self.level.longest.contains(&index)
    }

    /// Candidates closest in rating to a longest-waiting unit, with a quota for
    /// each group size. `None` when the steps ran out.
    fn pool(&mut self) -> Option<Vec<usize>> {
        let start = self.level.longest.start;
        if !self.meter.steps_by(self.units.len() - start) {
            return None;
        }
        let mut anchors: Vec<i64> = self.units[self.level.longest.clone()]
            .iter()
            .map(Unit::position)
            .collect();
        anchors.sort_unstable();
        let mut nearest: Vec<(u64, usize)> = (start..self.units.len())
            .map(|i| {
                let position = self.units[i].position();
                let above = anchors.partition_point(|&a| a < position);
                let distance = [above.checked_sub(1), Some(above)]
                    .into_iter()
                    .flatten()
                    .filter_map(|a| anchors.get(a))
                    .map(|a| a.abs_diff(position))
                    .min()
                    .unwrap_or(u64::MAX);
                (distance, i)
            })
            .collect();
        nearest.sort_unstable();
        let mut taken = [0; MAX_SIDE_PLAYERS + 1];
        let mut pool: Vec<usize> = nearest
            .into_iter()
            .map(|(_, i)| i)
            .filter(|&i| {
                let size = self.units[i].size;
                taken[size] += size;
                taken[size] <= POOL_PLAYERS
            })
            .collect();
        pool.sort_unstable();
        Some(pool)
    }

    /// Rating windows whose groups can fill the sides, narrowest first, as
    /// `(width, lowest rating)`.
    fn windows(&mut self, pool: &[usize], tightest_only: bool) -> BTreeSet<(i64, i64)> {
        let units = self.units;
        let mut by_low = pool.to_vec();
        by_low.sort_by_key(|&i| (units[i].lowest, i));
        let mut by_high = pool.to_vec();
        by_high.sort_by_key(|&i| (units[i].highest, i));
        let mut lows: Vec<i64> = by_low.iter().map(|&i| units[i].lowest).collect();
        lows.dedup();
        let mut highs: Vec<i64> = by_high.iter().map(|&i| units[i].highest).collect();
        highs.dedup();
        let widest = self.level.spread.map_or(i64::MAX, i64::from);

        let mut windows = BTreeSet::new();
        let mut tally = Tally::default();
        // Units counted so far have `highest` below `highs[top]`.
        let (mut top, mut added, mut removed) = (0, 0, 0);
        for &low in &lows {
            while units[by_low[removed]].lowest < low {
                let index = by_low[removed];
                if top > 0 && units[index].highest <= highs[top - 1] {
                    self.count(&mut tally, index, false);
                }
                removed += 1;
            }
            // The tightest top never moves down as the bottom moves up.
            let mut usable = top > 0 && self.can_fill(&tally);
            while !usable && top < highs.len() && highs[top] - low <= widest {
                while added < by_high.len() && units[by_high[added]].highest == highs[top] {
                    if units[by_high[added]].lowest >= low {
                        self.count(&mut tally, by_high[added], true);
                    }
                    added += 1;
                }
                top += 1;
                usable = self.can_fill(&tally);
            }
            if self.meter.spent() {
                break;
            }
            if !usable {
                if top == highs.len() {
                    break;
                }
                continue;
            }
            for wider in WIDENINGS {
                let Some(&high) = highs.get(top - 1 + wider) else {
                    break;
                };
                if high - low > widest || (tightest_only && wider > 0) {
                    break;
                }
                windows.insert((high - low, low));
            }
        }
        windows
    }

    fn count(&self, tally: &mut Tally, index: usize, add: bool) {
        let size = self.units[index].size;
        let longest = usize::from(self.is_longest(index));
        if add {
            tally.count[size] += 1;
            tally.longest[size] += longest;
            tally.players += size;
        } else {
            tally.count[size] -= 1;
            tally.longest[size] -= longest;
            tally.players -= size;
        }
    }

    fn can_fill(&mut self, tally: &Tally) -> bool {
        tally.players >= self.level.players
            && (1..=self.shape.largest_side).any(|size| {
                tally.longest[size] > 0
                    && !Fill::run(
                        self.shape,
                        tally,
                        self.level.players,
                        Some(size),
                        1,
                        self.meter,
                    )
                    .0
                    .is_empty()
            })
    }

    fn search_window(&mut self, pool: &[usize], low: i64, high: i64) {
        if !self.meter.steps_by(pool.len()) {
            return;
        }
        let units = self.units;
        let middle = low + high;
        let mut members: Vec<usize> = pool
            .iter()
            .copied()
            .filter(|&i| units[i].lowest >= low && units[i].highest <= high)
            .collect();
        members.sort_by_key(|&i| (units[i].position().abs_diff(middle), i));
        let mut tally = Tally::default();
        for &index in &members {
            self.count(&mut tally, index, true);
        }
        for size in 1..=self.shape.largest_side {
            let Some(&anchor) = members
                .iter()
                .find(|&&i| units[i].size == size && self.is_longest(i))
            else {
                continue;
            };
            let (patterns, _) = Fill::run(
                self.shape,
                &tally,
                self.level.players,
                Some(size),
                PATTERNS,
                self.meter,
            );
            for pattern in patterns {
                let start = self.deal(&members, anchor, middle, &pattern);
                self.improve(&members, start);
                let even = |b: &Candidate| b.gap.points == 0 && b.spread <= high - low;
                if self.meter.spent() || self.best.as_ref().is_some_and(even) {
                    return;
                }
            }
        }
    }

    /// Choose groups for a pattern and share them out, larger and more extreme
    /// groups first, each to the side it evens out most.
    fn deal(
        &mut self,
        members: &[usize],
        anchor: usize,
        middle: i64,
        pattern: &Pattern,
    ) -> Vec<Option<usize>> {
        let units = self.units;
        let mut slots = vec![[0usize; MAX_SIDE_PLAYERS + 1]; pattern.len()];
        let mut needed = [0usize; MAX_SIDE_PLAYERS + 1];
        for (side, sizes) in pattern.iter().enumerate() {
            for &size in sizes {
                slots[side][size] += 1;
                needed[size] += 1;
            }
        }
        let mut chosen = vec![anchor];
        needed[units[anchor].size] -= 1;
        for &index in members {
            let size = units[index].size;
            if index != anchor && needed[size] > 0 {
                needed[size] -= 1;
                chosen.push(index);
            }
        }
        // Twice the strength above or below the middle of the window.
        let lean = |i: usize| units[i].strength * 2 - middle * units[i].size as i64;
        chosen.sort_by_key(|&i| {
            (
                std::cmp::Reverse(units[i].size),
                std::cmp::Reverse(lean(i).unsigned_abs()),
                i,
            )
        });
        let mut leans = vec![0i64; pattern.len()];
        let mut side_of = vec![None; members.len()];
        for index in chosen {
            let size = units[index].size;
            let weight = lean(index);
            let side = (0..pattern.len())
                .filter(|&s| slots[s][size] > 0)
                .min_by_key(|&s| (if weight >= 0 { leans[s] } else { -leans[s] }, s));
            let place = members.iter().position(|&m| m == index);
            if let (Some(side), Some(place)) = (side, place) {
                slots[side][size] -= 1;
                leans[side] += weight;
                side_of[place] = Some(side);
            }
        }
        side_of
    }

    /// Repeat the best single change until none helps, then keep the result.
    fn improve(&mut self, members: &[usize], side_of: Vec<Option<usize>>) {
        let mut board = Board::new(self, members, side_of);
        if !self.meter.arrangement() {
            return;
        }
        self.record(&board);
        let start = board.score;
        while let Some(change) = board
            .best_change(self, false)
            .or_else(|| board.best_change(self, true))
        {
            board.apply(self, &change);
        }
        if board.score.compare(&start) == Ordering::Less {
            self.record(&board);
        }
    }

    fn record(&mut self, board: &Board) {
        if !board.score.gap.within(self.level.balance) {
            return;
        }
        let mut sides = vec![Vec::new(); self.shape.count()];
        for (place, side) in board.side_of.iter().enumerate() {
            if let Some(side) = side {
                sides[*side].push(board.members[place]);
            }
        }
        keep_better(
            self.best,
            Candidate {
                sides: self.shape.canonical(sides),
                gap: board.score.gap,
                spread: board.score.spread,
            },
        );
    }
}

/// How good an arrangement is while improving it. `unevenness` adds up how far
/// every side is from the match average, which gives direction when more than
/// two sides share the extremes.
#[derive(Clone, Copy)]
struct Score {
    gap: Gap,
    unevenness: i64,
    spread: i64,
}

impl Score {
    fn compare(&self, other: &Self) -> Ordering {
        self.gap
            .compare(&other.gap)
            .then(self.unevenness.cmp(&other.unevenness))
            .then(self.spread.cmp(&other.spread))
    }
}

/// Up to three groups changing place; `None` is the bench.
#[derive(Clone, Copy)]
struct Change {
    moves: [(usize, Option<usize>); 3],
    count: usize,
}

impl Change {
    fn new(moves: &[(usize, Option<usize>)]) -> Self {
        let mut change = Self {
            moves: [(0, None); 3],
            count: moves.len(),
        };
        change.moves[..moves.len()].copy_from_slice(moves);
        change
    }

    fn moves(&self) -> &[(usize, Option<usize>)] {
        &self.moves[..self.count]
    }
}

/// An arrangement of the groups in one window.
struct Board<'a> {
    members: &'a [usize],
    side_of: Vec<Option<usize>>,
    sides: [Side; MAX_SIDES],
    longest: usize,
    score: Score,
}

impl<'a> Board<'a> {
    fn new(search: &Bounded, members: &'a [usize], side_of: Vec<Option<usize>>) -> Self {
        let mut sides = [Side::default(); MAX_SIDES];
        let mut longest = 0;
        for (&index, side) in members.iter().zip(&side_of) {
            if let Some(side) = *side {
                sides[side].size += search.units[index].size as i64;
                sides[side].strength += search.units[index].strength;
                longest += usize::from(search.is_longest(index));
            }
        }
        let used = &sides[..search.shape.count()];
        let mut board = Self {
            members,
            score: Score {
                gap: average_gap(used),
                unevenness: unevenness(used, search.level.players),
                spread: 0,
            },
            side_of,
            sides,
            longest,
        };
        board.score.spread = board.spread_after(search, &[]);
        board
    }

    fn spread_after(&self, search: &Bounded, moves: &[(usize, Option<usize>)]) -> i64 {
        let (mut low, mut high) = (i64::MAX, i64::MIN);
        for (place, &index) in self.members.iter().enumerate() {
            let side = moves
                .iter()
                .find(|m| m.0 == place)
                .map_or(self.side_of[place], |m| m.1);
            if side.is_some() {
                low = low.min(search.units[index].lowest);
                high = high.max(search.units[index].highest);
            }
        }
        high - low
    }

    /// Sides and number of longest-waiting groups after a change.
    fn after(&self, search: &Bounded, change: &Change) -> ([Side; MAX_SIDES], usize) {
        let mut sides = self.sides;
        let mut longest = self.longest;
        for &(place, to) in change.moves() {
            let index = self.members[place];
            let unit = search.units[index];
            let counted = usize::from(search.is_longest(index));
            if let Some(from) = self.side_of[place] {
                sides[from].size -= unit.size as i64;
                sides[from].strength -= unit.strength;
                longest -= counted;
            }
            if let Some(to) = to {
                sides[to].size += unit.size as i64;
                sides[to].strength += unit.strength;
                longest += counted;
            }
        }
        (sides, longest)
    }

    /// Score a change if it is allowed and better than `than`.
    fn better(&self, search: &Bounded, change: &Change, than: &Score) -> Option<Score> {
        let (sides, longest) = self.after(search, change);
        let used = &sides[..search.shape.count()];
        if longest == 0 || !search.shape.sizes_allowed(used) {
            return None;
        }
        let gap = average_gap(used);
        if gap.compare(&than.gap) == Ordering::Greater {
            return None;
        }
        let mut score = Score {
            gap,
            unevenness: unevenness(used, search.level.players),
            spread: self.score.spread,
        };
        let touches_bench = change
            .moves()
            .iter()
            .any(|m| m.1.is_none() || self.side_of[m.0].is_none());
        if touches_bench {
            score.spread = self.spread_after(search, change.moves());
        }
        (score.compare(than) == Ordering::Less).then_some(score)
    }

    /// The most helpful change, or `None` when nothing helps or steps ran out.
    /// `pairs` looks at two groups exchanged for one; otherwise single moves
    /// and one-for-one exchanges.
    fn best_change(&self, search: &mut Bounded, pairs: bool) -> Option<Change> {
        if pairs && self.score.gap.points == 0 {
            return None;
        }
        let (units, difference) = (search.units, search.shape.difference);
        let size = |place: usize| units[self.members[place]].size;
        let (playing, bench): (Vec<usize>, Vec<usize>) =
            (0..self.members.len()).partition(|&p| self.side_of[p].is_some());
        let sides = search.shape.count();
        let mut best: Option<(Score, Change)> = None;
        let mut consider = |search: &mut Bounded, moves: &[(usize, Option<usize>)]| {
            if !search.meter.arrangement() {
                return false;
            }
            let change = Change::new(moves);
            let than = best.as_ref().map_or(self.score, |b| b.0);
            if let Some(score) = self.better(search, &change, &than) {
                best = Some((score, change));
            }
            true
        };

        if !pairs {
            for (at, &one) in playing.iter().enumerate() {
                let from = self.side_of[one];
                if difference > 0 {
                    for to in (0..sides).map(Some).filter(|&to| to != from) {
                        if !consider(search, &[(one, to)]) {
                            return None;
                        }
                    }
                }
                for &other in &playing[at + 1..] {
                    let to = self.side_of[other];
                    if to != from && !consider(search, &[(one, to), (other, from)]) {
                        return None;
                    }
                }
                for &other in bench.iter().filter(|&&o| size(o) == size(one)) {
                    if !consider(search, &[(one, None), (other, from)]) {
                        return None;
                    }
                }
            }
            return best.map(|b| b.1);
        }

        // Two groups on one side, or two on the bench, for one group elsewhere.
        for group in (0..sides).map(Some).chain([None]) {
            let source = if group.is_some() { &playing } else { &bench };
            let source: Vec<usize> = source
                .iter()
                .copied()
                .filter(|&p| self.side_of[p] == group)
                .collect();
            for (at, &first) in source.iter().enumerate() {
                for &second in &source[at + 1..] {
                    if !search.meter.step() {
                        return None;
                    }
                    let both = size(first) + size(second);
                    for (one, &to) in self.side_of.iter().enumerate() {
                        // The number of players in the match must not change.
                        let on_bench = to.is_none() || group.is_none();
                        if to == group
                            || size(one) == 1 && on_bench
                            || on_bench && size(one) != both
                        {
                            continue;
                        }
                        if !consider(search, &[(first, to), (second, to), (one, group)]) {
                            return None;
                        }
                    }
                }
            }
        }
        best.map(|b| b.1)
    }

    fn apply(&mut self, search: &Bounded, change: &Change) {
        let (sides, longest) = self.after(search, change);
        self.sides = sides;
        self.longest = longest;
        for &(place, to) in change.moves() {
            self.side_of[place] = to;
        }
        let used = &self.sides[..search.shape.count()];
        self.score = Score {
            gap: average_gap(used),
            unevenness: unevenness(used, search.level.players),
            spread: self.spread_after(search, &[]),
        };
    }
}

fn unevenness(sides: &[Side], players: usize) -> i64 {
    let total: i64 = sides.iter().map(|s| s.strength).sum();
    sides
        .iter()
        .map(|s| (s.strength * players as i64 - total * s.size).abs())
        .sum()
}
