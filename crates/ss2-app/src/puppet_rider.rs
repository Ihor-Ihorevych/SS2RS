//! Riders on their seats (T09-169, `ss2_game::rides`): a puppet that rides loops its seat's
//! sitting clip (the moving one while the ride moves) and is drawn on the ride model's seat
//! attachment as the ride is posed, so it follows the dinosaur's back or the turret's gun. The
//! player's body sits the same way ([`super::PlayerBody`]'s riding pose).

use super::*;

/// The animation of `skinned` that a rider of seat `seat` of `ride` loops now; `None` when the
/// seat names no clip or the model lacks it (the rider then animates as before).
pub(super) fn seat_clip(
    skinned: &SkinnedModelData,
    world: &GameplayWorld,
    ride: EntityId,
    seat: usize,
) -> Option<u32> {
    let profile = world.ride_profile(ride)?;
    let name = profile
        .seats
        .get(seat)?
        .rider_clip(world.ride_moving(ride))?;
    let index = skinned
        .animations
        .iter()
        .position(|a| a.name.eq_ignore_ascii_case(name))?;
    u32::try_from(index).ok()
}

/// Where the rider of seat `seat` of `ride` sits as the ride is drawn at `time`: the ride model's
/// seat attachment on its posed bone; for a ride without that attachment (or drawn without a
/// skeleton), the seat's rest place turned with the ride. Without the ride's scale.
pub(super) fn seat_transform(
    draws: &PuppetDraws,
    cache: &PuppetModelCache,
    world: &GameplayWorld,
    ride: EntityId,
    seat: usize,
    time: f32,
) -> Option<Mat4> {
    let profile = world.ride_profile(ride)?;
    let data = profile.seats.get(seat)?;
    let posed = draws.slots.get(&ride).and_then(|slot| {
        let model = cache.models.get(&slot.ep_path)?.as_ref()?;
        let attachment = model
            .skinned
            .attachments
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(&data.attachment))?;
        let own;
        let palette: &[Mat4] = match &slot.blended {
            Some(p) => p,
            None => {
                own = model.skinned.palette_of(&slot.player, time);
                &own
            }
        };
        let offset = Mat4::from_rotation_translation(
            attachment.offset.rotation,
            attachment.offset.translation,
        );
        attachment_transform(slot.transform, palette, attachment.bone, offset)
    });
    let placed = posed.or_else(|| {
        let puppet = world.puppet(ride)?;
        let (_, rotation, _) = puppet.model_transform.to_scale_rotation_translation();
        let at = world.ride_point(ride, data.at)?;
        Some(Mat4::from_rotation_translation(rotation, at))
    })?;
    let (_, rotation, translation) = placed.to_scale_rotation_translation();
    (rotation.is_finite() && translation.is_finite())
        .then(|| Mat4::from_rotation_translation(rotation.normalize(), translation))
}

/// Put every drawn rider on its seat (after [`pose`] has posed the rides).
///
/// # Errors
/// When the renderer refuses a matrix.
pub(super) fn place_riders(
    renderer: &mut Renderer,
    draws: &mut PuppetDraws,
    cache: &PuppetModelCache,
    world: &GameplayWorld,
    time: f32,
) -> Result<(), String> {
    let seated: Vec<(EntityId, Mat4)> = draws
        .slots
        .iter()
        .filter(|(_, slot)| slot.seated)
        .filter_map(|(&id, _)| {
            let (ride, seat) = world.ride_of(id)?;
            let at = seat_transform(draws, cache, world, ride, seat, time)?;
            // At the rider's own size.
            let stretch = world.puppet(id).map_or(Vec3::ONE, |p| {
                p.world_from_model().to_scale_rotation_translation().0
            });
            Some((id, at * Mat4::from_scale(stretch)))
        })
        .collect();
    for (id, transform) in seated {
        let Some(slot) = draws.slots.get_mut(&id) else {
            continue;
        };
        if slot.transform == transform {
            continue;
        }
        for i in 0..slot.parts {
            renderer
                .set_skinned_transform(slot.first + i, transform)
                .map_err(|e| e.to_string())?;
        }
        slot.transform = transform;
    }
    Ok(())
}
