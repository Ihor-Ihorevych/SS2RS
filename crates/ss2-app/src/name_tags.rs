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
    /// How much of a full health of 100 the player has, 0 to 1.
    pub(crate) health: f32,
}

/// The health bar under a name, canvas units.
const BAR: (f32, f32) = (90.0, 7.0);
/// Below this share of health the bar is red, below the other one yellow (chosen).
const LOW: (f32, f32) = (0.25, 0.6);

/// Draw `tags` over the picture that fills `area`.
pub(crate) fn draw(tags: &[NameTag], list: &mut DrawList, area: Rect) {
    for tag in tags {
        let (x, y) = (area.x + tag.at.0 * area.w, area.y + tag.at.1 * area.h);
        list.texts.push(TextRun {
            pos: Vec2 { x, y: y - 42.0 },
            text: tag.text.clone().into(),
            size: 30.0,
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
    }
}

/// The names of `others` (name, feet, crouched, health points) as `camera` shows them in a window of `aspect`.
pub(crate) fn name_tags(
    camera: &Camera,
    aspect: f32,
    others: &[(String, Vec3, bool, f32)],
) -> Vec<NameTag> {
    let view_projection = camera.view_projection(aspect);
    others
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
            Some(NameTag {
                at,
                text: name.clone(),
                alpha: (1.0 - (distance - 0.75 * MAX_DISTANCE).max(0.0) / (0.25 * MAX_DISTANCE))
                    .clamp(0.25, 1.0),
                health: (health / 100.0).clamp(0.0, 1.0),
            })
        })
        .collect()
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

    #[test]
    fn an_empty_name_and_a_player_off_to_the_side_are_skipped() {
        let cam = camera();
        let nameless = (String::new(), Vec3::new(0.0, -2.0, -10.0), false, 50.0);
        let side = ("Dee".to_owned(), Vec3::new(30.0, -2.0, -10.0), false, 50.0);
        assert!(name_tags(&cam, 16.0 / 9.0, &[nameless, side]).is_empty());
    }
}
