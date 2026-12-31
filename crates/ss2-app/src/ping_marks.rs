//! The places the team marked (T09-012, our own: the original has no such thing): a player presses the mark key, the host
//! finds what he looks at, and every screen shows the place with his name and how far it is, for a few seconds. A place
//! out of sight sits at the edge of the screen with an arrow. A player has one mark at a time; one on an enemy is red
//! and stays where the enemy stood.

use ss2_core::math::Vec3;
use ss2_game::coop::PlayerSlot;
use ss2_render_api::Camera;
use ss2_ui::coop_overlays::{PingKind, PingMarkers, PingProjection, Projected};
use ss2_ui::{DrawList, Rect, Vec2};

/// How long a mark stays, seconds, and how many of the markers' ticks a second has.
const STAY: f32 = 6.0;
const TICKS: f32 = 60.0;

/// The marks on show.
#[derive(Debug, Default)]
pub(crate) struct PingMarks {
    markers: PingMarkers,
    /// Where each is, by the marker's id.
    places: Vec<(u32, Vec3)>,
    /// Where the last frame's camera has them: 0 to 1 from the left and from the top, the distance, in front or not.
    seen: Vec<(u32, (f32, f32), f32, bool)>,
    /// Time not yet made into a tick.
    owed: f32,
}

impl PingMarks {
    /// The player in `slot` marked `at`.
    pub(crate) fn add(&mut self, slot: PlayerSlot, name: &str, at: Vec3, enemy: bool) {
        let kind = if enemy {
            PingKind::Danger
        } else {
            PingKind::Look
        };
        let ticks = (STAY * TICKS) as u32;
        if let Some(id) = self.markers.add(slot.0.into(), name, kind, "", ticks) {
            self.places.push((id, at));
        }
    }

    /// Let `dt` seconds pass and see where `camera` has the marks in a window of `aspect`.
    pub(crate) fn update(&mut self, dt: f32, camera: &Camera, aspect: f32) {
        self.owed += dt.clamp(0.0, STAY) * TICKS;
        while self.owed >= 1.0 {
            self.owed -= 1.0;
            self.markers.update();
        }
        let alive = self.markers.pings();
        self.places
            .retain(|(id, _)| alive.iter().any(|p| p.id == *id));
        let view_projection = camera.view_projection(aspect);
        self.seen.clear();
        self.seen.extend(self.places.iter().map(|&(id, at)| {
            let clip = view_projection * at.extend(1.0);
            // Behind the camera the place is mirrored, which the markers know.
            let w = if clip.w.abs() < 1e-4 { 1e-4 } else { clip.w };
            let on = (0.5 + 0.5 * clip.x / w, 0.5 - 0.5 * clip.y / w);
            (id, on, camera.position.distance(at), clip.w > 0.0)
        }));
    }

    /// Draw them over the picture that fills `area`.
    pub(crate) fn draw(&self, list: &mut DrawList, area: Rect) {
        if self.seen.is_empty() {
            return;
        }
        let projections: Vec<PingProjection> = self
            .seen
            .iter()
            .map(|&(id, (x, y), distance, in_front)| PingProjection {
                id,
                at: Projected {
                    screen: Vec2 {
                        x: area.x + x * area.w,
                        y: area.y + y * area.h,
                    },
                    distance,
                    in_front,
                },
            })
            .collect();
        self.markers.draw_in(area, &projections, list);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 1920.0,
        h: 1080.0,
    };

    fn texts(marks: &PingMarks) -> Vec<String> {
        let mut list = DrawList::default();
        marks.draw(&mut list, AREA);
        list.texts.iter().map(|t| t.text.to_string()).collect()
    }

    #[test]
    fn a_mark_shows_who_and_how_far_and_goes_after_its_time() {
        // Looking down -Z from the origin.
        let camera = Camera::default();
        let mut marks = PingMarks::default();
        marks.add(PlayerSlot(1), "Ann", Vec3::new(0.0, 0.0, -20.0), false);
        marks.update(0.0, &camera, 16.0 / 9.0);
        assert_eq!(texts(&marks), ["*", "Ann, 20 m"]);
        // A new mark of the same player takes the place of the old one.
        marks.add(PlayerSlot(1), "Ann", Vec3::new(0.0, 0.0, -30.0), true);
        marks.update(3.0, &camera, 16.0 / 9.0);
        assert_eq!(texts(&marks), ["!", "Ann, 30 m"]);
        marks.update(3.1, &camera, 16.0 / 9.0);
        assert!(texts(&marks).is_empty() && marks.places.is_empty());
    }

    #[test]
    fn a_place_to_the_right_or_behind_has_an_arrow_at_the_edge() {
        let camera = Camera::default();
        let mut marks = PingMarks::default();
        for z in [-5.0, 5.0] {
            marks.add(PlayerSlot(0), "Bo", Vec3::new(50.0, 0.0, z), false);
            marks.update(0.0, &camera, 16.0 / 9.0);
            assert_eq!(texts(&marks)[0], "\u{2192}", "z {z}");
        }
    }
}
