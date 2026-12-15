use super::*;

const DT: f32 = 0.05;

fn level() -> MusicLevelData {
    MusicLevelData {
        tracks: [
            (Some("relax.ogg".into()), 1.0),
            (Some("tense.ogg".into()), 0.5),
            (Some("fight.ogg".into()), 1.0),
            (Some("war.ogg".into()), 1.0),
        ],
        ..MusicLevelData::default()
    }
}

fn booted() -> WorldMusic {
    let mut m = WorldMusic::new(&level());
    m.boot();
    m
}

/// Step for `seconds` with `foe` and return the music.
fn run(m: &mut WorldMusic, seconds: f32, foe: bool) {
    let steps = (seconds / DT).round() as usize;
    for _ in 0..steps {
        m.step(DT, foe);
    }
}

fn gain(m: &WorldMusic, kind: MusicType) -> f32 {
    m.view().slots[kind.index()].gain
}

#[test]
fn the_chapter_starts_with_the_relaxing_track_fading_in_over_two_seconds() {
    let mut m = booted();
    assert_eq!(m.current(), Some(MusicType::Relaxing));
    let v = m.view();
    assert_eq!(v.slots[0].sound.as_deref(), Some("relax.ogg"));
    assert_eq!(v.slots[0].generation, 1);
    assert!(v.slots[0].looped && !v.slots[0].paused);
    assert_eq!(v.slots[0].gain, 0.0);
    run(&mut m, 1.0, false);
    assert!((gain(&m, MusicType::Relaxing) - 0.5).abs() < 0.03);
    run(&mut m, 1.5, false);
    assert!((gain(&m, MusicType::Relaxing) - 1.0).abs() < 1e-4);
    // Nothing else started.
    assert!(m.view().slots[1..].iter().all(|s| s.sound.is_none()));
}

#[test]
fn a_fight_crossfades_over_the_new_slots_fade_time_and_leaves_the_old_one_paused() {
    let mut m = booted();
    run(&mut m, 3.0, false);
    m.step(DT, true);
    assert_eq!(m.current(), Some(MusicType::Fight));
    let v = m.view();
    assert_eq!(v.slots[2].sound.as_deref(), Some("fight.ogg"));
    assert_eq!(v.slots[2].generation, 1);
    // Half a second in (fight fades in 1 s): fight is at about a half, relaxing at about a half.
    run(&mut m, 0.5, true);
    assert!(
        (gain(&m, MusicType::Fight) - 0.5).abs() < 0.08,
        "{}",
        gain(&m, MusicType::Fight)
    );
    assert!((gain(&m, MusicType::Relaxing) - 0.5).abs() < 0.08);
    // The sum of the two linear fades is constant (both start at their own volume).
    run(&mut m, 1.0, true);
    assert!((gain(&m, MusicType::Fight) - 1.0).abs() < 1e-4);
    let v = m.view();
    assert!(
        v.slots[0].paused,
        "a finished fade pauses what is left behind"
    );
    assert_eq!(v.slots[0].generation, 1, "pausing is not a restart");
    assert!(!v.slots[2].paused);
}

#[test]
fn the_fight_ends_three_seconds_after_the_last_foe_and_the_relaxing_track_resumes() {
    let mut m = booted();
    run(&mut m, 3.0, false);
    run(&mut m, 2.0, true);
    assert_eq!(m.current(), Some(MusicType::Fight));
    // 2.5 s without a foe: still fighting.
    run(&mut m, 2.5, false);
    assert_eq!(m.current(), Some(MusicType::Fight));
    // A foe again resets the wait.
    run(&mut m, 0.5, true);
    run(&mut m, 2.5, false);
    assert_eq!(m.current(), Some(MusicType::Fight));
    let mut waited = 0.0;
    while m.current() != Some(MusicType::Relaxing) {
        m.step(DT, false);
        waited += DT;
        assert!(waited < 1.5, "it relaxes about a second after the three");
    }
    let v = m.view();
    assert_eq!(v.slots[0].generation, 1, "it resumes: no new start");
    assert!(!v.slots[0].paused);
    // It comes back from silence over its two seconds.
    run(&mut m, 1.0, false);
    assert!((gain(&m, MusicType::Relaxing) - 0.5).abs() < 0.08);
    assert!(m.view().slots[2].gain > 0.0 || m.view().slots[2].paused);
}

#[test]
fn a_track_that_returns_while_still_fading_out_starts_again_from_the_beginning() {
    let mut m = booted();
    run(&mut m, 3.0, false);
    run(&mut m, 0.3, true);
    assert_eq!(m.current(), Some(MusicType::Fight));
    // Force relaxing back in the middle of the fade: relaxing is still playing, not paused.
    m.force_music("Relaxing", &ForceSound::Absent);
    assert_eq!(m.view().slots[0].generation, 2);
    assert!(
        m.view().slots[0].gain > 0.5,
        "its volume carries on from where the fade had it"
    );
}

#[test]
fn event_and_continuous_are_not_left_by_a_fight_and_war_is_held_for_its_minimum() {
    let mut m = booted();
    run(&mut m, 3.0, false);
    m.force_music("Continuous", &ForceSound::Given(Some("boss.ogg".into())));
    assert_eq!(m.current(), Some(MusicType::Continuous));
    run(&mut m, 5.0, true);
    run(&mut m, 5.0, false);
    assert_eq!(m.current(), Some(MusicType::Continuous));
    // A script can leave it.
    m.force_music("Relaxing", &ForceSound::Absent);
    assert_eq!(m.current(), Some(MusicType::Relaxing));

    let mut m = booted();
    m.force_music("War", &ForceSound::Absent);
    assert_eq!(m.current(), Some(MusicType::War));
    // No foe at all: it stays for 20 s (not 3), then relaxes.
    run(&mut m, 19.0, false);
    assert_eq!(m.current(), Some(MusicType::War));
    run(&mut m, 2.0, false);
    assert_eq!(m.current(), Some(MusicType::Relaxing));
    // With a foe the war track is not replaced by the fight track.
    let mut m = booted();
    m.force_music("War", &ForceSound::Absent);
    run(&mut m, 2.0, true);
    assert_eq!(m.current(), Some(MusicType::War));
}

#[test]
fn tense_is_replaced_by_a_fight() {
    let mut m = booted();
    m.force_music("Tense", &ForceSound::Absent);
    assert_eq!(m.current(), Some(MusicType::Tense));
    // Its own volume (0.5) scales the channel.
    run(&mut m, 2.0, false);
    assert!((gain(&m, MusicType::Tense) - 0.5).abs() < 1e-4);
    m.step(DT, true);
    assert_eq!(m.current(), Some(MusicType::Fight));
}

#[test]
fn an_event_plays_once_and_then_the_music_relaxes() {
    let mut m = booted();
    run(&mut m, 3.0, false);
    m.force_music("Event", &ForceSound::Given(Some("jingle.ogg".into())));
    let v = m.view();
    assert_eq!(v.slots[4].sound.as_deref(), Some("jingle.ogg"));
    assert!(!v.slots[4].looped);
    run(&mut m, 2.0, false);
    assert_eq!(m.current(), Some(MusicType::Event));
    // A fight does not interrupt it.
    run(&mut m, 1.0, true);
    assert_eq!(m.current(), Some(MusicType::Event));
    m.track_finished(MusicType::Event);
    // The end of the event is a forced change, so the fight cannot hold it; with the fight still on, the same step goes on to the fight.
    m.step(DT, true);
    assert_eq!(m.current(), Some(MusicType::Fight));
    assert_eq!(
        m.view().slots[0].generation,
        1,
        "relaxing was started once, at the start of the chapter"
    );
    // The event can be played again: its finished track is not "paused", it starts afresh.
    run(&mut m, 2.0, true);
    m.force_music("Event", &ForceSound::Given(Some("jingle.ogg".into())));
    assert_eq!(m.view().slots[4].generation, 2);
    // Without a fight the end of an event goes back to the relaxing track.
    m.track_finished(MusicType::Event);
    m.step(DT, false);
    assert_eq!(m.current(), Some(MusicType::Relaxing));
}

#[test]
fn a_music_with_no_track_in_its_slot_plays_nothing_and_still_counts_as_the_current_one() {
    let mut m = WorldMusic::new(&MusicLevelData {
        tracks: [
            (None, 1.0),
            (None, 1.0),
            (Some("fight.ogg".into()), 1.0),
            (None, 1.0),
        ],
        ..MusicLevelData::default()
    });
    m.boot();
    assert_eq!(m.current(), Some(MusicType::Relaxing));
    assert!(m.view().slots.iter().all(|s| s.sound.is_none()));
    run(&mut m, 1.0, true);
    assert_eq!(m.view().slots[2].sound.as_deref(), Some("fight.ogg"));
    run(&mut m, 5.0, false);
    assert_eq!(m.current(), Some(MusicType::Relaxing));
}

#[test]
fn the_scripts_commands() {
    let mut m = booted();
    run(&mut m, 3.0, false);
    // SetMusic changes what the slot will start with, not what plays.
    m.set_music("Relaxing", Some("other.ogg"));
    assert_eq!(m.view().slots[0].sound.as_deref(), Some("relax.ogg"));
    assert_eq!(m.slot_sound(MusicType::Relaxing), Some("other.ogg"));
    // A null sound changes nothing.
    m.set_music("Relaxing", None);
    assert_eq!(m.slot_sound(MusicType::Relaxing), Some("other.ogg"));
    // ForceMusic with a null sound does nothing at all.
    m.force_music("Fight", &ForceSound::Given(None));
    assert_eq!(m.current(), Some(MusicType::Relaxing));
    // An unknown type does nothing (the original warns).
    m.force_music("Loud", &ForceSound::Absent);
    m.set_music("loud", Some("x.ogg"));
    m.set_music_volume("Loud", 3.0);
    assert_eq!(m.current(), Some(MusicType::Relaxing));
    // Forcing the current type starts its track again (with the new one).
    m.force_music("Relaxing", &ForceSound::Absent);
    let v = m.view();
    assert_eq!(v.slots[0].sound.as_deref(), Some("other.ogg"));
    assert_eq!(v.slots[0].generation, 2);
    // A slot's volume is applied by the next fade only.
    m.set_music_volume("Relaxing", 0.25);
    assert!((gain(&m, MusicType::Relaxing) - 1.0).abs() < 1e-4);
    m.step(DT, false);
    assert!((gain(&m, MusicType::Relaxing) - 0.25 * m.slots[0].now).abs() < 1e-5);
    run(&mut m, 3.0, false);
    assert!((gain(&m, MusicType::Relaxing) - 0.25).abs() < 1e-4);
    m.set_music_volume("Relaxing", 1.0);
    m.step(DT, false);
    assert!(
        (gain(&m, MusicType::Relaxing) - 0.25).abs() < 1e-4,
        "not applied after the fade"
    );
}

#[test]
fn restarting_the_chapter_stops_everything_and_starts_over() {
    let mut m = booted();
    run(&mut m, 3.0, false);
    run(&mut m, 2.0, true);
    m.boot();
    let v = m.view();
    assert_eq!(m.current(), Some(MusicType::Relaxing));
    assert_eq!(v.slots[0].generation, 3, "started, stopped, started");
    assert_eq!(v.slots[2].sound, None, "the fight track was stopped");
    assert_eq!(v.slots[0].gain, 0.0);
}

#[test]
fn the_fade_is_linear_and_the_pause_zeroes_the_slot() {
    let mut m = booted();
    run(&mut m, 3.0, false);
    // Mid-fade snapshot: the outgoing slot starts from where it was.
    m.force_music("Tense", &ForceSound::Absent);
    let start = gain(&m, MusicType::Relaxing);
    assert!((start - 1.0).abs() < 1e-4);
    for step in 1..=10 {
        m.step(0.1, false);
        let t = step as f32 * 0.1;
        if t <= 1.0 - 1e-3 {
            assert!(
                (gain(&m, MusicType::Relaxing) - (1.0 - t)).abs() < 0.02,
                "t={t}"
            );
            assert!((gain(&m, MusicType::Tense) - 0.5 * t).abs() < 0.02, "t={t}");
        }
    }
    m.step(0.2, false);
    assert!(m.view().slots[0].paused);
    assert_eq!(m.slots[0].now, 0.0);
}

/// T06-032: after a chapter restore the relaxing track starts again (a new generation, not the
/// one still playing) and a fight's track is stopped.
#[test]
fn a_restored_chapter_starts_its_music_over() {
    let mut before = booted();
    run(&mut before, 1.0, false);
    run(&mut before, 1.0, true);
    let mut after = WorldMusic::new(&level());
    after.continue_from(&before);
    after.boot();
    let (old, new) = (before.view(), after.view());
    let relax = MusicType::Relaxing.index();
    assert_ne!(new.slots[relax].generation, old.slots[relax].generation);
    assert_eq!(new.slots[relax].sound.as_deref(), Some("relax.ogg"));
    let fight = MusicType::Fight.index();
    assert_ne!(new.slots[fight].generation, old.slots[fight].generation);
    assert_eq!(new.slots[fight].sound, None);
}

/// A step longer than the whole fade (the first frame of a level after a long load) ends the fade: the track is at full volume at once, and
/// the one it replaced is held, silent (the owner's report: no music after the spawn until the first fight).
#[test]
fn one_long_step_finishes_the_fade_in() {
    let mut m = booted();
    m.step(3.0, false);
    assert!((gain(&m, MusicType::Relaxing) - 1.0).abs() < 1e-6);
    let mut m = booted();
    m.force_music("Continuous", &ForceSound::Given(Some("cont.ogg".into())));
    m.step(5.0, false);
    assert!((gain(&m, MusicType::Continuous) - 1.0).abs() < 1e-6);
    let v = m.view();
    assert!(v.slots[MusicType::Relaxing.index()].paused);
    assert_eq!(v.slots[MusicType::Relaxing.index()].gain, 0.0);
    assert!(!v.slots[MusicType::Continuous.index()].paused);
}
