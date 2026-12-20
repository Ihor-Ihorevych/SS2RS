//! The other players' names above their heads (T08-044): where a name goes on the screen, and which names are shown at all.
//!
//! A name is shown for a player in front of the camera and within [`MAX_DISTANCE`] metres; it sits a little above the head.

use ss2_core::math::Vec3;
use ss2_render_api::Camera;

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
}

/// The names of `others` (name, feet, crouched) as `camera` shows them in a window of `aspect`.
pub(crate) fn name_tags(
    camera: &Camera,
    aspect: f32,
    others: &[(String, Vec3, bool)],
) -> Vec<NameTag> {
    let view_projection = camera.view_projection(aspect);
    others
        .iter()
        .filter_map(|(name, feet, crouched)| {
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
        let ahead = ("Ann".to_owned(), Vec3::new(0.0, -2.0, -10.0), false);
        let behind = ("Bob".to_owned(), Vec3::new(0.0, -2.0, 10.0), false);
        let far = ("Cy".to_owned(), Vec3::new(0.0, -2.0, -60.0), false);
        let tags = name_tags(&cam, 16.0 / 9.0, &[ahead, behind, far]);
        assert_eq!(tags.len(), 1, "{tags:?}");
        assert_eq!(tags[0].text, "Ann");
        assert!((tags[0].at.0 - 0.5).abs() < 0.05);
    }

    #[test]
    fn an_empty_name_and_a_player_off_to_the_side_are_skipped() {
        let cam = camera();
        let nameless = (String::new(), Vec3::new(0.0, -2.0, -10.0), false);
        let side = ("Dee".to_owned(), Vec3::new(30.0, -2.0, -10.0), false);
        assert!(name_tags(&cam, 16.0 / 9.0, &[nameless, side]).is_empty());
    }
}
