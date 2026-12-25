//! Sam in his ride (T09-169, `ss2_game::play::PlaySession::rider_pose`): drawn whether the view is
//! behind him or not (a ride's camera is always behind it), on the seat as the ride is posed,
//! playing his seat's sitting clip, or getting on or off between the enter point and the seat.
//! Nothing in his hands.

use ss2_core::math::Quat;
use ss2_game::play::PlaySession;
use ss2_game::rides::RiderPose;

use super::super::rider::seat_transform;
use super::*;

/// `from` to `to` by `t` (0 to 1): the places in a straight line, the turns along the arc.
fn blend(from: Mat4, to: Mat4, t: f32) -> Mat4 {
    let t = t.clamp(0.0, 1.0);
    let (_, r0, p0) = from.to_scale_rotation_translation();
    let (_, r1, p1) = to.to_scale_rotation_translation();
    Mat4::from_rotation_translation(r0.slerp(r1, t).normalize(), p0.lerp(p1, t))
}

impl PlayerBody {
    /// Place and pose Sam as `pose` says (instead of [`Self::update`] while he rides).
    ///
    /// # Errors
    /// When the renderer refuses a matrix or a palette.
    pub(crate) fn update_riding(
        &mut self,
        renderer: &mut Renderer,
        cache: &PuppetModelCache,
        draws: &PuppetDraws,
        session: &PlaySession,
        pose: &RiderPose,
        time: f64,
    ) -> Result<(), String> {
        self.clock = Some(time);
        let Some((first, parts)) = self.slot else {
            return Ok(());
        };
        let Some(Some(model)) = cache.models.get(self.model()) else {
            return Ok(());
        };
        let seat = seat_transform(
            draws,
            cache,
            session.gameplay(),
            pose.ride,
            pose.seat,
            time as f32,
        );
        let Some(seat) = seat else {
            return Ok(());
        };
        let off = Mat4::from_rotation_translation(Quat::from_rotation_y(pose.off.1), pose.off.0);
        self.transform = self.sized(blend(off, seat, pose.on));
        let clip = pose.clip.as_deref().and_then(|name| {
            let index = model
                .skinned
                .animations
                .iter()
                .position(|a| a.name.eq_ignore_ascii_case(name))?;
            u32::try_from(index).ok()
        });
        let (player, at) = match clip {
            Some(index) if pose.looping => (AnimationPlayer::looping(index, 0.0), pose.at),
            Some(index) => (AnimationPlayer::once(index, 0.0), pose.at),
            None => (model.skinned.default_player(), time as f32),
        };
        self.palette = model.skinned.palette_of(&player, at);
        let palette: Arc<[Mat4]> = self.palette.as_slice().into();
        for i in 0..parts {
            renderer
                .set_skinned_transform(first + i, self.transform)
                .map_err(|e| e.to_string())?;
            renderer
                .set_bone_palette_shared(first + i, &palette)
                .map_err(|e| e.to_string())?;
        }
        self.shown = true;
        Ok(())
    }
}
