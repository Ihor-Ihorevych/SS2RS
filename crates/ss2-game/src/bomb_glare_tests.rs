use super::*;

#[test]
fn the_retail_glare_is_white_for_a_while_then_clears() {
    let glare = SeriousBombGlare::retail();
    assert_eq!(glare.color_at(0.0), Some([1.0; 4]));
    assert_eq!(glare.color_at(0.3), Some([1.0; 4]));
    // Half way between the second key (0.397 s) and the end: half transparent.
    let mid = glare.color_at(0.6985).expect("still on");
    assert!((mid[3] - 0.5).abs() < 0.01, "{mid:?}");
    assert_eq!(&mid[..3], &[1.0, 1.0, 1.0]);
    let late = glare.color_at(0.99).expect("still on");
    assert!(late[3] < 0.05, "{late:?}");
}

#[test]
fn the_glare_is_off_before_and_after_its_period() {
    let glare = SeriousBombGlare::retail();
    assert_eq!(glare.color_at(-0.1), None);
    assert_eq!(glare.color_at(1.0), None);
    assert_eq!(glare.color_at(5.0), None);
    let none = SeriousBombGlare {
        period: 0.0,
        ..SeriousBombGlare::retail()
    };
    assert_eq!(none.color_at(0.0), None);
}

#[test]
fn the_retail_file_agrees_with_the_fallback() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let read = SeriousBombGlare::read(&vfs).expect("the glare is in the file");
    let retail = SeriousBombGlare::retail();
    assert_eq!(read.period, retail.period);
    assert_eq!(read.keys.len(), retail.keys.len());
    for (a, b) in read.keys.iter().zip(&retail.keys) {
        assert!((a.0 - b.0).abs() < 1e-5 && a.1 == b.1, "{a:?} {b:?}");
    }
}
