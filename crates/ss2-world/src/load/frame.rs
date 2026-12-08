//! The modifier frame (T04-077; `docs/re/mtr.md`, "Modifiers"): the values a material's arguments are read from
//! before their stored ones.
//!
//! The original keeps a stack of frames while it draws. Drawing a model instance pushes a frame with the instance's
//! own modifier list (`CModelInstance.4`, [`ss2_format_wld::StaticModel::modifiers`]), and running a material's shader
//! pushes another, a copy of the outer one, with the config's own modifiers. A modifier puts one value in the frame:
//!
//! - when it has a source name and the frame already holds a value of that name and of the same kind, that value is
//!   renamed to the modifier's target and the modifier's own value is dropped (an outer model hands it down);
//! - otherwise its own value goes in under its target name, after the others.
//!
//! The shader then reads each argument through its display name: the first value in the frame with that name and of
//! the argument's kind wins over the stored one. So an instance's `constant color` beats the material's own constant
//! modifier on it, and the trees' leaves take the `LeavesColor` their placement hands down, or the leaves material's
//! own value when the placement gives none.
//!
//! [`effective`] turns a config and the outer frame into the config the look is built from: a constant that wins
//! overwrites the stored argument, a gradient or float graph that wins stays as the one modifier on that argument
//! (target renamed to the argument's display name; the curves keep their order in the frame, and one on an argument
//! the file leaves out still runs), everything else is dropped. A UV map is never overwritten (the
//! mesh's coordinates were chosen by the stored one), nor is an argument by a texture stored in the world or a
//! missing texture where the look needs one. An oven modifier's lightmap is drawn on its own (module docs,
//! "Lightmaps"): it takes its place in the frame but never overwrites an argument.

use ss2_format_mtr::{Modifier, Param, ShaderConfig, TextureRef};

/// The kind of value an entry holds: a value is read only by an argument of its kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Colour,
    Float,
    Bool,
    Texture,
    UvMap,
    /// Blend types, depth comparisons and colour maps.
    Other,
}

fn kind_of_param(p: &Param) -> Kind {
    match p {
        Param::Color(_) => Kind::Colour,
        Param::Float(_) => Kind::Float,
        Param::Bool(_) => Kind::Bool,
        Param::Texture(_) => Kind::Texture,
        Param::UvMap(_) => Kind::UvMap,
        Param::ColorMap(_) | Param::BlendType(_) | Param::DepthCmp(_) => Kind::Other,
    }
}

const OVEN: &str = "CTextureOvenShaderModifier";

/// The kind of the value `m` puts in the frame; `None` for a modifier that puts none (a constant whose value could
/// not be read, a class not known).
fn kind_of(m: &Modifier) -> Option<Kind> {
    match m.class.as_str() {
        "CConstantShaderModifier" => m.value.as_ref().map(kind_of_param),
        "CFloatGraphShaderModifier" => Some(Kind::Float),
        "CGradientShaderModifier" => Some(Kind::Colour),
        OVEN => Some(Kind::Texture),
        _ => None,
    }
}

/// One frame of handed-down values, in the order they went in.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Frame {
    /// `(name in lower case, kind, the modifier that gave the value)`.
    entries: Vec<(String, Kind, Modifier)>,
}

impl Frame {
    /// The frame a placement's modifier list makes.
    pub(super) fn of(list: &[Modifier]) -> Self {
        let mut frame = Self::default();
        for m in list {
            frame.push(m);
        }
        frame
    }

    /// Whether it holds a value an argument could read (an oven alone hands down only the lightmap, drawn apart).
    pub(super) fn hands_down_anything(&self) -> bool {
        self.entries.iter().any(|(_, _, m)| m.class != OVEN)
    }

    fn push(&mut self, m: &Modifier) {
        let Some(kind) = kind_of(m) else {
            return;
        };
        let target = m.target.to_ascii_lowercase();
        if !m.source.is_empty() {
            let source = m.source.to_ascii_lowercase();
            if let Some(entry) = self
                .entries
                .iter_mut()
                .find(|(name, k, _)| *name == source && *k == kind)
            {
                entry.0 = target;
                return;
            }
        }
        self.entries.push((target, kind, m.clone()));
    }

    /// The value an argument named `name` (lower case) of `kind` reads: the first one in, with its place.
    fn find(&self, name: &str, kind: Kind) -> Option<(usize, &Modifier)> {
        self.entries
            .iter()
            .enumerate()
            .find(|(_, (n, k, _))| n == name && *k == kind)
            .map(|(i, (_, _, m))| (i, m))
    }
}

/// The arguments of `class` by display name (lower case) and member number, for the classes whose look is drawn
/// (`mtr.md`, "Modifiers"; the common members are in [`COMMON`]).
fn arguments(class: &str) -> Vec<(u32, String)> {
    let mut out: Vec<(u32, String)> = Vec::new();
    let mut add = |member: u32, name: String| out.push((member, name));
    let tiling = |add: &mut dyn FnMut(u32, String), at: u32, prefix: &str| {
        for (i, what) in ["stretch u", "stretch v", "offset u", "offset v"]
            .iter()
            .enumerate()
        {
            add(at + i as u32, format!("{prefix} {what}"));
        }
    };
    match class {
        "CShadeShaderArgs" => {
            add(1, "constant color".into());
            add(2, "color map".into());
            add(6, "illumination".into());
            for n in 0..4u32 {
                let g = 10 * (n + 1);
                add(g, format!("{n} texture"));
                add(g + 1, format!("{n} uvmap"));
                tiling(&mut add, g + 2, &n.to_string());
            }
            add(17, "0 rotation".into());
            add(50, "fade start".into());
            add(51, "fade end".into());
        }
        "CPixelightShaderArgs" => {
            add(1, "constant color".into());
            add(5, "bump strength".into());
            add(10, "diffuse texture".into());
            add(11, "diffuse uvmap".into());
            tiling(&mut add, 12, "diffuse");
            add(17, "diffuse rotation".into());
            add(20, "normal/gloss map".into());
            add(21, "normal uvmap".into());
            tiling(&mut add, 22, "normal");
            add(30, "height map".into());
            add(31, "height bias".into());
            add(40, "specular color".into());
            add(42, "specular power".into());
        }
        "CWaterShaderArgs" => {
            add(1, "constant color".into());
            add(2, "reflection texture".into());
            add(3, "fresnel term".into());
            add(6, "flatness distance".into());
            add(7, "wave strength".into());
            add(8, "ripple bias".into());
            add(10, "shade mask texture".into());
            add(11, "shade mask uvmap".into());
            add(20, "bump map".into());
            add(21, "bump uvmap".into());
            tiling(&mut add, 22, "bump");
            add(27, "bump rotation".into());
            add(28, "bump scattering".into());
            for n in 1..=4u32 {
                let g = 20 + 10 * n;
                for (i, what) in ["height", "length", "direction", "offset"]
                    .iter()
                    .enumerate()
                {
                    add(g + i as u32, format!("{n} wave {what}"));
                }
            }
        }
        "CTerrainShaderArgs" => {
            add(2, "mask uvmap".into());
            for n in 1..=5u32 {
                let g = 10 * n;
                add(g, format!("{n} layer texture"));
                add(g + 1, format!("{n} layer uvmap"));
                tiling(&mut add, g + 2, &format!("{n} layer"));
                add(g + 6, format!("{n} layer color"));
            }
            for n in 1..=2u32 {
                let g = 50 + 10 * n;
                add(g, format!("{n} shade texture"));
                add(g + 1, format!("{n} shade uvmap"));
                tiling(&mut add, g + 2, &format!("{n} shade"));
            }
        }
        // T04-078: the bump group's names are the water class's.
        "CRefractionShaderArgs" => {
            add(1, "refraction color".into());
            add(3, "distortion bias".into());
            add(11, "bump map".into());
            add(12, "bump uvmap".into());
            tiling(&mut add, 13, "bump");
            add(20, "shade mask texture".into());
            add(21, "shade mask uvmap".into());
        }
        _ => {}
    }
    out
}

/// The members every arguments class shares (`CShaderCommonParams`), by display name (`Shaders.dll`'s member table).
const COMMON: [(u32, &str); 6] = [
    (1, "blend type"),
    (2, "depth compare"),
    (5, "alpha test"),
    (6, "alpha threshold"),
    (7, "double sided"),
    (8, "full bright"),
];

/// The member a class's look cannot do without: the shade and normal-mapped base texture, the water's reflection,
/// the terrain's mask.
fn needed_texture(class: &str) -> Option<u32> {
    match class {
        "CShadeShaderArgs" | "CPixelightShaderArgs" => Some(10),
        "CWaterShaderArgs" => Some(2),
        "CTerrainShaderArgs" => Some(1),
        _ => None,
    }
}

/// Whether a constant `value` may go over member `member` of `class` (module docs).
fn takes(class: &str, member: u32, value: &Param) -> bool {
    match value {
        Param::Float(v) => v.is_finite(),
        Param::Texture(TextureRef::External(_)) => true,
        Param::Texture(TextureRef::None) => needed_texture(class) != Some(member),
        Param::Texture(TextureRef::Embedded(_)) | Param::UvMap(_) => false,
        _ => true,
    }
}

/// `config` as its look is built in `outer` (module docs).
pub(super) fn effective(config: &ShaderConfig, outer: &Frame) -> ShaderConfig {
    let mut frame = outer.clone();
    for m in &config.modifiers {
        frame.push(m);
    }
    let mut out = config.clone();
    // The curves that win an argument, with their place in the frame (they are kept in that order).
    let mut curves: Vec<(usize, Modifier)> = Vec::new();
    let is_curve = |m: &Modifier| {
        matches!(
            m.class.as_str(),
            "CFloatGraphShaderModifier" | "CGradientShaderModifier"
        )
    };
    let class = config.args_class.as_str();
    for (member, name) in arguments(class) {
        let Some((_, stored)) = out.params.iter_mut().find(|(n, _)| *n == member) else {
            // A member the file leaves out still has its name: a curve on it runs.
            if let Some((at, m)) = [Kind::Float, Kind::Colour]
                .into_iter()
                .find_map(|kind| frame.find(&name, kind))
                .filter(|(_, m)| is_curve(m))
            {
                curves.push((at, renamed(m, name)));
            }
            continue;
        };
        let kind = kind_of_param(stored);
        if kind == Kind::UvMap {
            continue;
        }
        let Some((at, m)) = frame.find(&name, kind) else {
            continue;
        };
        if is_curve(m) {
            curves.push((at, renamed(m, name)));
        } else if m.class == "CConstantShaderModifier"
            && let Some(v) = m.value.as_ref().filter(|v| takes(class, member, v))
        {
            *stored = v.clone();
        }
    }
    for (member, name) in COMMON {
        let Some((_, stored)) = out.common.iter_mut().find(|(n, _)| *n == member) else {
            continue;
        };
        if let Some(v) = frame
            .find(name, kind_of_param(stored))
            .filter(|(_, m)| m.class == "CConstantShaderModifier")
            .and_then(|(_, m)| m.value.as_ref())
            .filter(|v| takes(class, member, v))
        {
            *stored = v.clone();
        }
    }
    curves.sort_by_key(|(at, _)| *at);
    out.modifiers = curves.into_iter().map(|(_, m)| m).collect();
    out
}

/// `m` as the one modifier on the argument `name`.
fn renamed(m: &Modifier, name: String) -> Modifier {
    Modifier {
        target: name,
        source: String::new(),
        ..m.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_format_mtr::ShaderClass;

    fn constant(source: &str, target: &str, value: Param) -> Modifier {
        Modifier {
            class: "CConstantShaderModifier".into(),
            target: target.into(),
            source: source.into(),
            period: None,
            gradient: Vec::new(),
            graph: None,
            value: Some(value),
        }
    }

    fn gradient(source: &str, target: &str, colour: u32) -> Modifier {
        Modifier {
            class: "CGradientShaderModifier".into(),
            target: target.into(),
            source: source.into(),
            period: Some(2.0),
            gradient: vec![(0.0, colour)],
            graph: None,
            value: None,
        }
    }

    fn leaves(modifiers: Vec<Modifier>) -> ShaderConfig {
        ShaderConfig {
            shader: ShaderClass::Shade,
            platform_mask: 3,
            args_class: "CShadeShaderArgs".into(),
            common: vec![(1, Param::BlendType(0x1F4)), (8, Param::Bool(false))],
            params: vec![
                (1, Param::Color(0xFD80_8080)),
                (
                    10,
                    Param::Texture(TextureRef::External("Leaves.tex".into())),
                ),
                (11, Param::UvMap(3)),
                (14, Param::Float(0.0)),
            ],
            modifiers,
        }
    }

    #[test]
    fn a_constant_modifier_overwrites_its_argument() {
        // `Tree_06`'s leaves: `LeavesColor` -> `constant color`, light grey when the placement hands nothing down.
        let config = leaves(vec![constant(
            "LeavesColor",
            "constant color",
            Param::Color(0xFFBF_BFBF),
        )]);
        let own = effective(&config, &Frame::default());
        assert_eq!(own.param(1), Some(&Param::Color(0xFFBF_BFBF)));
        assert!(own.modifiers.is_empty());
    }

    #[test]
    fn a_value_handed_down_under_the_source_name_wins() {
        let config = leaves(vec![constant(
            "LeavesColor",
            "constant color",
            Param::Color(0xFFBF_BFBF),
        )]);
        let placement = Frame::of(&[
            constant("", "full bright", Param::Bool(true)),
            constant("", "LeavesColor", Param::Color(0xFF8B_877A)),
        ]);
        let mine = effective(&config, &placement);
        assert_eq!(mine.param(1), Some(&Param::Color(0xFF8B_877A)));
        assert_eq!(mine.common_param(8), Some(&Param::Bool(true)));
        // A value of another kind under the name is not taken.
        let wrong = Frame::of(&[constant("", "leavescolor", Param::Float(1.0))]);
        assert_eq!(
            effective(&config, &wrong).param(1),
            Some(&Param::Color(0xFFBF_BFBF))
        );
    }

    #[test]
    fn the_outer_value_of_an_argument_beats_the_materials_own() {
        // A palm placement's own `constant color` over a material that sets it too: the first one in wins.
        let config = leaves(vec![constant(
            "",
            "Constant Color",
            Param::Color(0xFF11_1111),
        )]);
        let placement = Frame::of(&[constant("", "constant color", Param::Color(0xFF57_5757))]);
        assert_eq!(
            effective(&config, &placement).param(1),
            Some(&Param::Color(0xFF57_5757))
        );
    }

    #[test]
    fn an_animating_value_stays_a_modifier_on_its_argument() {
        // A material's own gradient on a source name runs when nothing is handed down; a gradient the placement
        // hands down under that name runs instead.
        let config = leaves(vec![gradient("Flare_Color", "constant color", 0xFF00_00FF)]);
        let own = effective(&config, &Frame::default());
        assert_eq!(own.modifiers.len(), 1);
        assert_eq!(own.modifiers[0].target, "constant color");
        assert_eq!(own.modifiers[0].gradient, [(0.0, 0xFF00_00FF)]);
        let placement = Frame::of(&[gradient("", "flare_color", 0xFFFF_0000)]);
        let handed = effective(&config, &placement);
        assert_eq!(handed.modifiers.len(), 1);
        assert_eq!(handed.modifiers[0].gradient, [(0.0, 0xFFFF_0000)]);
        assert!(handed.modifiers[0].source.is_empty());
    }

    #[test]
    fn uv_maps_world_textures_and_a_missing_base_texture_are_not_taken() {
        let config = leaves(Vec::new());
        let placement = Frame::of(&[
            constant("", "0 uvmap", Param::UvMap(9)),
            constant("", "0 texture", Param::Texture(TextureRef::None)),
            constant("", "0 offset u", Param::Float(f32::NAN)),
        ]);
        let out = effective(&config, &placement);
        assert_eq!(out.params, config.params);
        let swapped = Frame::of(&[constant(
            "",
            "0 texture",
            Param::Texture(TextureRef::External("Palm_b.tex".into())),
        )]);
        assert_eq!(
            effective(&config, &swapped).param(10),
            Some(&Param::Texture(TextureRef::External("Palm_b.tex".into())))
        );
    }

    #[test]
    fn a_lightmap_renamed_away_hands_nothing_else_down() {
        let oven = Modifier {
            class: OVEN.into(),
            target: "3 texture".into(),
            source: String::new(),
            period: None,
            gradient: Vec::new(),
            graph: None,
            value: None,
        };
        assert!(!Frame::of(std::slice::from_ref(&oven)).hands_down_anything());
        let frame = Frame::of(&[oven, constant("", "col1", Param::Color(0xFF41_4141))]);
        assert!(frame.hands_down_anything());
        // A terrain layer's colour handed down under `col1`.
        let terrain = ShaderConfig {
            shader: ShaderClass::Terrain,
            platform_mask: 3,
            args_class: "CTerrainShaderArgs".into(),
            common: Vec::new(),
            params: vec![(16, Param::Color(0xFF6E_6E45))],
            modifiers: vec![constant("col1", "1 layer color", Param::Color(0xFF7F_7F7F))],
        };
        assert_eq!(
            effective(&terrain, &frame).param(16),
            Some(&Param::Color(0xFF41_4141))
        );
        assert_eq!(
            effective(&terrain, &Frame::default()).param(16),
            Some(&Param::Color(0xFF7F_7F7F))
        );
    }
}
