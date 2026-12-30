//! Requirements F1 and F2: a format is data, checked once when it is created.
use match_engine::format::{DEFAULT_PATIENCE_MS, Format, FormatError, RelaxingLimit, SideSize};

fn sides(ranges: &[(usize, usize)]) -> Vec<SideSize> {
    ranges
        .iter()
        .map(|&(min, max)| SideSize::between(min, max))
        .collect()
}

#[test]
fn f1_every_example_in_the_requirements_is_accepted() {
    for (name, ranges, difference, smallest, largest) in [
        ("duel", vec![(1, 1); 2], 0, 2, 2),
        ("team-match", vec![(4, 4); 2], 0, 8, 8),
        ("hockey", vec![(4, 6); 2], 0, 8, 12),
        ("ball-game", vec![(7, 10); 2], 0, 14, 20),
        ("free-for-all", vec![(1, 1); 8], 0, 8, 8),
        ("uneven-event", vec![(1, 1), (3, 5)], 4, 4, 6),
    ] {
        let format = Format::new(name, &sides(&ranges), difference).unwrap();
        assert_eq!(format.name(), name);
        assert_eq!(format.sides(), sides(&ranges));
        assert_eq!(format.max_size_difference(), difference);
        assert_eq!(
            (format.smallest_match(), format.largest_match()),
            (smallest, largest),
            "{name}"
        );
    }
}

#[test]
fn f1_bounds_are_accepted_and_one_past_them_is_refused() {
    assert!(Format::new("two", &sides(&[(1, 32), (1, 32)]), 0).is_ok());
    assert!(Format::new("sixteen", &sides(&[(1, 4); 16]), 0).is_ok());
    for count in [0, 1, 17] {
        assert_eq!(
            Format::new("sides", &sides(&vec![(1, 1); count]), 0),
            Err(FormatError::SideCount { sides: count })
        );
        assert_eq!(
            Format::equal_sides("sides", count, 1, 1),
            Err(FormatError::SideCount { sides: count })
        );
    }
    assert_eq!(
        Format::equal_sides("huge", usize::MAX, 1, 1),
        Err(FormatError::SideCount { sides: usize::MAX })
    );
    for bad in [(0, 0), (0, 1), (2, 1), (1, 33), (1, usize::MAX)] {
        assert_eq!(
            Format::new("size", &sides(&[(1, 1), bad]), 64),
            Err(FormatError::SideSize { side: 1 })
        );
    }
    assert_eq!(
        Format::new("full", &sides(&[(1, 32), (1, 32), (1, 1)]), 0),
        Err(FormatError::TooManyPlayers { players: 65 })
    );
}

#[test]
fn f1_names_follow_the_id_rules() {
    let duel = sides(&[(1, 1), (1, 1)]);
    assert!(Format::new(&"x".repeat(64), &duel, 0).is_ok());
    for name in [String::new(), "x".repeat(65), "a\nb".into()] {
        assert_eq!(Format::new(&name, &duel, 0), Err(FormatError::InvalidName));
    }
}

#[test]
fn f2_rules_that_can_never_be_met_are_refused() {
    let uneven = sides(&[(1, 1), (3, 5)]);
    for difference in [0, 1] {
        assert_eq!(
            Format::new("uneven", &uneven, difference),
            Err(FormatError::ImpossibleSizes {
                smallest_possible_difference: 2
            })
        );
    }
    assert!(Format::new("uneven", &uneven, 2).is_ok());
    // Every pair of neighbors is compatible, the outer two are not.
    assert!(Format::new("three", &sides(&[(1, 2), (2, 3), (3, 4)]), 0).is_err());
    assert!(Format::new("three", &sides(&[(1, 2), (2, 3), (3, 4)]), 1).is_ok());
}

#[test]
fn f2_reachable_sizes_respect_the_difference() {
    // The larger side can never hold five, because the other holds one.
    let format = Format::new("uneven", &sides(&[(1, 1), (3, 5)]), 2).unwrap();
    assert_eq!((format.smallest_match(), format.largest_match()), (4, 4));
    assert_eq!(format.largest_group(), 3);
    // The smaller side can never start with one, because the other needs three.
    let format = Format::new("raised", &sides(&[(1, 4), (3, 4)]), 1).unwrap();
    assert_eq!((format.smallest_match(), format.largest_match()), (5, 8));
    let free = Format::new("free", &sides(&[(1, 4), (3, 4)]), usize::MAX).unwrap();
    assert_eq!((free.smallest_match(), free.largest_match()), (4, 8));
}

#[test]
fn m2_limits_start_strict_relax_and_stop_at_the_ceiling() {
    let limit = RelaxingLimit::new(50, 3, 100).unwrap();
    for (waited, points) in [
        (0, 50),
        (333, 50),
        (334, 51),
        (1_000, 53),
        (16_666, 99),
        (16_667, 100),
        (u64::MAX, 100),
    ] {
        assert_eq!(limit.after(waited), points, "after {waited} ms");
    }
    assert_eq!(RelaxingLimit::new(5, 0, 90).unwrap().after(u64::MAX), 5);
    assert_eq!(RelaxingLimit::fixed(7).after(u64::MAX), 7);
    let extreme = RelaxingLimit::new(0, u32::MAX, u32::MAX).unwrap();
    assert_eq!(extreme.after(u64::MAX), u32::MAX);
    assert_eq!(
        RelaxingLimit::new(2, 1, 1),
        Err(FormatError::CeilingBelowStart)
    );
}

#[test]
fn m8_patience_has_a_default_and_is_turned_off_only_on_purpose() {
    let duel = Format::equal_sides("duel", 2, 1, 1).unwrap();
    assert_eq!(duel.patience_ms(), Some(DEFAULT_PATIENCE_MS));
    assert_eq!(duel.clone().with_patience_ms(0).patience_ms(), Some(0));
    assert_eq!(duel.without_patience().patience_ms(), None);
}
