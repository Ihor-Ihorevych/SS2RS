use super::*;

use ss2_game::power_up_looks::WornMaterial;
use ss2_render::{PassLookProgram, ShadeLook};
use ss2_render_api::particles::ParticleBlend;

/// A pass that is known by its alpha cutoff.
fn pass(mark: f32, replaces_base: bool) -> PassLook {
    PassLook {
        texture: None,
        alpha_cutoff: Some(mark),
        program: PassLookProgram::Shade(ShadeLook {
            colour: [0.5; 4],
            full_bright: false,
            one_sided: false,
            blend: ParticleBlend::Opaque,
            base_uv: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            shades: [None; 3],
            add: None,
            second_uv: [false; 4],
            third_uv: [false; 4],
            layers: None,
            animation: None,
        }),
        replaces_base,
        one_sided: false,
        lightmapped: false,
    }
}

/// The invulnerable player in a material of his own (pass 0.1), the damage power-up over whatever is there (pass 0.2).
fn looks() -> PowerUpLooks {
    let look = |power_up, rank, instead| PowerUpLook {
        power_up,
        material: Some(WornMaterial {
            path: String::new(),
            instead,
            rank,
        }),
        effect: (!instead).then(|| "sparks.pfx".to_owned()),
        shadow: true,
    };
    let layer = |mark| Layer {
        over: vec![pass(mark, false)],
        instead: vec![pass(mark, true)],
    };
    PowerUpLooks {
        looks: vec![
            look(PowerUpIndex::Damage, 130, false),
            look(PowerUpIndex::Invulnerability, 110, true),
        ],
        layers: vec![layer(0.2), layer(0.1)],
    }
}

/// The passes of something drawn with one pass of its own (0.9) by a player with `active`: each one's mark and whether
/// it takes the place of the surface.
fn dressed(active: &[PowerUpIndex]) -> Vec<(f32, bool)> {
    let looks = looks();
    let mut passes = vec![pass(0.9, false)];
    looks.dress(&looks.worn(active), &mut passes);
    let marks = passes.iter();
    marks
        .map(|p| (p.alpha_cutoff.unwrap(), p.replaces_base))
        .collect()
}

#[test]
fn a_power_up_is_laid_over_the_wearer_or_takes_his_place() {
    use PowerUpIndex::{Damage, Invulnerability, Jump};
    assert_eq!(dressed(&[Jump]), [(0.9, false)]);
    assert_eq!(dressed(&[Damage]), [(0.9, false), (0.2, false)]);
    assert_eq!(dressed(&[Invulnerability]), [(0.1, true)]);
    // Only the first pass may take the place of the surface.
    assert_eq!(
        dressed(&[Damage, Invulnerability]),
        [(0.1, true), (0.2, false)]
    );
}

#[test]
fn a_body_is_built_anew_only_when_its_look_changes() {
    use PowerUpIndex::{Damage, Jump};
    let looks = looks();
    let mut body = PlayerBody::for_other_player();
    assert!(!body.has_power_ups(&looks, Vec::new()));
    assert!(!body.has_power_ups(&looks, vec![Jump]));
    assert!(body.has_power_ups(&looks, vec![Jump, Damage]));
    assert!(!body.has_power_ups(&looks, vec![Jump]));
}

#[test]
fn the_sparks_go_with_the_player_and_end_with_the_power_up() {
    use ss2_core::math::Vec3;
    use ss2_particles::SystemConfig;
    let vfs = ss2_vfs::MemoryVfs::new();
    let mut system = ParticleSystem::new(SystemConfig::default());
    let mut files = EffectFiles::new();
    let empty = std::sync::Arc::new(crate::combat_particles::tests::effect(0, 1.0, 10.0, 1.0));
    files.insert("sparks.pfx".to_owned(), Some(empty));
    let mut effects = PowerUpEffects::default();
    let looks = looks();
    let active = [PowerUpIndex::Damage, PowerUpIndex::Invulnerability];
    let at = |x: f32| {
        let playing = looks.effects(&active);
        let sparks = playing.map(|(power_up, effect)| Sparks {
            seat: PlayerSlot(1),
            power_up,
            effect,
            at: Mat4::from_translation(Vec3::new(x, 0.0, 0.0)),
        });
        sparks.collect::<Vec<_>>()
    };
    effects.follow(&at(1.0), &mut system, &mut files, &vfs);
    assert_eq!(system.len(), 1, "the damage power-up alone has sparks");
    effects.follow(&at(2.0), &mut system, &mut files, &vfs);
    assert_eq!(system.len(), 1, "the same ones");
    effects.follow(&[], &mut system, &mut files, &vfs);
    assert!(effects.playing.is_empty());
}
