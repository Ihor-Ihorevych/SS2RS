//! What the clips show and hide in a made-up launcher's slots (no game files, no device).

use ss2_core::math::Vec3;
use ss2_format_ans::{AnimEvent, EventParam, EventValue};
use ss2_render_api::skinning::BoneTransform;
use ss2_world::scene::ModelData;

use super::*;

fn slot(name: &str, hidden: bool) -> Attachment {
    Attachment {
        name: name.into(),
        bone: 0,
        offset: BoneTransform::IDENTITY,
        stretch: Vec3::ONE,
        model: None::<ModelData>,
        hidden,
    }
}

fn event((class, member): (&str, &str), frame: f32, name: &str) -> AnimEvent {
    AnimEvent {
        class: class.into(),
        frame,
        flags: 0,
        only_in_first_loop: false,
        params: vec![EventParam {
            owner: class.into(),
            name: member.into(),
            value: EventValue::Name(name.into()),
        }],
    }
}

fn clip(name: &str, events: Vec<AnimEvent>) -> Animation {
    Animation {
        name: name.into(),
        first_frame: 1,
        last_frame: 11,
        seconds_per_frame: 0.1,
        fps: 10.0,
        translations: Vec::new(),
        rotations: Vec::new(),
        scalars: Vec::new(),
        events,
    }
}

const FIRE: usize = 0;
const IDLE: usize = 1;

/// A launcher with two pictures of its display and a grenade in the tube.
fn launcher() -> Slots {
    let slots = [
        slot("Display_01", false),
        slot("Display_02", true),
        slot("Grenade", false),
    ];
    // Out of order, as the files have them.
    let fire = clip(
        "Fire",
        vec![
            event(SHOW, 6.0, "Display_01"),
            event(HIDE, 6.0, "Display_02"),
            event(HIDE, 2.0, "Display_01"),
            event(SHOW, 2.0, "Display_02"),
            event(HIDE, 3.0, "Grenade"),
            event(SHOW, 4.0, "Grenade"),
            event(SHOW, 4.0, "No such slot"),
            event(("CSamSoundAnimEvent", "ssae_idSound"), 2.0, "Display_01"),
        ],
    );
    let idle = clip(
        "Idle",
        vec![
            event(HIDE, 2.0, "Display_02"),
            event(SHOW, 2.0, "Display_01"),
            event(SHOW, 2.0, "Grenade"),
        ],
    );
    Slots {
        held: Vec::new(),
        clips: vec![changes_of(&fire, &slots), changes_of(&idle, &slots)],
        seen: slots.iter().map(|s| !s.hidden).collect(),
    }
}

#[test]
fn a_shot_counts_the_display_down_and_puts_the_next_grenade_in() {
    let slots = launcher();
    let at = |since: f32| slots.seen(&[(FIRE, since, 1.0)]);
    assert_eq!(at(0.05), [true, false, true], "before the first event");
    assert_eq!(at(0.15), [false, true, true], "the second picture");
    assert_eq!(at(0.25), [false, true, false], "the grenade has left");
    assert_eq!(at(0.35), [false, true, true], "the next one is in");
    assert_eq!(at(0.55), [true, false, true], "the first picture again");
}

#[test]
fn a_clip_begins_with_what_the_one_before_left_and_the_idle_clip_puts_it_right() {
    let mut slots = launcher();
    // The shot is cut short while its second picture is up and the tube is empty.
    let cut = slots.seen(&[(FIRE, 0.25, 1.0)]);
    slots.begin(cut);
    assert_eq!(slots.seen(&[]), [false, true, false]);
    assert_eq!(slots.seen(&[(IDLE, 0.05, 1.0)]), [false, true, false]);
    assert_eq!(slots.seen(&[(IDLE, 0.15, 1.0)]), [true, false, true]);
    // A clip that has gone round has done all it does, wherever it is in the next round.
    assert_eq!(slots.seen(&[(IDLE, 1.05, 1.0)]), [true, false, true]);
}

#[test]
fn a_hidden_slot_that_no_clip_shows_is_not_uploaded() {
    let slots = launcher();
    assert!(is_ever_seen(0, &slot("Display_01", false), &slots.clips));
    assert!(is_ever_seen(1, &slot("Display_02", true), &slots.clips));
    assert!(!is_ever_seen(3, &slot("Muzzle", true), &slots.clips));
}
