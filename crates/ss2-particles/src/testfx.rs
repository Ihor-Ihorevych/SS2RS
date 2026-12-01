//! Synthetic effects for the tests: every field spelled out, one knob at a time changed by the tests.

use ss2_format_fx::graph::{GraphHolder, MinMax};
use ss2_format_fx::pfx::{
    BoundingBox, Collision, ColorKey, Effect, Emission, Emitter, EmitterShape, Gradient,
    MachineEffect, ParticleEffect, ParticleKind, ParticleLife, ParticleTexture, RelativePlacement,
    Rendering,
};

pub(crate) fn c(v: f32) -> GraphHolder {
    GraphHolder {
        value: v,
        graph: None,
    }
}

pub(crate) fn mm(a: f32, b: f32) -> MinMax {
    MinMax {
        min: c(a),
        max: c(b),
    }
}

pub(crate) fn placement() -> RelativePlacement {
    RelativePlacement {
        offset: [c(0.0), c(0.0), c(0.0)],
        velocity: [c(0.0), c(0.0), c(0.0)],
        heading: c(0.0),
        pitch: c(0.0),
        banking: c(0.0),
        weight: c(0.0),
    }
}

pub(crate) fn gradient(keys: &[(f32, u32)]) -> Gradient {
    Gradient {
        keys: keys
            .iter()
            .map(|&(position, color)| ColorKey { position, color })
            .collect(),
    }
}

/// A point emitter: `rate` particles a second, each living `life` seconds, launched straight ahead (-Z of the owner) at
/// `speed`, size 1, white, opaque, no gravity, additive.
pub(crate) fn machine(rate: f32, life: f32, speed: f32) -> MachineEffect {
    MachineEffect {
        emission: Emission {
            emitter: Emitter {
                pivot_offset: [c(0.0), c(0.0), c(0.0)],
                launch_dir_override: 3,
                override_ratio: c(0.0),
                shape: EmitterShape::Sphere {
                    heading: mm(0.0, 0.0),
                    pitch: mm(0.0, 0.0),
                    radius: mm(0.0, 0.0),
                },
            },
            emitting_freq: c(rate),
            particle_life: mm(life, life),
            velocity: mm(speed, speed),
            spin: mm(0.0, 0.0),
            birth_size: mm(1.0, 1.0),
            dir_heading: mm(0.0, 0.0),
            dir_pitch: mm(0.0, 0.0),
            member_20: false,
        },
        life: ParticleLife {
            gradient_1: gradient(&[(0.0, 0xFFFF_FFFF)]),
            gradient_3: gradient(&[(0.0, 0xFFFF_FFFF)]),
            member_14: 0.0,
            member_2: false,
            size_multiplier: c(1.0),
            velocity_multiplier: c(1.0),
            velocity_damping: c(0.0),
            weight: mm(0.0, 0.0),
            spin_multiplier: c(1.0),
            spin_damping: c(0.0),
            h_modifier: c(0.0),
            p_modifier: c(0.0),
            b_modifier: c(0.0),
            rising: c(0.0),
        },
        collision: Collision {
            enabled: false,
            member_2: 0.5,
            member_3: 0.5,
        },
        member_4: 5.0,
        particle_shape: 0,
        member_6: false,
    }
}

pub(crate) fn particle_effect(m: MachineEffect) -> ParticleEffect {
    ParticleEffect {
        name: String::new(),
        member_2: true,
        orientation: 1,
        member_8: 0.0,
        texture: ParticleTexture {
            texture: Some("Textures/Effects/Particles/Test.tex".into()),
            columns: 1,
            rows: 1,
            animation_rate: 0.0,
            flag: false,
        },
        rendering: Rendering {
            blend: 503,
            member_3: false,
            member_4: 0.0,
            render_order: 0,
        },
        max_particles: 10_000,
        placement: placement(),
        distance_flags: 8,
        member_9: false,
        member_10: false,
        kind: ParticleKind::Machine(Box::new(m)),
    }
}

/// An effect of one particle effect, `life_type` (0 once, 1 looping, 2 endless), `duration` seconds long, visible up to
/// 1,000 m.
pub(crate) fn effect(life_type: u32, duration: f32, pe: ParticleEffect) -> Effect {
    Effect {
        life_type,
        member_1: duration,
        member_3: 16,
        member_10: 500.0,
        member_11: 1000.0,
        member_21: 0.0,
        bounding_box: BoundingBox {
            min: [-1.0; 3],
            max: [1.0; 3],
        },
        stretch_over_life: c(1.0),
        stretch_over_distance: c(1.0),
        placement: placement(),
        particle_effects: vec![pe],
    }
}
