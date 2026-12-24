use super::*;

fn ctx(table: &SpawnTable) -> SpawnCtx<'_> {
    SpawnCtx {
        table,
        rnd: 0.3,
        closest: None,
        gravity: 20.0,
    }
}

fn place(f: &Formation, index: usize, count: usize) -> Vec3 {
    let table = SpawnTable::new(SPAWN_TABLE_SEED);
    let mut fresh = SpawnRng::new(7);
    f.placement(
        &ctx(&table),
        &mut fresh,
        Placement::at(Vec3::ZERO),
        index,
        count,
    )
    .position
}

fn plain(shape: Shape) -> Formation {
    Formation {
        shape,
        reverse: false,
        turned: false,
        permute: false,
        random: false,
    }
}

fn close(a: Vec3, x: f32, y: f32, z: f32) {
    assert!(
        (a - Vec3::new(x, y, z)).length() < 0.01,
        "{a:?} is not ({x}, {y}, {z})"
    );
}

#[test]
fn a_line_spreads_from_the_left_end_to_the_right_end() {
    // Test vector 1: L = 10, count 5.
    let line = plain(Shape::Line { length: 10.0 });
    for (i, x) in [-5.0, -2.5, 0.0, 2.5, 5.0].into_iter().enumerate() {
        close(place(&line, i, 5), x, 0.0, 0.0);
    }
    close(place(&line, 0, 1), 0.0, 0.0, 0.0);
    // The index wraps at the count, and a reversed line runs the other way.
    close(place(&line, 5, 5), -5.0, 0.0, 0.0);
    let reversed = Formation {
        reverse: true,
        ..line
    };
    close(place(&reversed, 0, 5), 5.0, 0.0, 0.0);
}

#[test]
fn a_v_opens_forwards_from_its_apex() {
    // Test vector 2: L = 10, A = 90, count 5.
    let v = plain(Shape::V {
        length: 10.0,
        angle: 90.0,
    });
    let h = 7.071;
    let pts = [
        (-h, -h),
        (-3.536, -3.536),
        (0.0, 0.0),
        (3.536, -3.536),
        (h, -h),
    ];
    for (i, (x, z)) in pts.into_iter().enumerate() {
        close(place(&v, i, 5), x, 0.0, z);
    }
}

#[test]
fn a_pie_slice_with_a_fixed_radius_spreads_over_the_angle() {
    // Test vector 3: r1 = r2 = 2, W = 120, count 3.
    let pie = plain(Shape::PieSlice {
        inner: 2.0,
        outer: 2.0,
        width: 120.0,
    });
    close(place(&pie, 0, 3), -1.732, 0.0, -1.0);
    close(place(&pie, 1, 3), 0.0, 0.0, -2.0);
    close(place(&pie, 2, 3), 1.732, 0.0, -1.0);
}

#[test]
fn a_rectangle_walks_its_perimeter_from_the_middle_of_the_rear_edge() {
    // Test vector 4: A = 4 x 2, B equal (no ring), count 8.
    let rect = plain(Shape::Rect {
        width_a: 4.0,
        width_b: 4.0,
        depth_a: 2.0,
        depth_b: 2.0,
    });
    let expected = [
        (0.0, 1.0),
        (-2.0, 1.0),
        (-2.0, 0.0),
        (-2.0, -1.0),
        (0.0, -1.0),
        (2.0, -1.0),
        (2.0, 0.0),
        (2.0, 1.0),
    ];
    for (i, (x, z)) in expected.into_iter().enumerate() {
        close(place(&rect, i, 8), x, 0.0, z);
    }
}

#[test]
fn a_formation_turns_with_the_base_and_keeps_its_orientation() {
    let table = SpawnTable::new(SPAWN_TABLE_SEED);
    let base = Placement {
        // Facing +x: forward (-z) becomes +x, so local x (right) becomes +z.
        rotation: Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2),
        position: Vec3::new(10.0, 1.0, 0.0),
    };
    let line = plain(Shape::Line { length: 10.0 });
    let mut fresh = SpawnRng::new(1);
    let p = line.placement(&ctx(&table), &mut fresh, base, 4, 5);
    close(p.position, 10.0, 1.0, 5.0);
    assert_eq!(p.rotation, base.rotation);
}

#[test]
fn the_perturbed_order_is_a_permutation_that_depends_on_the_seed_and_the_count_only() {
    let table = SpawnTable::new(SPAWN_TABLE_SEED);
    for n in [1usize, 2, 6, 17] {
        let mut seen: Vec<usize> = (0..n).map(|i| table.perturbed_index(0.42, i, n)).collect();
        let again: Vec<usize> = (0..n).map(|i| table.perturbed_index(0.42, i, n)).collect();
        assert_eq!(seen, again, "no state: every call recomputes it");
        seen.sort_unstable();
        assert_eq!(seen, (0..n).collect::<Vec<_>>(), "a permutation of 0..{n}");
    }
    let a: Vec<usize> = (0..8).map(|i| table.perturbed_index(0.1, i, 8)).collect();
    let b: Vec<usize> = (0..8).map(|i| table.perturbed_index(0.9, i, 8)).collect();
    assert_ne!(a, b, "another seed shuffles another way");
}

#[test]
fn the_table_is_the_same_on_every_run() {
    let a = SpawnTable::new(SPAWN_TABLE_SEED);
    let b = SpawnTable::new(SPAWN_TABLE_SEED);
    assert_eq!(a, b);
    assert!(a.entry(5).iter().all(|v| (0.0..1.0).contains(v)));
    assert_eq!(a.entry(1024 + 5), a.entry(5), "the index wraps");
}

fn marker(x: f32) -> Placement {
    Placement::at(Vec3::new(x, 0.0, 0.0))
}

#[test]
fn markers_are_picked_by_their_weights_and_only_count_slots_are_reachable() {
    // Test vector 6: weights 1 and 2, count 6: items 0, 1, 1, 0, 1, 1.
    let list = MarkerList {
        items: vec![(marker(0.0), 1), (marker(1.0), 2)],
        follow: Vec::new(),
        own: Vec::new(),
        randomise: false,
        closest_to_player: false,
    };
    let table = SpawnTable::new(1);
    let picks: Vec<usize> = (0..6)
        .map(|i| list.pick(&table, 0.5, i, 6).unwrap())
        .collect();
    assert_eq!(picks, [0, 1, 1, 0, 1, 1]);
    // With count 1 only the first slot is reachable.
    assert_eq!(list.pick(&table, 0.5, 3, 1), Some(0));
    let empty = MarkerList {
        items: vec![],
        follow: Vec::new(),
        own: Vec::new(),
        randomise: false,
        closest_to_player: false,
    };
    assert_eq!(empty.pick(&table, 0.5, 0, 3), None);
}

#[test]
fn a_markers_formation_with_no_marker_leaves_the_base_alone() {
    let table = SpawnTable::new(1);
    let f = plain(Shape::Markers(MarkerList {
        items: vec![],
        follow: Vec::new(),
        own: Vec::new(),
        randomise: false,
        closest_to_player: false,
    }));
    let base = Placement::at(Vec3::new(3.0, 4.0, 5.0));
    let mut fresh = SpawnRng::new(1);
    let p = f.placement(&ctx(&table), &mut fresh, base, 2, 5);
    assert_eq!(p, base);
}

#[test]
fn a_closest_to_player_list_always_gives_the_marker_nearest_the_player() {
    let table = SpawnTable::new(1);
    let list = MarkerList {
        items: vec![(marker(0.0), 1), (marker(10.0), 1), (marker(20.0), 1)],
        follow: Vec::new(),
        own: Vec::new(),
        randomise: false,
        closest_to_player: true,
    };
    for i in 0..5 {
        let p = list
            .placement(&table, 0.5, i, 5, Some(Vec3::new(11.0, 0.0, 0.0)))
            .unwrap();
        assert_eq!(p.position.x, 10.0);
    }
}

#[test]
fn weighted_templates_repeat_their_cycle_and_the_count_limits_the_reach() {
    // Test vector 5: weights (2, 1), count 6: A, A, B, A, A, B; count 2: A, A.
    let table = SpawnTable::new(1);
    let a: Vec<usize> = (0..6)
        .map(|i| choose_template(&table, &[2, 1], false, 0.5, i, 6).unwrap())
        .collect();
    assert_eq!(a, [0, 0, 1, 0, 0, 1]);
    let b: Vec<usize> = (0..2)
        .map(|i| choose_template(&table, &[2, 1], false, 0.5, i, 2).unwrap())
        .collect();
    assert_eq!(b, [0, 0], "B is never reached");
    assert_eq!(choose_template(&table, &[], false, 0.5, 0, 3), None);
    // Randomised, the cycle is a permutation of the same slots.
    let mut r: Vec<usize> = (0..3)
        .map(|i| choose_template(&table, &[2, 1], true, 0.5, i, 6).unwrap())
        .collect();
    r.sort_unstable();
    assert_eq!(r, [0, 0, 1]);
}

#[test]
fn the_cone_launcher_with_pitch_90_throws_straight_up_at_a_speed_in_range() {
    let table = SpawnTable::new(SPAWN_TABLE_SEED);
    let cone = Launcher::Cone {
        min_pitch: 90.0,
        max_pitch: 90.0,
        angle_h: 0.0,
        min_velocity: 10.0,
        max_velocity: 15.0,
    };
    let origin = Placement::at(Vec3::ZERO);
    for index in 0..10 {
        let v = cone.velocity(&ctx(&table), origin, 0.7, index, 10);
        assert!(v.x.abs() < 1e-3 && v.z.abs() < 1e-3, "{v:?}");
        assert!((10.0..=15.0).contains(&v.y), "{v:?}");
    }
    // A cone with a heading spread and a level pitch goes forwards (-z) turned by the origin.
    let flat = Launcher::Cone {
        min_pitch: 0.0,
        max_pitch: 0.0,
        angle_h: 0.0,
        min_velocity: 5.0,
        max_velocity: 5.0,
    };
    let turned = Placement {
        rotation: Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
        position: Vec3::ZERO,
    };
    let v = flat.velocity(&ctx(&table), turned, 0.7, 0, 1);
    close(v, -5.0, 0.0, 0.0);
}

#[test]
fn a_markers_launcher_throws_to_the_marker_and_lands_on_it() {
    let table = SpawnTable::new(1);
    let launcher = Launcher::Markers {
        power: 1.0,
        list: MarkerList {
            items: vec![(Placement::at(Vec3::new(0.0, 0.0, -20.0)), 1)],
            follow: Vec::new(),
            own: Vec::new(),
            randomise: false,
            closest_to_player: false,
        },
    };
    let pitch = std::f32::consts::FRAC_PI_4;
    let v = launcher.velocity(&ctx(&table), Placement::at(Vec3::ZERO), pitch, 0, 1);
    // Flight time to cover 20 m at the horizontal speed, then the height must be back at 0.
    let t = 20.0 / -v.z;
    let height = v.y * t - 0.5 * 20.0 * t * t;
    assert!(height.abs() < 0.01, "lands at height {height}");
    // No marker, or a target no throw reaches: zero.
    let none = Launcher::Markers {
        power: 1.0,
        list: MarkerList {
            items: vec![],
            follow: Vec::new(),
            own: Vec::new(),
            randomise: false,
            closest_to_player: false,
        },
    };
    assert_eq!(
        none.velocity(&ctx(&table), Placement::at(Vec3::ZERO), pitch, 0, 1),
        Vec3::ZERO
    );
    assert_eq!(
        throw_to(Vec3::ZERO, Vec3::new(0.0, 500.0, -1.0), pitch, 20.0),
        Vec3::ZERO
    );
}

#[test]
fn upright_keeps_the_heading_and_drops_pitch_and_roll() {
    // A heading of 90 degrees with a pitch and a roll on top.
    let heading = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    let tilted = heading * Quat::from_rotation_x(0.4) * Quat::from_rotation_z(0.3);
    let up = upright(tilted);
    let f = up * Vec3::NEG_Z;
    close(f, -1.0, 0.0, 0.0);
    assert!((up * Vec3::Y - Vec3::Y).length() < 1e-5);
    // Straight up has no heading.
    assert_eq!(
        upright(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)),
        Quat::IDENTITY
    );
}

#[test]
fn a_marker_that_follows_a_mover_is_read_where_the_mover_has_taken_it() {
    // T09-691: the second marker hangs under a mover; `moved` puts it where the entity is now and
    // leaves the first alone; a list with no follower has nothing to move.
    let mover_child = EntityId::new(7, 0);
    let list = MarkerList {
        items: vec![(marker(0.0), 1), (marker(10.0), 1)],
        follow: vec![None, Some(mover_child)],
        own: Vec::new(),
        randomise: false,
        closest_to_player: false,
    };
    let now = |e: EntityId| (e == mover_child).then(|| marker(40.0));
    let moved = list.moved(&now).expect("one marker follows");
    assert_eq!(moved.items[0].0, marker(0.0));
    assert_eq!(moved.items[1].0, marker(40.0));
    let still = MarkerList {
        follow: vec![None, None],
        own: Vec::new(),
        ..list.clone()
    };
    assert!(still.moved(&now).is_none());
    assert!(MarkerList::default().moved(&now).is_none());
    // A formation and a launcher carry it to the spawnee's placement.
    let formation = plain(Shape::Markers(list.clone()));
    let Shape::Markers(m) = formation.moved(&now).unwrap().shape else {
        panic!("markers");
    };
    assert_eq!(m.items[1].0, marker(40.0));
    assert!(plain(Shape::Line { length: 1.0 }).moved(&now).is_none());
    let launcher = Launcher::Markers { power: 1.0, list };
    assert!(launcher.moved(&now).is_some());
}

#[test]
fn spawnees_that_picked_a_marker_with_its_own_formation_are_spread_by_it() {
    // T09-114, test vector 6: weights 1 and 2, count 6: indices 1, 2, 4, 5 pick the second marker,
    // which has a line formation of length 6 (group 4, ranks 0..3); the first marker has none.
    let list = MarkerList {
        items: vec![(marker(0.0), 1), (marker(100.0), 2)],
        follow: Vec::new(),
        own: vec![None, Some(Box::new(plain(Shape::Line { length: 6.0 })))],
        randomise: false,
        closest_to_player: false,
    };
    let table = SpawnTable::new(1);
    let ctx = ctx(&table);
    let mut fresh = SpawnRng::new(1);
    let xs: Vec<f32> = (0..6)
        .map(|i| list.spread(&ctx, &mut fresh, i, 6).unwrap().position.x)
        .collect();
    let third = 6.0 / 3.0;
    let want = [0.0, 97.0, 97.0 + third, 0.0, 97.0 + 2.0 * third, 103.0];
    for (got, want) in xs.iter().zip(want) {
        assert!((got - want).abs() < 1e-3, "{xs:?}");
    }
    // Through the formation: the spawnee's index runs the same way.
    let f = plain(Shape::Markers(list));
    let at = f.placement(&ctx, &mut fresh, Placement::at(Vec3::ZERO), 5, 6);
    assert!((at.position.x - 103.0).abs() < 1e-3);
}

/// T09-805: `CFormation.3` turns the spawnee round and leaves it where it was.
#[test]
fn a_turned_formation_faces_its_spawnee_the_other_way_in_the_same_place() {
    let pie = plain(Shape::PieSlice {
        inner: 2.0,
        outer: 4.0,
        width: 90.0,
    });
    let turned = Formation {
        turned: true,
        ..pie.clone()
    };
    let table = SpawnTable::new(SPAWN_TABLE_SEED);
    let ctx = ctx(&table);
    let base = Placement {
        rotation: Quat::from_rotation_y(0.5),
        position: Vec3::new(1.0, 0.0, 2.0),
    };
    let of = |f: &Formation| f.placement(&ctx, &mut SpawnRng::new(1), base, 1, 3);
    let (a, b) = (of(&pie), of(&turned));
    assert_eq!(a.position, b.position);
    assert_eq!(a.rotation, base.rotation);
    let ahead = a.rotation * Vec3::NEG_Z;
    assert!((b.rotation * Vec3::NEG_Z + ahead).length() < 1e-5);
}

/// T09-817: the places of each shape, by the enemy's size class.
#[test]
fn a_formation_has_as_many_places_as_enemies_of_the_size_fit() {
    let line = Shape::Line { length: 12.0 };
    // 1 m, 3 m, 5 m, 10 m, 20 m and 50 m apart; the fraction is cut off and one gap is the least.
    assert_eq!(
        [0, 1, 2, 3, 4, 5].map(|size| line.places(size)),
        [13, 5, 3, 2, 2, 2]
    );
    assert_eq!(line.places(9), 2, "another value: 10 m");
    assert_eq!(Shape::Line { length: 500.0 }.places(0), 101);
    let v = Shape::V {
        length: 12.0,
        angle: 90.0,
    };
    assert_eq!(v.places(2), 5);
    let rect = Shape::Rect {
        width_a: 99.0,
        width_b: 20.0,
        depth_a: 99.0,
        depth_b: 9.0,
    };
    assert_eq!(
        rect.places(2),
        10,
        "the second rectangle's sides: 2 (4 + 1)"
    );
    let pie = Shape::PieSlice {
        inner: 10.0,
        outer: 20.0,
        width: 90.0,
    };
    // Two 5 m steps of depth times 90 / 20 = 9, and one place more.
    assert_eq!(pie.places(2), 10);
}
