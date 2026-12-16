//! The fade from black after the player is booted (roadmap T09-492).
//!
//! Every time the original boots the player on a chapter or respawns him (a level start, a respawn
//! after a death, "Continue Playing", a restored checkpoint) it stamps the real time, and the view
//! is covered by black that clears linearly over half a second: the alpha is `1 - 2 t` for the
//! seconds `t` since the stamp, nothing before the stamp and from `t = 0.5` on. It is drawn last,
//! over the HUD (`CPlayerPuppetEntity::RenderOverlayFadings`; the stamps are in
//! `CPlayerBrainEntity::BootPlayerOnChapter` and `ExecuteRespawn`). The fill's alpha is a whole
//! number of 256ths, as the original's colour is.

/// How long the black takes to clear, seconds.
pub const FADE_SECONDS: f32 = 0.5;

/// The colour `[r, g, b, a]` (each 0 to 1) that covers the view `age` seconds after a boot of the
/// player; `None` for a negative or not-a-number age and from [`FADE_SECONDS`] on (and when the
/// alpha rounds to nothing).
#[must_use]
pub fn color_at(age: f32) -> Option<[f32; 4]> {
    if !(0.0..FADE_SECONDS).contains(&age) {
        return None;
    }
    let steps = ((1.0 - 2.0 * age) * 255.0).round();
    (steps >= 1.0).then(|| [0.0, 0.0, 0.0, steps / 255.0])
}

#[cfg(test)]
#[path = "spawn_fade_tests.rs"]
mod tests;
