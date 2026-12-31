//! The other players' names above their heads (T08-044): where a name goes on the screen, and which names are shown at all.
//!
//! A name is shown for a player in front of the camera and within [`MAX_DISTANCE`] metres; it sits a little above the head,
//! with a bar of his health under it (T10-014b). A wall does not hide it: a name is how a team finds each other.

use ss2_core::math::Vec3;
use ss2_render_api::Camera;
use ss2_ui::{Color, DrawList, Quad, Rect, TextAlign, TextRun, Vec2};

/// Names are not shown beyond this many metres.
pub(crate) const MAX_DISTANCE: f32 = 40.0;
/// Metres from the feet to the point above the head the name is hung on (standing, crouched).
const ABOVE_STANDING: f32 = 2.2;
const ABOVE_CROUCHED: f32 = 1.7;

/// A name to draw.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NameTag {
    /// 0 to 1 from the left and from the top of the window.
    pub(crate) at: (f32, f32),
    pub(crate) text: String,
    /// 0 to 1: fades out towards the far limit.
    pub(crate) alpha: f32,
    /// How much of a health of 100 the player has, 0 to 1: the first of the player's two bars, as his own HUD draws it, the
    /// colour thresholds by this.
    pub(crate) health: f32,
    /// How much of the second hundred (up to the 200 a player can have) he has, 0 to 1: the second bar of his own HUD, drawn over
    /// the first in white (T10-196; the bar was cut at 100, so a player with 180 looked as one with 100).
    pub(crate) over: f32,
}

/// The health one bar covers: half of what a player can have, as his own HUD's two bars each do (`MAX_HEALTH` is 200).
const HALF: f32 = ss2_game::player::MAX_HEALTH / 2.0;
/// The health bar under a name, canvas units.
const BAR: (f32, f32) = (90.0, 7.0);
/// Below this share of health the bar is red, below the other one yellow (chosen).
const LOW: (f32, f32) = (0.25, 0.6);

/// The size of a name, canvas units.
const SIZE: f32 = 30.0;
/// The room a name has: a longer one is cut (T08-120: 24 letters make a plate as wide as a fifth of the screen).
const NAME_ROOM: f32 = 400.0;
/// How far a plate moves to clear another one, canvas units.
const STACK: f32 = 46.0;
/// Players this near in distance count as equally near, so that their plates keep a steady order (T08-120).
const NEAR_BAND: f32 = 2.0;

/// Draw `tags` over the picture that fills `area`. The nearest is put first: a plate that would lie on one already put moves up
/// or down (T08-120: four players in a bunch were four names written over each other).
pub(crate) fn draw(tags: &[NameTag], list: &mut DrawList, area: Rect) {
    // The places taken: left, right, top, bottom.
    let mut taken: Vec<[f32; 4]> = Vec::new();
    for tag in tags {
        let name = crate::text_fit::fit(&tag.text, SIZE, NAME_ROOM);
        let half = crate::text_fit::width(&name, SIZE).max(BAR.0) / 2.0;
        let x = area.x + tag.at.0 * area.w;
        let natural = area.y + tag.at.1 * area.h;
        // Where it is, then one step up, one down, two up, two down...; the first place on the screen that is free (the plate of
        // an eighth player is not sent out of the picture).
        let mut y = natural.clamp(area.y + 50.0, area.y + area.h - 12.0);
        for step in 0..16 {
            let offset = if step == 0 {
                0.0
            } else if step % 2 == 1 {
                -STACK * ((step + 1) / 2) as f32
            } else {
                STACK * (step / 2) as f32
            };
            let candidate = natural + offset;
            if candidate < area.y + 50.0 || candidate > area.y + area.h - 12.0 {
                continue;
            }
            let here = [x - half, x + half, candidate - 46.0, candidate + 6.0];
            if !taken
                .iter()
                .any(|t| here[0] < t[1] && here[1] > t[0] && here[2] < t[3] && here[3] > t[2])
            {
                y = candidate;
                break;
            }
        }
        taken.push([x - half, x + half, y - 46.0, y + 6.0]);
        list.texts.push(TextRun {
            pos: Vec2 { x, y: y - 42.0 },
            text: name.into(),
            size: SIZE,
            color: Color([1.0, 0.95, 0.6, tag.alpha]),
            align: TextAlign::Center,
            wrap: None,
            spans: Vec::new(),
        });
        let [r, g, b] = if tag.health < LOW.0 {
            [0.95, 0.2, 0.15]
        } else if tag.health < LOW.1 {
            [0.95, 0.8, 0.2]
        } else {
            [0.35, 0.85, 0.35]
        };
        let mut bar = |x: f32, y: f32, w: f32, h: f32, color| {
            let rect = Rect { x, y, w, h };
            list.quads.push(Quad { rect, color });
        };
        let left = x - BAR.0 / 2.0;
        let back = Color([0.0, 0.0, 0.0, 0.6 * tag.alpha]);
        bar(left - 2.0, y - 6.0, BAR.0 + 4.0, BAR.1 + 4.0, back);
        let full = Color([r, g, b, tag.alpha]);
        bar(left, y - 4.0, BAR.0 * tag.health, BAR.1, full);
        if tag.over > 0.0 {
            // As the player's own bar: the white of its second phase over the first.
            let white = Color([1.0, 1.0, 1.0, 0.94 * tag.alpha]);
            bar(left, y - 4.0, BAR.0 * tag.over, BAR.1, white);
        }
    }
}

/// The names of `others` (name, feet, crouched, health points) as `camera` shows them in a window of `aspect`.
pub(crate) fn name_tags(
    camera: &Camera,
    aspect: f32,
    others: &[(String, Vec3, bool, f32)],
) -> Vec<NameTag> {
    let view_projection = camera.view_projection(aspect);
    let mut near: Vec<(f32, NameTag)> = others
        .iter()
        .filter_map(|(name, feet, crouched, health)| {
            let head = *feet
                + Vec3::new(
                    0.0,
                    if *crouched {
                        ABOVE_CROUCHED
                    } else {
                        ABOVE_STANDING
                    },
                    0.0,
                );
            let distance = camera.position.distance(head);
            if distance > MAX_DISTANCE || name.is_empty() {
                return None;
            }
            let clip = view_projection * head.extend(1.0);
            if clip.w <= 0.0 {
                return None;
            }
            let at = (0.5 + 0.5 * clip.x / clip.w, 0.5 - 0.5 * clip.y / clip.w);
            if !(-0.05..=1.05).contains(&at.0) || !(-0.05..=1.05).contains(&at.1) {
                return None;
            }
            Some((
                distance,
                NameTag {
                    at,
                    text: name.clone(),
                    alpha: (1.0
                        - (distance - 0.75 * MAX_DISTANCE).max(0.0) / (0.25 * MAX_DISTANCE))
                        .clamp(0.25, 1.0),
                    health: (health / HALF).clamp(0.0, 1.0),
                    over: ((health - HALF) / HALF).clamp(0.0, 1.0),
                },
            ))
        })
        .collect();
    // The nearest first: it keeps its place when plates meet. Within a band of NEAR_BAND metres the seat order (the order
    // of `others`) stays, so two players at nearly the same distance do not swap places from one frame to the next.
    near.sort_by_key(|(distance, _)| (distance / NEAR_BAND).floor() as u32);
    near.into_iter().map(|(_, tag)| tag).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera() -> Camera {
        // Looking down -Z from the origin.
        Camera::default()
    }

    #[test]
    fn a_player_ahead_is_tagged_near_the_middle_and_behind_or_far_is_not() {
        let cam = camera();
        let ahead = ("Ann".to_owned(), Vec3::new(0.0, -2.0, -10.0), false, 50.0);
        let behind = ("Bob".to_owned(), Vec3::new(0.0, -2.0, 10.0), false, 50.0);
        let far = ("Cy".to_owned(), Vec3::new(0.0, -2.0, -60.0), false, 50.0);
        let tags = name_tags(&cam, 16.0 / 9.0, &[ahead, behind, far]);
        assert_eq!(tags.len(), 1, "{tags:?}");
        assert_eq!(tags[0].text, "Ann");
        let area = Rect {
            x: 0.0,
            y: 0.0,
            w: 1920.0,
            h: 1080.0,
        };
        let mut list = DrawList::default();
        draw(&tags, &mut list, area);
        assert_eq!((list.texts.len(), list.quads.len()), (1, 2));
        assert_eq!(list.quads[1].rect.w, BAR.0 / 2.0, "half his health");
        assert!((tags[0].at.0 - 0.5).abs() < 0.05);
    }

    /// T08-120: four players in a bunch were four names written over each other.
    #[test]
    fn names_that_meet_are_stacked_and_a_long_one_is_cut() {
        let tag = |text: &str, x: f32| NameTag {
            at: (x, 0.5),
            text: text.to_owned(),
            alpha: 1.0,
            health: 1.0,
            over: 0.0,
        };
        let area = Rect {
            x: 0.0,
            y: 0.0,
            w: 1920.0,
            h: 1080.0,
        };
        let tags = [
            tag("ANNTHEKLEERHUNTER1012345", 0.5),
            tag("BOBBYBIOMECHCRUSHER20123", 0.51),
            tag("CYRILTHEZUMZUMSLAYER3012", 0.52),
        ];
        let mut list = DrawList::default();
        draw(&tags, &mut list, area);
        let ys: Vec<f32> = list.texts.iter().map(|t| t.pos.y).collect();
        assert_eq!(ys.len(), 3);
        for (i, a) in ys.iter().enumerate() {
            for b in &ys[i + 1..] {
                assert!((a - b).abs() >= 40.0, "two names {a} and {b} on each other");
            }
        }
        assert!(list.texts.iter().all(|t| t.text.ends_with('…')), "cut");
        // Apart, they stay where they are.
        let apart = [tag("Ann", 0.2), tag("Bob", 0.8)];
        let mut list = DrawList::default();
        draw(&apart, &mut list, area);
        assert_eq!(list.texts[0].pos.y, list.texts[1].pos.y);
    }

    /// T10-196: a player's own bar is two bars, the second for the health over 100 (the most is 200): the tag of a player with 150
    /// shows the first full and the second half, and the colour goes by the first.
    #[test]
    fn a_tag_shows_the_health_over_a_hundred_as_the_players_own_bar_does() {
        let at = |health: f32| {
            let tags = name_tags(
                &camera(),
                16.0 / 9.0,
                &[("Ann".to_owned(), Vec3::new(0.0, -2.0, -10.0), false, health)],
            );
            let mut list = DrawList::default();
            let area = Rect {
                x: 0.0,
                y: 0.0,
                w: 1920.0,
                h: 1080.0,
            };
            draw(&tags, &mut list, area);
            (tags[0].clone(), list)
        };
        let (tag, list) = at(150.0);
        assert_eq!((tag.health, tag.over), (1.0, 0.5));
        assert_eq!(list.quads.len(), 3, "the back, the first bar, the second");
        assert_eq!(list.quads[1].rect.w, BAR.0);
        assert_eq!(list.quads[2].rect.w, BAR.0 / 2.0);
        assert_eq!(list.quads[2].color.0[..3], [1.0, 1.0, 1.0]);
        // A full 200 fills both, 100 has no second bar, 30 is the first bar's low colour.
        assert_eq!(at(200.0).0.over, 1.0);
        assert_eq!(at(100.0).1.quads.len(), 2);
        assert_eq!(at(100.0).0.over, 0.0);
        assert!(
            at(30.0).1.quads[1].color.0[0] > 0.9,
            "yellow at 30 of 100, as before"
        );
    }

    /// The nearest keeps its place when plates meet.
    #[test]
    fn the_nearest_player_is_tagged_first() {
        let cam = camera();
        let far = ("Far".to_owned(), Vec3::new(0.0, -2.0, -30.0), false, 50.0);
        let near = ("Near".to_owned(), Vec3::new(0.5, -2.0, -8.0), false, 50.0);
        let tags = name_tags(&cam, 16.0 / 9.0, &[far, near]);
        assert_eq!(tags[0].text, "Near");
    }

    /// T08-120: two players a few centimetres apart in distance keep the same order whichever is a hair nearer.
    #[test]
    fn two_players_at_nearly_the_same_distance_keep_their_seat_order() {
        let cam = camera();
        let first = |z: f32| ("First".to_owned(), Vec3::new(-0.5, -2.0, z), false, 50.0);
        let second = |z: f32| ("Second".to_owned(), Vec3::new(0.5, -2.0, z), false, 50.0);
        for (a, b) in [
            (-10.00, -10.03),
            (-10.03, -10.00),
            (-10.5, -10.0),
            (-10.0, -10.5),
        ] {
            let tags = name_tags(&cam, 16.0 / 9.0, &[first(a), second(b)]);
            assert_eq!(tags[0].text, "First", "{a} {b}");
        }
        // A player well nearer than the other still comes first.
        let tags = name_tags(&cam, 16.0 / 9.0, &[first(-20.0), second(-8.0)]);
        assert_eq!(tags[0].text, "Second");
    }

    #[test]
    fn an_empty_name_and_a_player_off_to_the_side_are_skipped() {
        let cam = camera();
        let nameless = (String::new(), Vec3::new(0.0, -2.0, -10.0), false, 50.0);
        let side = ("Dee".to_owned(), Vec3::new(30.0, -2.0, -10.0), false, 50.0);
        assert!(name_tags(&cam, 16.0 / 9.0, &[nameless, side]).is_empty());
    }
}
