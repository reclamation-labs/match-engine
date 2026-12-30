//! Requirements F3, G1 to G4 and M1 to M7: groups and forming one match.
use std::collections::BTreeSet;

use match_engine::format::{Format, RelaxingLimit, SideSize};
use match_engine::formation::{
    FormationError, FormedMatch, Group, MAX_GROUPS, NoMatchReason, Outcome, Player, SearchLimit,
    SearchMethod, form_match,
};

/// Tiny generator for synthetic queues (xorshift).
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n
    }

    fn between(&mut self, low: u64, high: u64) -> u64 {
        low + self.below(high - low + 1)
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.below(i as u64 + 1) as usize);
        }
    }
}

fn solo(id: &str, rating: i32, joined_ms: u64) -> Group {
    Group::solo(id, rating, joined_ms).unwrap()
}

fn group(id: &str, ratings: &[i32], joined_ms: u64) -> Group {
    let members = ratings
        .iter()
        .enumerate()
        .map(|(i, &r)| Player::new(&format!("{id}.{i}"), r))
        .collect();
    Group::new(id, members, joined_ms).unwrap()
}

fn even(sides: usize, min: usize, max: usize) -> Format {
    Format::equal_sides("format", sides, min, max).unwrap()
}

fn limit(steps: u64) -> SearchLimit {
    SearchLimit::new(steps).unwrap()
}

fn matched(format: &Format, waiting: &[Group], now_ms: u64) -> FormedMatch {
    let formation = form_match(format, waiting, now_ms, SearchLimit::default()).unwrap();
    match formation.outcome {
        Outcome::Match(found) => found,
        Outcome::NoMatch(reason) => panic!("no match: {reason:?}"),
    }
}

fn refused(format: &Format, waiting: &[Group], now_ms: u64) -> NoMatchReason {
    let formation = form_match(format, waiting, now_ms, SearchLimit::default()).unwrap();
    match formation.outcome {
        Outcome::NoMatch(reason) => reason,
        Outcome::Match(found) => panic!("unexpected match: {found:?}"),
    }
}

fn side_groups(found: &FormedMatch) -> Vec<Vec<&str>> {
    found
        .sides
        .iter()
        .map(|s| s.groups.iter().map(String::as_str).collect())
        .collect()
}

// ---------------------------------------------------------------------------
// Independent brute force, straight from the requirements
// ---------------------------------------------------------------------------

/// Gap as numerator and denominator.
type Fraction = (i128, i128);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Expected {
    /// The longest-waiting group is out of patience.
    patient: bool,
    players: usize,
    joined: u64,
    gap: Fraction,
    spread: i64,
    /// Queue positions on each side.
    sides: Vec<Vec<usize>>,
}

impl Expected {
    fn beats(&self, other: &Self) -> bool {
        let gap = (self.gap.0 * other.gap.1).cmp(&(other.gap.0 * self.gap.1));
        let players = other.players.cmp(&self.players);
        let joined = self.joined.cmp(&other.joined);
        let first = match (self.patient, other.patient) {
            (true, true) => joined.then(players),
            (false, false) => players.then(joined),
            (mine, _) => return mine,
        };
        first
            .then(gap)
            .then(self.spread.cmp(&other.spread))
            .then_with(|| self.sides.cmp(&other.sides))
            .is_lt()
    }
}

fn relaxed(limit: Option<RelaxingLimit>, waited_ms: u64) -> i128 {
    limit.map_or(i128::MAX / 1_000_000, |l| i128::from(l.after(waited_ms)))
}

/// Check one arrangement against every rule and measure it.
fn measure(format: &Format, queue: &[&Group], place: &[usize], now_ms: u64) -> Option<Expected> {
    let count = format.sides().len();
    let mut sides = vec![Vec::new(); count];
    let mut size = vec![0usize; count];
    let mut sum = vec![0i128; count];
    let mut ratings = Vec::new();
    let mut joined = u64::MAX;
    for (at, &side) in place.iter().enumerate().filter(|(_, side)| **side < count) {
        sides[side].push(at);
        joined = joined.min(queue[at].joined_ms());
        for member in queue[at].members() {
            size[side] += 1;
            sum[side] += i128::from(member.rating) + i128::from(queue[at].bonus());
            ratings.push(i64::from(member.rating));
        }
    }
    let fits = size
        .iter()
        .zip(format.sides())
        .all(|(&n, rule)| n >= rule.min && n <= rule.max);
    if !fits || size.iter().max()? - size.iter().min()? > format.max_size_difference() {
        return None;
    }
    let mut gap = (0, 1);
    for a in 0..count {
        for b in 0..count {
            let over = (size[a] * size[b]) as i128;
            let points = sum[a] * size[b] as i128 - sum[b] * size[a] as i128;
            if points * gap.1 > gap.0 * over {
                gap = (points, over);
            }
        }
    }
    let spread = ratings.iter().max()? - ratings.iter().min()?;
    let waited = now_ms - joined;
    if gap.0 > relaxed(format.balance_limit(), waited) * gap.1
        || i128::from(spread) > relaxed(format.spread_limit(), waited)
    {
        return None;
    }
    Some(Expected {
        patient: format.patience_ms().is_some_and(|p| waited >= p),
        players: ratings.len(),
        joined,
        gap,
        spread,
        sides,
    })
}

fn brute_force(format: &Format, waiting: &[Group], now_ms: u64) -> Option<Expected> {
    let mut queue: Vec<&Group> = waiting.iter().collect();
    queue.sort_by_key(|g| (g.joined_ms(), g.id().to_string()));
    let choices = format.sides().len() + 1;
    let mut place = vec![0; queue.len()];
    let mut best: Option<Expected> = None;
    loop {
        if let Some(found) = measure(format, &queue, &place, now_ms)
            && best.as_ref().is_none_or(|b| found.beats(b))
        {
            best = Some(found);
        }
        // Count up in base `choices`; the last choice means not placed.
        let Some(at) = place.iter().position(|&p| p + 1 < choices) else {
            return best;
        };
        place[..at].fill(0);
        place[at] += 1;
    }
}

/// Read an answer back through the brute-force rules.
fn verify(format: &Format, waiting: &[Group], found: &FormedMatch, now_ms: u64) -> Expected {
    let mut queue: Vec<&Group> = waiting.iter().collect();
    queue.sort_by_key(|g| (g.joined_ms(), g.id().to_string()));
    let mut place = vec![usize::MAX; queue.len()];
    let mut players = BTreeSet::new();
    for (side, formed) in found.sides.iter().enumerate() {
        let mut on_side = Vec::new();
        for id in &formed.groups {
            let at = queue.iter().position(|g| g.id() == id).unwrap();
            assert_eq!(place[at], usize::MAX, "group {id} placed twice");
            place[at] = side;
            on_side.extend(queue[at].members().iter().map(|m| m.id.clone()));
        }
        assert_eq!(formed.players, on_side, "a group must be placed whole");
        players.extend(on_side);
    }
    assert_eq!(players.len(), found.players);
    let measured = measure(format, &queue, &place, now_ms).expect("a proposal obeys every rule");
    let (points, over) = found.balance_gap.fraction();
    assert_eq!(
        measured.gap.0 * i128::from(over),
        i128::from(points) * measured.gap.1
    );
    assert_eq!(measured.spread, i64::from(found.rating_spread));
    assert_eq!(measured.joined, now_ms - found.longest_wait_ms);
    assert_eq!(measured.patient, found.out_of_patience);
    assert!(found.possible_since_ms <= now_ms);
    measured
}

/// A small random format and queue. Sides may differ, and ratings are close
/// enough together that ties are common.
fn small_case(rng: &mut Rng) -> (Format, Vec<Group>, u64) {
    let format = loop {
        let count = rng.between(2, 4) as usize;
        let same = rng.below(2) == 0;
        let first = SideSize::between(rng.between(1, 2) as usize, rng.between(1, 4) as usize);
        let sides: Vec<SideSize> = (0..count)
            .map(|_| match same {
                true => first,
                false => {
                    let min = rng.between(1, 2) as usize;
                    SideSize::between(min, min + rng.below(3) as usize)
                }
            })
            .collect();
        let Ok(mut format) = Format::new("small", &sides, rng.below(4) as usize) else {
            continue;
        };
        if rng.below(2) == 0 {
            let start = rng.below(12) as u32;
            let limit = RelaxingLimit::new(start, rng.below(3) as u32, start + 10).unwrap();
            format = format.with_balance_limit(limit);
        }
        if rng.below(3) == 0 {
            let start = rng.below(30) as u32;
            let limit = RelaxingLimit::new(start, rng.below(4) as u32, start + 20).unwrap();
            format = format.with_spread_limit(limit);
        }
        // Joining times are 0 to 8 s and the present is 8 to 18 s.
        break match rng.below(5) {
            0 => format,
            1 => format.without_patience(),
            2 => format.with_patience_ms(0),
            _ => format.with_patience_ms(rng.below(18) * 1_000),
        };
    };
    let most = match format.sides().len() {
        2 => 8,
        3 => 6,
        _ => 5,
    };
    let waiting = (0..rng.between(most / 2, most))
        .map(|i| {
            let size = [1, 1, 1, 2, 2, 3, 4][rng.below(7) as usize];
            let ratings: Vec<i32> = (0..size).map(|_| rng.below(50) as i32 - 20).collect();
            let joined = rng.below(5) * 2_000;
            let group = group(&format!("g{}-{i}", rng.below(10)), &ratings, joined);
            match rng.below(4) {
                0 if size > 1 => group.with_bonus(rng.below(9) as u32),
                _ => group,
            }
        })
        .collect();
    (format, waiting, 8_000 + rng.below(10_000))
}

#[test]
fn m5_m6_small_cases_equal_an_independent_brute_force() {
    let mut rng = Rng(0x5eed_0001);
    let (mut found_some, mut found_none) = (0, 0);
    for case in 0..1_500 {
        let (format, waiting, now_ms) = small_case(&mut rng);
        let formation = form_match(&format, &waiting, now_ms, SearchLimit::default()).unwrap();
        assert_eq!(formation.search.method, SearchMethod::Complete);
        assert!(formation.search.steps <= formation.search.limit);
        let expected = brute_force(&format, &waiting, now_ms);
        match (&formation.outcome, expected) {
            (Outcome::Match(found), Some(expected)) => {
                found_some += 1;
                let measured = verify(&format, &waiting, found, now_ms);
                assert!(
                    !expected.beats(&measured) && !measured.beats(&expected),
                    "case {case}: {format:?}\n{waiting:?}\n{measured:?}\n{expected:?}"
                );
            }
            (Outcome::NoMatch(_), None) => found_none += 1,
            (outcome, expected) => {
                panic!("case {case}: {format:?}\n{waiting:?}\n{outcome:?}\n{expected:?}")
            }
        }
    }
    // The generator must keep producing both kinds.
    assert!(
        found_some > 400 && found_none > 200,
        "{found_some} {found_none}"
    );
}

#[test]
fn m6_the_reason_for_no_match_is_the_true_one() {
    let mut rng = Rng(0x5eed_0002);
    let mut seen = [0; 3];
    for _ in 0..1_000 {
        let (format, waiting, now_ms) = small_case(&mut rng);
        let formation = form_match(&format, &waiting, now_ms, SearchLimit::default()).unwrap();
        let Outcome::NoMatch(reason) = formation.outcome else {
            continue;
        };
        let unlimited = Format::new("free", format.sides(), format.max_size_difference()).unwrap();
        let fits = brute_force(&unlimited, &waiting, now_ms).is_some();
        match reason {
            NoMatchReason::NotEnoughPlayers { waiting, needed } => {
                assert!(waiting < needed && !fits);
                seen[0] += 1;
            }
            NoMatchReason::GroupsDoNotFit => {
                assert!(!fits);
                seen[1] += 1;
            }
            NoMatchReason::OutsideLimits => {
                assert!(fits);
                seen[2] += 1;
            }
            other => panic!("a complete search cannot answer {other:?}"),
        }
    }
    assert!(seen.iter().all(|&n| n > 5), "{seen:?}");
}

#[test]
fn m6_a_bounded_search_obeys_every_rule_and_never_claims_a_proof() {
    let mut rng = Rng(0x5eed_0003);
    let (mut bounded, mut possible, mut found_one, mut best) = (0, 0, 0, 0);
    for _ in 0..1_500 {
        let (format, waiting, now_ms) = small_case(&mut rng);
        let steps = [1, 7, 40, 200, 1_000][rng.below(5) as usize];
        let formation = form_match(&format, &waiting, now_ms, limit(steps)).unwrap();
        assert!(formation.search.steps <= steps);
        assert!(formation.search.arrangements <= formation.search.steps);
        let expected = brute_force(&format, &waiting, now_ms);
        if formation.search.method == SearchMethod::Bounded {
            bounded += 1;
            possible += usize::from(expected.is_some());
        }
        match formation.outcome {
            Outcome::Match(found) => {
                let measured = verify(&format, &waiting, &found, now_ms);
                let expected = expected.unwrap();
                assert!(!measured.beats(&expected));
                if formation.search.method == SearchMethod::Complete {
                    assert!(!expected.beats(&measured));
                } else {
                    found_one += 1;
                    best += usize::from(!expected.beats(&measured));
                }
            }
            Outcome::NoMatch(reason) => {
                if formation.search.method == SearchMethod::Bounded {
                    assert_eq!(reason, NoMatchReason::SearchLimitReached);
                } else {
                    assert!(expected.is_none());
                }
            }
        }
    }
    println!("bounded {bounded}, possible {possible}, found {found_one}, best {best}");
    assert!(bounded > 300 && found_one > 50);
}

#[test]
fn m5_the_answer_does_not_depend_on_input_order() {
    let mut rng = Rng(0x5eed_0004);
    for case in 0..400 {
        let (format, mut waiting, now_ms) = small_case(&mut rng);
        let steps = limit(if case % 2 == 0 { 200_000 } else { 300 });
        let first = form_match(&format, &waiting, now_ms, steps).unwrap();
        for _ in 0..3 {
            rng.shuffle(&mut waiting);
            assert_eq!(form_match(&format, &waiting, now_ms, steps).unwrap(), first);
        }
    }
    let (format, mut waiting) = (even(2, 10, 10), big_queue(&mut rng, true));
    let first = form_match(&format, &waiting, 100_000, SearchLimit::default()).unwrap();
    assert_eq!(first.search.method, SearchMethod::Bounded);
    for _ in 0..3 {
        rng.shuffle(&mut waiting);
        let again = form_match(&format, &waiting, 100_000, SearchLimit::default()).unwrap();
        assert_eq!(again, first);
    }
}

// ---------------------------------------------------------------------------
// One requirement at a time
// ---------------------------------------------------------------------------

#[test]
fn f3_a_fuller_match_is_preferred_even_if_less_balanced() {
    let hockey = even(2, 4, 6);
    let mut waiting: Vec<Group> = (0..8).map(|i| solo(&format!("p{i}"), 1000, i)).collect();
    assert_eq!(matched(&hockey, &waiting, 100).players, 8);
    for i in 8..12 {
        waiting.push(solo(&format!("p{i}"), 1000 + 7 * i * i * i, i as u64));
    }
    let found = matched(&hockey, &waiting, 100);
    assert_eq!(found.players, 12);
    assert!(found.balance_gap.points_rounded_up() > 0);
    // Eleven players cannot fill two equal sides of six.
    waiting.pop();
    assert_eq!(matched(&hockey, &waiting, 100).players, 10);
}

#[test]
fn g1_a_group_is_placed_whole_or_not_at_all() {
    // Splitting the pair would give a perfect balance.
    let waiting = [
        group("pair", &[2000, 2000], 0),
        solo("pilot-a", 1000, 1),
        solo("pilot-b", 1000, 2),
    ];
    let found = matched(&even(2, 2, 2), &waiting, 10);
    assert_eq!(
        side_groups(&found),
        [vec!["pair"], vec!["pilot-a", "pilot-b"]]
    );
    assert_eq!(found.balance_gap.fraction(), (1000, 1));
    // A pair fits no side of a duel, so the others play.
    let found = matched(&even(2, 1, 1), &waiting, 10);
    assert_eq!(side_groups(&found), [["pilot-a"], ["pilot-b"]]);
}

#[test]
fn g2_groups_too_large_for_every_side_are_reported() {
    let waiting = [
        group("trio", &[1; 3], 0),
        group("pair", &[1; 2], 0),
        group("crowd", &[1; 40], 0),
    ];
    let formation = form_match(&even(2, 1, 2), &waiting, 0, SearchLimit::default()).unwrap();
    assert_eq!(formation.too_large, ["crowd", "trio"]);
    assert_eq!(
        formation.outcome,
        Outcome::NoMatch(NoMatchReason::GroupsDoNotFit)
    );
    // One side is large enough, so the trio is not too large here.
    let sides = [SideSize::exactly(1), SideSize::between(3, 5)];
    let uneven = Format::new("uneven", &sides, 4).unwrap();
    let formation = form_match(&uneven, &waiting, 0, SearchLimit::default()).unwrap();
    assert_eq!(formation.too_large, ["crowd"]);
}

#[test]
fn g3_a_group_waits_from_when_the_group_joined() {
    // Same players, once as a group that has just formed.
    let duo = Format::equal_sides("duo", 2, 2, 2).unwrap();
    let mut waiting = vec![
        group("early", &[1000, 1000], 100),
        group("later", &[1000, 1000], 200),
        group("last", &[1000, 1000], 900),
    ];
    let found = matched(&duo, &waiting, 1_000);
    assert_eq!(side_groups(&found), [["early"], ["later"]]);
    assert_eq!(found.longest_wait_ms, 900);
    waiting[0] = group("early", &[1000, 1000], 950);
    let found = matched(&duo, &waiting, 1_000);
    assert_eq!(side_groups(&found), [["later"], ["last"]]);
}

#[test]
fn g4_a_bonus_counts_for_balance_and_is_off_by_default() {
    let pair = group("pair", &[1000, 1000], 0);
    assert_eq!(pair.bonus(), 0);
    let others = [
        group("equal", &[1000, 1000], 1),
        group("strong", &[1100, 1100], 1),
    ];
    let format = even(2, 2, 2);
    let mut waiting = vec![pair.clone()];
    waiting.extend(others);
    let found = matched(&format, &waiting, 10);
    assert_eq!(side_groups(&found), [["pair"], ["equal"]]);
    waiting[0] = pair.with_bonus(100);
    let found = matched(&format, &waiting, 10);
    assert_eq!(side_groups(&found), [["pair"], ["strong"]]);
    assert_eq!(found.balance_gap.fraction(), (0, 1));
    // The spread compares the players themselves.
    assert_eq!(found.rating_spread, 100);
}

#[test]
fn m1_balance_compares_averages_not_sums() {
    // One against three: equal averages, very different sums.
    let sides = [SideSize::exactly(1), SideSize::exactly(3)];
    let format = Format::new("uneven", &sides, 2).unwrap();
    let waiting = [
        solo("pilot-a", 1500, 0),
        solo("pilot-b", 1400, 1),
        solo("pilot-c", 1500, 2),
        solo("pilot-d", 1600, 3),
    ];
    let found = matched(&format, &waiting, 10);
    assert_eq!(found.balance_gap.fraction(), (0, 1));
    assert_eq!(side_groups(&found)[0], ["pilot-a"]);
}

#[test]
fn m1_more_than_two_sides_compare_strongest_and_weakest() {
    let waiting = [
        solo("pilot-a", 1000, 0),
        solo("pilot-b", 1010, 0),
        solo("pilot-c", 1025, 0),
    ];
    let found = matched(&even(3, 1, 1), &waiting, 0);
    assert_eq!(found.balance_gap.fraction(), (25, 1));
    assert_eq!(found.balance_gap.to_string(), "25.00");
}

#[test]
fn m2_a_match_outside_its_limits_waits_until_they_relax() {
    let limit = RelaxingLimit::new(50, 10, 200).unwrap();
    let waiting = [solo("pilot-a", 1000, 0), solo("pilot-b", 1100, 3_000)];
    for format in [
        even(2, 1, 1).with_balance_limit(limit),
        even(2, 1, 1).with_spread_limit(limit),
    ] {
        assert_eq!(
            refused(&format, &waiting, 4_999),
            NoMatchReason::OutsideLimits
        );
        let found = matched(&format, &waiting, 5_000);
        assert_eq!(found.possible_since_ms, 5_000);
        assert_eq!(matched(&format, &waiting, 60_000).possible_since_ms, 5_000);
        // Past the ceiling, no wait helps.
        let far = [solo("pilot-a", 1000, 0), solo("pilot-b", 1201, 0)];
        assert_eq!(
            refused(&format, &far, u64::MAX),
            NoMatchReason::OutsideLimits
        );
        let edge = [solo("pilot-a", 1000, 0), solo("pilot-b", 1200, 0)];
        assert_eq!(matched(&format, &edge, u64::MAX).rating_spread, 200);
    }
    let found = matched(&even(2, 1, 1).with_spread_limit(limit), &waiting, 5_000);
    assert_eq!((found.spread_limit, found.balance_limit), (Some(100), None));
}

#[test]
fn m3_the_longest_wait_is_served_before_a_better_balance() {
    let waiting = [
        solo("oldest", 1000, 0),
        solo("pilot-b", 1500, 1),
        solo("pilot-c", 1500, 2),
    ];
    let found = matched(&even(2, 1, 1), &waiting, 10);
    assert_eq!(side_groups(&found), [["oldest"], ["pilot-b"]]);
}

#[test]
fn m3_an_unplaceable_oldest_group_blocks_nobody() {
    // By rating, in a small queue and in one too large to search completely.
    let limit = RelaxingLimit::fixed(300);
    for (size, others) in [(1, 6), (4, 12), (10, 63)] {
        let format = even(2, size, size)
            .with_spread_limit(limit)
            .with_balance_limit(limit);
        let mut waiting = vec![solo("oldest", 9000, 0)];
        for i in 0..others {
            waiting.push(solo(&format!("p{i:02}"), 1000 + i * 4, 1 + i as u64));
        }
        let found = matched(&format, &waiting, 1_000);
        assert_eq!(found.players, 2 * size);
        assert!(found.group_ids().all(|id| id != "oldest"));
        assert_eq!(found.longest_wait_ms, 999, "the next in line is served");
    }
    // By size: four and four can never be made with a group of three when
    // everybody else is in pairs.
    let mut waiting = vec![group("oldest", &[1000; 3], 0)];
    for i in 0..30 {
        waiting.push(group(&format!("pair{i:02}"), &[1000 + i, 1000], 1));
    }
    let found = matched(&even(2, 4, 4), &waiting, 10);
    assert_eq!(found.players, 8);
    assert!(found.group_ids().all(|id| id != "oldest"));
}

#[test]
fn m3_hundreds_of_unplaceable_groups_block_nobody() {
    // Each outlier is far from every other player.
    let format = even(2, 4, 4).with_spread_limit(RelaxingLimit::fixed(200));
    let mut waiting: Vec<Group> = (0..900)
        .map(|i| solo(&format!("far{i:03}"), 10_000 + 500 * i, i as u64))
        .collect();
    for i in 0..40 {
        waiting.push(solo(&format!("p{i:02}"), 1000 + 5 * i, 1_000 + i as u64));
    }
    let found = matched(&format, &waiting, 5_000);
    assert_eq!((found.players, found.longest_wait_ms), (8, 4_000));
}

#[test]
fn m4_candidates_need_not_be_neighbors_in_the_queue() {
    let waiting = [
        solo("pilot-a", 1000, 0),
        solo("pilot-b", 2000, 1),
        solo("pilot-c", 3000, 2),
        solo("pilot-d", 1001, 3),
    ];
    let found = matched(&even(2, 1, 1), &waiting, 10);
    assert_eq!(side_groups(&found), [["pilot-a"], ["pilot-d"]]);
}

#[test]
fn m5_each_preference_only_breaks_ties_of_the_one_before() {
    let duel = even(2, 1, 1);
    // Equal balance and wait: smaller spread. Bonuses make balance differ
    // from spread for single players.
    let waiting = [
        solo("pilot-a", 1000, 0),
        solo("pilot-b", 900, 5).with_bonus(100),
        solo("pilot-c", 1000, 6),
    ];
    let found = matched(&duel, &waiting, 10);
    assert_eq!(side_groups(&found), [["pilot-a"], ["pilot-c"]]);
    // All equal: queue position, that is joining time and then id.
    let waiting = [
        solo("pilot-c", 1000, 0),
        solo("pilot-b", 1000, 0),
        solo("pilot-a", 1000, 0),
    ];
    let found = matched(&duel, &waiting, 10);
    assert_eq!(side_groups(&found), [["pilot-a"], ["pilot-b"]]);
}

#[test]
fn odd_groups_that_cannot_be_composed() {
    let four = even(2, 4, 4);
    let trios = |n: i32| -> Vec<Group> {
        (0..n)
            .map(|i| group(&format!("trio{i}"), &[1000 + i; 3], i as u64))
            .collect()
    };
    // Nine players, but no way to make two fours from threes.
    assert_eq!(
        refused(&four, &trios(3), 100),
        NoMatchReason::GroupsDoNotFit
    );
    let mut waiting = trios(3);
    waiting.push(solo("pilot-a", 1000, 50));
    assert_eq!(refused(&four, &waiting, 100), NoMatchReason::GroupsDoNotFit);
    waiting.push(solo("pilot-b", 1000, 60));
    let found = matched(&four, &waiting, 100);
    assert_eq!(
        side_groups(&found),
        [["trio0", "pilot-a"], ["trio1", "pilot-b"]]
    );
    // Many pairs can never fill sides of five, whatever the search tries.
    let pairs: Vec<Group> = (0..30)
        .map(|i| group(&format!("pair{i:02}"), &[1000, 1000 + i], i as u64))
        .collect();
    let formation = form_match(&even(2, 5, 5), &pairs, 100, SearchLimit::default()).unwrap();
    assert!(matches!(formation.outcome, Outcome::NoMatch(_)));
    assert!(formation.search.steps <= formation.search.limit);
    // Two solo players among them are enough, and they are found.
    let mut waiting = pairs;
    waiting.push(solo("pilot-a", 1000, 90));
    waiting.push(solo("pilot-b", 1000, 95));
    assert_eq!(matched(&even(2, 5, 5), &waiting, 100).players, 10);
}

#[test]
fn a_mixed_large_queue_finds_the_one_way_to_fill_the_sides() {
    // Best fit alone fails here: ten must be four, three and three.
    let mut waiting = Vec::new();
    for i in 0..2 {
        waiting.push(group(&format!("four{i}"), &[1000; 4], 1));
    }
    for i in 0..4 {
        waiting.push(group(&format!("three{i}"), &[1000; 3], 2));
    }
    for steps in [2_000, 200_000] {
        let formation = form_match(&even(2, 10, 10), &waiting, 10, limit(steps)).unwrap();
        let Outcome::Match(found) = formation.outcome else {
            panic!("not found in {steps} steps")
        };
        assert!(found.sides.iter().all(|s| s.groups.len() == 3));
    }
}

// ---------------------------------------------------------------------------
// Ten against ten
// ---------------------------------------------------------------------------

fn big_queue(rng: &mut Rng, grouped: bool) -> Vec<Group> {
    let mut waiting = Vec::new();
    let mut players = 0;
    while players < 64 {
        let size = match grouped {
            true => ([1, 1, 1, 2, 2, 3, 4, 5][rng.below(8) as usize]).min(64 - players),
            false => 1,
        };
        // The sum of three draws gathers ratings around the middle.
        let ratings: Vec<i32> = (0..size)
            .map(|_| 600 + (0..3).map(|_| rng.below(600) as i32).sum::<i32>())
            .collect();
        let id = format!("g{:02}", waiting.len());
        waiting.push(group(&id, &ratings, rng.below(90_000)));
        players += size;
    }
    waiting
}

/// The oldest twenty players in rating order, dealt 1-2-2-1.
fn snake_draft_gap(waiting: &[Group]) -> f64 {
    let mut queue: Vec<&Group> = waiting.iter().collect();
    queue.sort_by_key(|g| (g.joined_ms(), g.id().to_string()));
    let mut ratings: Vec<i32> = queue
        .iter()
        .flat_map(|g| g.members().iter().map(|m| m.rating))
        .take(20)
        .collect();
    ratings.sort_unstable();
    let mut sums = [0; 2];
    for (at, rating) in ratings.iter().enumerate() {
        sums[usize::from(at % 4 == 1 || at % 4 == 2)] += rating;
    }
    f64::from((sums[0] - sums[1]).abs()) / 10.0
}

#[test]
fn m7_ten_against_ten_from_sixty_four_within_the_default_limit() {
    let format = even(2, 10, 10);
    for grouped in [false, true] {
        let mut rng = Rng(0x5eed_0005);
        let (mut ours, mut snake, mut steps, mut spread) = (0.0, 0.0, 0, 0);
        for _ in 0..40 {
            let waiting = big_queue(&mut rng, grouped);
            let formation = form_match(&format, &waiting, 100_000, SearchLimit::default()).unwrap();
            let Outcome::Match(found) = formation.outcome else {
                panic!("no match")
            };
            verify(&format, &waiting, &found, 100_000);
            assert!(formation.search.steps <= SearchLimit::default().steps());
            let oldest = waiting.iter().map(Group::joined_ms).min().unwrap();
            assert_eq!(found.longest_wait_ms, 100_000 - oldest);
            let (points, over) = found.balance_gap.fraction();
            let gap = points as f64 / over as f64;
            let baseline = snake_draft_gap(&waiting);
            assert!(gap <= baseline.max(1.0), "{gap} against {baseline}");
            ours += gap / 40.0;
            snake += baseline / 40.0;
            steps = steps.max(formation.search.steps);
            spread += found.rating_spread / 40;
        }
        println!(
            "groups {grouped}: mean gap {ours:.3}, snake draft {snake:.3}, \
             mean spread {spread}, most steps {steps}"
        );
        assert!(ours < 0.2 && ours * 10.0 < snake);
        // Single players also end up close together, not merely balanced.
        assert!(grouped || spread < 400);
    }
}

#[test]
fn m7_strict_limits_and_other_large_shapes() {
    let mut rng = Rng(0x5eed_0006);
    for _ in 0..10 {
        let waiting = big_queue(&mut rng, true);
        let strict = even(2, 7, 10)
            .with_balance_limit(RelaxingLimit::fixed(5))
            .with_spread_limit(RelaxingLimit::fixed(1200));
        let found = matched(&strict, &waiting, 100_000);
        verify(&strict, &waiting, &found, 100_000);
        for format in [
            even(16, 1, 4),
            even(2, 32, 32),
            even(8, 1, 1),
            even(4, 3, 5),
        ] {
            let formation = form_match(&format, &waiting, 100_000, SearchLimit::default()).unwrap();
            if let Outcome::Match(found) = formation.outcome {
                verify(&format, &waiting, &found, 100_000);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Refusals and extremes
// ---------------------------------------------------------------------------

#[test]
fn malformed_requests_are_refused_with_a_typed_error() {
    let duel = even(2, 1, 1);
    let ask = |waiting: &[Group], now| form_match(&duel, waiting, now, SearchLimit::default());
    for id in ["", "a\tb", &"x".repeat(65)] {
        assert_eq!(Group::solo(id, 0, 0), Err(FormationError::InvalidId));
        assert_eq!(
            Group::new("g", vec![Player::new(id, 0)], 0),
            Err(FormationError::InvalidId)
        );
    }
    for players in [0, 65] {
        let members = (0..players)
            .map(|i| Player::new(&format!("p{i}"), 0))
            .collect();
        assert_eq!(
            Group::new("g", members, 0),
            Err(FormationError::GroupSize { players })
        );
    }
    assert_eq!(
        Group::new("g", vec![Player::new("a", 0), Player::new("a", 0)], 0),
        Err(FormationError::DuplicatePlayer("a".into()))
    );
    assert_eq!(
        ask(&[solo("a", 0, 0), solo("a", 0, 1)], 5),
        Err(FormationError::DuplicateGroup("a".into()))
    );
    let shared = Group::new("g", vec![Player::new("a", 0)], 0).unwrap();
    assert_eq!(
        ask(&[solo("a", 0, 0), shared], 5),
        Err(FormationError::DuplicatePlayer("a".into()))
    );
    assert_eq!(
        ask(&[solo("a", 0, 6)], 5),
        Err(FormationError::JoinedInFuture("a".into()))
    );
    for steps in [0, SearchLimit::MAX + 1] {
        assert_eq!(
            SearchLimit::new(steps),
            Err(FormationError::InvalidSearchLimit)
        );
    }
    let mut crowd: Vec<Group> = (0..=MAX_GROUPS)
        .map(|i| solo(&format!("p{i}"), i as i32, 0))
        .collect();
    assert_eq!(ask(&crowd, 0), Err(FormationError::TooManyGroups));
    crowd.pop();
    assert!(matches!(ask(&crowd, 0).unwrap().outcome, Outcome::Match(_)));
}

#[test]
fn an_empty_or_short_queue_says_how_many_are_needed() {
    for waiting in 0..8 {
        let queue: Vec<Group> = (0..waiting).map(|i| solo(&format!("p{i}"), 0, 0)).collect();
        assert_eq!(
            refused(&even(2, 4, 4), &queue, 0),
            NoMatchReason::NotEnoughPlayers {
                waiting: waiting as usize,
                needed: 8
            }
        );
    }
}

#[test]
fn extreme_ratings_times_and_bonuses_do_not_overflow() {
    let steep = RelaxingLimit::new(0, u32::MAX, u32::MAX).unwrap();
    let never = RelaxingLimit::new(0, 0, u32::MAX).unwrap();
    for format in [
        even(2, 32, 32),
        even(16, 4, 4),
        even(2, 1, 1),
        even(2, 1, 32),
    ] {
        let waiting: Vec<Group> = (0..64)
            .map(|i| {
                let rating = [i32::MIN, i32::MAX, 0][i % 3];
                solo(&format!("p{i:02}"), rating, u64::MAX - 1).with_bonus(u32::MAX)
            })
            .collect();
        let found = matched(&format, &waiting, u64::MAX);
        verify(&format, &waiting, &found, u64::MAX);
        let relaxed = format
            .clone()
            .with_balance_limit(steep)
            .with_spread_limit(steep);
        let formation = form_match(&relaxed, &waiting, u64::MAX, SearchLimit::default()).unwrap();
        assert!(formation.search.steps <= formation.search.limit);
        let stuck = format.with_spread_limit(never);
        let formation = form_match(&stuck, &waiting, u64::MAX, SearchLimit::default()).unwrap();
        if let Outcome::Match(found) = formation.outcome {
            assert_eq!(found.rating_spread, 0);
        }
    }
    let far = [solo("a", i32::MIN, 0), solo("b", i32::MAX, 0)];
    let found = matched(&even(2, 1, 1), &far, u64::MAX);
    assert_eq!(found.balance_gap.fraction(), (u64::from(u32::MAX), 1));
    assert_eq!(found.rating_spread, u32::MAX);
    assert_eq!(found.longest_wait_ms, u64::MAX);
}

// ---------------------------------------------------------------------------
// Patience
// ---------------------------------------------------------------------------

/// Remove the groups of a match from the queue.
fn remove(waiting: &mut Vec<Group>, found: &FormedMatch) {
    let gone: BTreeSet<&str> = found.group_ids().collect();
    waiting.retain(|g| !gone.contains(g.id()));
}

#[test]
fn m8_two_trios_are_served_although_pairs_always_make_a_fuller_match() {
    // Five new pairs and one start each minute.
    let run = |format: &Format| -> Option<u64> {
        let mut waiting = vec![
            group("trio-a", &[1000; 3], 0),
            group("trio-b", &[1000; 3], 0),
        ];
        for minute in 0..240 {
            let now_ms = minute * 60_000;
            for i in 0..5 {
                waiting.push(group(&format!("pair-{minute}-{i}"), &[1000; 2], now_ms));
            }
            let found = matched(format, &waiting, now_ms);
            if found.group_ids().any(|id| id == "trio-a") {
                assert!(found.group_ids().any(|id| id == "trio-b"));
                assert!(found.out_of_patience);
                return Some(now_ms);
            }
            assert_eq!(found.players, 8);
            remove(&mut waiting, &found);
        }
        None
    };
    // At two minutes the trios are first in line, before all pairs.
    assert_eq!(run(&even(2, 3, 4)), Some(120_000));
    assert_eq!(run(&even(2, 3, 4).with_patience_ms(600_000)), Some(600_000));
    assert_eq!(run(&even(2, 3, 4).without_patience()), None);
}

#[test]
fn m8_a_fuller_match_with_the_patient_group_is_still_preferred() {
    let format = even(2, 1, 2).with_patience_ms(1_000);
    let waiting = [
        solo("oldest", 1000, 0),
        solo("pilot-b", 1400, 900),
        solo("pilot-c", 1000, 900),
        solo("pilot-d", 1300, 900),
    ];
    for now_ms in [999, 1_000] {
        let found = matched(&format, &waiting, now_ms);
        assert_eq!((found.players, found.out_of_patience), (4, now_ms == 1_000));
    }
}

#[test]
fn m8_patient_groups_that_cannot_be_placed_are_passed_by() {
    // The first two in line cannot play: one by size, one by rating. The third
    // can, though only in the smaller match.
    let format = even(2, 3, 4)
        .with_balance_limit(RelaxingLimit::fixed(100))
        .with_spread_limit(RelaxingLimit::fixed(400));
    let mut waiting = vec![
        group("far", &[5000; 3], 0),
        group("wide", &[100, 1000, 1000], 1),
        group("trio", &[1000; 3], 2),
        group("other", &[1000; 3], 200_000),
    ];
    for i in 0..12 {
        waiting.push(group(&format!("pair{i:02}"), &[1000; 2], 150_000 + i));
    }
    let found = matched(&format, &waiting, 200_000);
    assert_eq!(side_groups(&found), [["trio"], ["other"]]);
    // Without a partner for the trio, the pairs play.
    waiting.remove(3);
    let found = matched(&format, &waiting, 200_000);
    assert_eq!((found.players, found.out_of_patience), (8, false));
}

#[test]
fn m8_many_patient_outliers_block_nobody() {
    // No spread limit, so only the balance limit can refuse an outlier, and the
    // queue is too large for a proof.
    let mut served = 0;
    for outliers in [1, 5, 20, 60] {
        let format = even(2, 4, 5).with_balance_limit(RelaxingLimit::fixed(40));
        let mut waiting: Vec<Group> = (0..outliers)
            .map(|i| solo(&format!("far{i:02}"), 9_000 << (i % 12), i as u64))
            .collect();
        waiting.push(group("patient", &[1000; 4], 1_000));
        for i in 0..40 {
            let rating = 900 + 7 * i % 200;
            waiting.push(solo(&format!("p{i:02}"), rating, 150_000 + i as u64));
        }
        let formation = form_match(&format, &waiting, 200_000, SearchLimit::default()).unwrap();
        let Outcome::Match(found) = formation.outcome else {
            panic!("{outliers} outliers block everyone")
        };
        verify(&format, &waiting, &found, 200_000);
        println!(
            "{outliers} outliers: longest wait served {} ms, {} steps",
            found.longest_wait_ms, formation.search.steps
        );
        served += usize::from(found.longest_wait_ms >= 199_000);
    }
    assert_eq!(served, 4);
}

#[test]
fn m8_a_bounded_search_works_for_the_patient_group_first() {
    let mut rng = Rng(0x5eed_0007);
    let mut bounded = 0;
    for _ in 0..30 {
        // A patient group of five fits ten against ten in many ways.
        let mut waiting = big_queue(&mut rng, true);
        for group in &mut waiting {
            *group = Group::new(
                group.id(),
                group.members().to_vec(),
                group.joined_ms() + 60_000,
            )
            .unwrap();
        }
        waiting.push(group("patient", &[1500, 900, 1700, 1300, 1450], 0));
        let format = even(2, 7, 10).with_balance_limit(RelaxingLimit::fixed(10));
        let formation = form_match(&format, &waiting, 150_000, SearchLimit::default()).unwrap();
        bounded += usize::from(formation.search.method == SearchMethod::Bounded);
        let Outcome::Match(found) = formation.outcome else {
            panic!("no match")
        };
        assert!(found.group_ids().any(|id| id == "patient"));
        verify(&format, &waiting, &found, 150_000);
    }
    assert!(bounded > 20);
}

/// Longest wait, of groups served or still waiting, and matches started, when
/// one match may start every half minute.
fn arrivals(format: &Format, seed: u64, ratings: u64, load: u64) -> (u64, usize) {
    let mut rng = Rng(seed);
    let mut waiting: Vec<Group> = Vec::new();
    let (mut longest, mut starts, mut expected, mut arrived) = (0, 0, 0, 0);
    for tick in 1..=960 {
        let now_ms = tick * 30_000;
        expected += load;
        while arrived < expected {
            let size = [1, 2, 2, 2, 2, 3][rng.below(6) as usize];
            let base = 1000 + rng.below(ratings) as i32;
            let id = format!("g{tick}-{arrived}");
            waiting.push(group(&id, &vec![base; size], now_ms - rng.below(30_000)));
            arrived += 10 * size as u64;
        }
        let formation = form_match(format, &waiting, now_ms, SearchLimit::default()).unwrap();
        if let Outcome::Match(found) = formation.outcome {
            longest = longest.max(found.longest_wait_ms);
            starts += 1;
            remove(&mut waiting, &found);
        }
    }
    let left = waiting.iter().map(|g| 960 * 30_000 - g.joined_ms()).max();
    (longest.max(left.unwrap_or(0)), starts)
}

#[test]
fn m8_the_longest_wait_stays_bounded_over_eight_hours_of_arrivals() {
    // Eight players at most each half minute; `load` is tenths of a player.
    let limit = RelaxingLimit::new(50, 5, 1_000).unwrap();
    for (name, format, ratings) in [
        ("no limits", even(2, 3, 4), 1),
        (
            "relaxing limits",
            even(2, 3, 4).with_balance_limit(limit),
            600,
        ),
    ] {
        for load in [50, 70] {
            let (mut with, mut without, mut starts) = (0, 0, 0);
            for seed in 1..=3 {
                let patient = arrivals(&format, seed, ratings, load);
                let impatient = arrivals(&format.clone().without_patience(), seed, ratings, load);
                with = with.max(patient.0);
                without = without.max(impatient.0);
                starts += patient.1;
            }
            println!(
                "{name}, {load} tenths: longest wait {} s with patience, {} s without, \
                 {starts} starts",
                with / 1000,
                without / 1000
            );
            assert!(with <= 600_000, "{name}: waited {with} ms");
        }
    }
}
