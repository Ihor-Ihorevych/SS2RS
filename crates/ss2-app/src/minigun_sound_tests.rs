use ss2_audio_api::NullAudio;

use super::*;

fn weapon(event: WeaponEvent) -> InventoryEvent {
    InventoryEvent::Weapon {
        weapon: MINIGUN,
        event,
    }
}

fn state(from: WeaponState, to: WeaponState) -> InventoryEvent {
    weapon(WeaponEvent::StateChanged { from, to })
}

/// The retail files (data-gated): spin-up and a click, then the two loops, then the spin-down.
#[test]
fn the_retail_minigun_spins_up_fires_and_spins_down() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let mut audio = NullAudio::new();
    let mut gun = MinigunAudio::default();
    let looped = |audio: &NullAudio, gun: &MinigunAudio, source: usize| {
        gun.voices[source]
            .and_then(|v| audio.voice(v))
            .map(|v| v.1.looped)
    };
    gun.observe(
        &mut audio,
        &vfs,
        &state(WeaponState::Idle, WeaponState::SpinFiring),
    );
    assert_eq!(looped(&audio, &gun, BARREL), Some(false));
    assert_eq!(audio.playing_count(), 2, "spin-up and the click");
    gun.observe(
        &mut audio,
        &vfs,
        &weapon(WeaponEvent::Fired {
            count: 1,
            fire_power: 0.0,
        }),
    );
    assert_eq!(looped(&audio, &gun, BARREL), Some(true));
    assert_eq!(looped(&audio, &gun, MUZZLE), Some(true));
    gun.observe(
        &mut audio,
        &vfs,
        &state(WeaponState::SpinFiring, WeaponState::Idle),
    );
    assert_eq!(looped(&audio, &gun, BARREL), Some(false));
    assert_eq!(looped(&audio, &gun, MUZZLE), None);
}
