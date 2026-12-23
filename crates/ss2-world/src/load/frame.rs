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
//! "Lightmaps"): in the frame it takes the place of the argument it is handed to, so a texture stored there is not
//! drawn: mid grey, which leaves the others as they are, stands for it (T04-137: the ivy under the platforms of
//! `2_3_branchester`, whose black cut-out picture the lightmap replaces). A config whose own modifier renames it away
//! is drawn without it ([`drops_lightmap`], T04-079).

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

    /// Whether it holds nothing at all: a placement without a modifier list draws its model's own materials.
    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The name the lightmap goes by in the frame: the first oven modifier's entry, under its target or the name a
    /// material renamed it to (T04-079).
    fn lightmap_name(&self) -> Option<&str> {
        self.entries
            .iter()
            .find(|(_, _, m)| m.class == OVEN)
            .map(|(name, _, _)| name.as_str())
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
        // T04-133: counted from 0 as the shade class (the `dm_towers` towers hand their lightmap to `2 texture`, the
        // third slot; the lava scrolls `0` and `2`, its two pictures).
        "CBlendShaderArgs" => {
            add(1, "constant color".into());
            add(2, "color map".into());
            for n in 0..4u32 {
                let g = 10 * (n + 1);
                add(g, format!("{n} texture"));
                add(g + 1, format!("{n} uvmap"));
                // The first three have two switches before their tiling.
                tiling(&mut add, if n < 3 { g + 4 } else { g + 2 }, &n.to_string());
            }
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
        // T04-142: these two by the member tables of `Shaders.dll`.
        "CSpecularShaderArgs" => {
            add(1, "diffuse gloss".into());
            add(8, "specular power".into());
            add(9, "specular color".into());
            add(10, "detail texture".into());
            add(11, "detail uvmap".into());
            tiling(&mut add, 12, "detail");
            add(20, "diffuse color".into());
            add(21, "diffuse texture".into());
            add(22, "diffuse uvmap".into());
            tiling(&mut add, 23, "diffuse");
            add(28, "diffuse rotation".into());
            add(30, "shade texture".into());
            add(31, "shade uvmap".into());
            tiling(&mut add, 32, "shade");
        }
        "CReflectionShaderArgs" => {
            add(1, "reflection color".into());
            add(2, "reflection texture".into());
            add(5, "fresnel term".into());
            add(6, "fresnel angle".into());
            add(10, "shade texture".into());
            add(11, "shade uvmap".into());
            add(12, "shade strength".into());
            tiling(&mut add, 13, "shade");
            add(20, "bump map".into());
            add(21, "bump uvmap".into());
            tiling(&mut add, 23, "bump");
            add(27, "bump strength".into());
            add(30, "height map".into());
            add(31, "height bias".into());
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
        "CShadeShaderArgs" | "CPixelightShaderArgs" | "CBlendShaderArgs" => Some(10),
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
        if m.class == OVEN {
            if !matches!(stored, Param::Texture(TextureRef::None)) {
                *stored = Param::Texture(TextureRef::External(super::MID_GREY.into()));
            }
        } else if is_curve(m) {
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

/// Whether `config`, read in `outer`, renames away the lightmap an oven modifier in `outer` hands down (T04-079). The
/// oven pushes the lightmap under a name (`3 texture`, `LightMap`, ...); a config's own modifier with that name as its
/// source renames it. Renamed to one of the config's arguments (`LightMap` to `3 texture`) it is still read; renamed
/// to any other name (`Ignore Texture`, `Null`, `3 texture` to `LightMap`) no argument finds it, and the original draws
/// that config without the lightmap. A lightmap left under the oven's name is drawn as before. `false` when `outer`
/// holds no lightmap.
pub(super) fn drops_lightmap(config: &ShaderConfig, outer: &Frame) -> bool {
    let Some(before) = outer.lightmap_name() else {
        return false;
    };
    let mut frame = outer.clone();
    for m in &config.modifiers {
        frame.push(m);
    }
    match frame.lightmap_name() {
        Some(after) if after != before => !arguments(&config.args_class)
            .iter()
            .any(|(_, name)| name == after),
        _ => false,
    }
}

/// Whether `config`, drawn as a pass of its own in `outer`, reads the lightmap an oven modifier in `outer` hands down
/// (T04-142): the name it goes by once the config's own modifiers have run is one of the config's shade textures. Under
/// any other name (`3 texture` for a specular config) the original's argument does not find it.
pub(super) fn takes_lightmap(config: &ShaderConfig, outer: &Frame) -> bool {
    if outer.lightmap_name().is_none() {
        return false;
    }
    let mut frame = outer.clone();
    for m in &config.modifiers {
        frame.push(m);
    }
    let Some(name) = frame.lightmap_name() else {
        return false;
    };
    match config.args_class.as_str() {
        "CSpecularShaderArgs" | "CReflectionShaderArgs" => name == "shade texture",
        "CShadeShaderArgs" | "CBlendShaderArgs" => {
            ["0 texture", "1 texture", "2 texture", "3 texture"].contains(&name)
        }
        _ => false,
    }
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

    /// T04-137: the ivy under the platforms of `2_3_branchester`.
    #[test]
    fn a_lightmap_takes_the_place_of_the_texture_it_is_handed_to() {
        let config = leaves(Vec::new());
        let grey = Param::Texture(TextureRef::External(super::super::MID_GREY.into()));
        let lit = effective(&config, &Frame::of(&[oven("0 texture")]));
        assert_eq!(lit.param(10), Some(&grey));
        // One handed to another slot leaves the texture, and an empty slot stays empty.
        let other = effective(&config, &Frame::of(&[oven("3 texture")]));
        assert_eq!(other.param(10), config.param(10));
        let mut empty = config.clone();
        empty.params[1].1 = Param::Texture(TextureRef::None);
        let still = effective(&empty, &Frame::of(&[oven("0 texture")]));
        assert_eq!(still.param(10), empty.param(10));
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

    fn oven(target: &str) -> Modifier {
        Modifier {
            class: OVEN.into(),
            target: target.into(),
            source: String::new(),
            period: None,
            gradient: Vec::new(),
            graph: None,
            value: None,
        }
    }

    #[test]
    fn a_lightmap_changes_no_argument() {
        let oven = oven("3 texture");
        assert!(!Frame::of(std::slice::from_ref(&oven)).is_empty());
        assert!(Frame::of(&[]).is_empty());
        let config = leaves(Vec::new());
        assert_eq!(
            effective(&config, &Frame::of(std::slice::from_ref(&oven))),
            config
        );
        let frame = Frame::of(&[oven, constant("", "col1", Param::Color(0xFF41_4141))]);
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

    #[test]
    fn a_pass_takes_the_lightmap_under_the_name_of_its_shade_texture() {
        let of = |class: &str, modifiers| ShaderConfig {
            args_class: class.into(),
            params: Vec::new(),
            ..leaves(modifiers)
        };
        let shiny = |modifiers| of("CSpecularShaderArgs", modifiers);
        let under = |name| Frame::of(&[oven(name)]);
        assert!(takes_lightmap(&shiny(Vec::new()), &under("shade texture")));
        assert!(!takes_lightmap(&shiny(Vec::new()), &under("3 texture")));
        assert!(!takes_lightmap(&shiny(Vec::new()), &Frame::default()));
        // Its own modifier may bring it there.
        let brings = shiny(vec![constant(
            "3 texture",
            "shade texture",
            Param::Texture(TextureRef::None),
        )]);
        assert!(takes_lightmap(&brings, &under("3 texture")));
        assert!(!drops_lightmap(&brings, &under("3 texture")));
        let mirror = of("CReflectionShaderArgs", Vec::new());
        assert!(takes_lightmap(&mirror, &under("shade texture")));
        // A shade config over them counts its textures.
        let shade = leaves(Vec::new());
        assert!(takes_lightmap(&shade, &under("3 texture")));
        assert!(!takes_lightmap(&shade, &under("shade texture")));
        let bumped = of("CPixelightShaderArgs", Vec::new());
        assert!(!takes_lightmap(&bumped, &under("3 texture")));
    }

    #[test]
    fn a_material_that_renames_the_lightmap_away_is_drawn_without_it() {
        // A lamp's glowing part: `3 texture` -> `Ignore Texture`, whatever its constant holds.
        let ignore = leaves(vec![constant(
            "3 texture",
            "Ignore Texture",
            Param::Texture(TextureRef::None),
        )]);
        let lit = Frame::of(&[
            constant("", "full bright", Param::Bool(true)),
            oven("3 texture"),
        ]);
        assert!(drops_lightmap(&ignore, &lit));
        // Without a lightmap in the frame there is nothing to drop; a plain material keeps it.
        assert!(!drops_lightmap(&ignore, &Frame::default()));
        assert!(!drops_lightmap(&leaves(Vec::new()), &lit));
        // A rename of another name leaves the lightmap where the oven put it.
        let other = leaves(vec![constant(
            "2 texture",
            "Null",
            Param::Texture(TextureRef::None),
        )]);
        assert!(!drops_lightmap(&other, &lit));
        assert!(drops_lightmap(&other, &Frame::of(&[oven("2 texture")])));
        // Names match without regard to case; only a value of the lightmap's kind is renamed.
        let upper = leaves(vec![constant(
            "3 Texture",
            "Null",
            Param::Texture(TextureRef::None),
        )]);
        assert!(drops_lightmap(&upper, &lit));
        let colour = leaves(vec![constant("3 texture", "Null", Param::Color(0))]);
        assert!(!drops_lightmap(&colour, &lit));
        // A lightmap handed down under another name and renamed to the argument that reads it still reaches it; the
        // same material under an oven that already uses that name keeps it too.
        let takes = leaves(vec![constant(
            "LightMap",
            "3 texture",
            Param::Texture(TextureRef::None),
        )]);
        assert!(!drops_lightmap(&takes, &Frame::of(&[oven("LightMap")])));
        assert!(!drops_lightmap(&takes, &lit));
        // The other way round, the shade argument no longer finds it.
        let swapped = leaves(vec![constant(
            "3 texture",
            "LightMap",
            Param::Texture(TextureRef::None),
        )]);
        assert!(drops_lightmap(&swapped, &lit));
        // The rest of the frame is read as before.
        assert_eq!(
            effective(&ignore, &lit).common_param(8),
            Some(&Param::Bool(true))
        );
    }
}
