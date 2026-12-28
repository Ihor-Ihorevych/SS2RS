//! Unit tests of the coordinates a material's configs are drawn on (T04-154): the parts laid over a surface, a layer
//! without a UV map, the second coordinates of the specular, reflection and normal-mapped programs, and the modifiers
//! of the first two. Synthetic materials only (no game data).

use ss2_format_bmf::MaterialRef;
use ss2_format_mtr::{Modifier, PhysicalMaterial, ShaderClass};
use ss2_vfs::MemoryVfs;

use super::*;

/// The class of the shade program's arguments, and its blend types "none" and "add".
const SHADE: &str = "CShadeShaderArgs";
const NONE: u32 = 500;
const ADD: u32 = 503;

fn tex(path: &str) -> Param {
    Param::Texture(TextureRef::External(path.into()))
}

fn config(class: &str, blend: u32, params: Vec<(u32, Param)>) -> ShaderConfig {
    ShaderConfig {
        shader: match class {
            "CSpecularShaderArgs" => ShaderClass::Specular,
            "CReflectionShaderArgs" => ShaderClass::Reflection,
            "CPixelightShaderArgs" => ShaderClass::PolyBump,
            _ => ShaderClass::Shade,
        },
        platform_mask: 3,
        args_class: class.into(),
        common: vec![(1, Param::BlendType(blend))],
        params,
        modifiers: Vec::new(),
    }
}

/// A shade config of the texture `name` on the UV map `map`.
fn painted(name: &str, map: u32, blend: u32) -> ShaderConfig {
    config(SHADE, blend, vec![(10, tex(name)), (11, Param::UvMap(map))])
}

fn preset(configs: Vec<ShaderConfig>) -> Material {
    Material {
        id: 4,
        configs,
        physical: PhysicalMaterial::None,
    }
}

/// A triangle whose UV maps are 1 to 4, each vertex of map `m` at `(m, vertex)`.
fn surface() -> Surface {
    let map = |m: u8| (0..3u8).map(|v| [f32::from(m), f32::from(v)]).collect();
    Surface {
        indices: vec![0, 1, 2],
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        normals: vec![[0.0, 1.0, 0.0]; 3],
        tangents: None,
        uv_sets: (1..=4).map(map).collect(),
        uv_map_ids: vec![1, 2, 3, 4],
        uv_map_names: Vec::new(),
        bone_weights: None,
        bone_indices: None,
        bone_palette: Vec::new(),
        material: MaterialRef::None,
        name: String::new(),
        master: None,
        morphs: Vec::new(),
        broken_morphs: Vec::new(),
    }
}

/// The parts [`surface`] is drawn as in `material`.
fn parts(loader: &mut Loader<'_>, material: Material) -> Vec<ModelPart> {
    let (parts, left_out) = loader.parts(&[surface()], &[Some(material)], None);
    assert!(left_out.is_empty(), "{left_out:?}");
    parts
}

/// The UV map of [`surface`] a part's own coordinates are.
fn own_map(part: &ModelPart) -> f32 {
    part.mesh.vertices[0].uv[0]
}

/// The file names of the textures of a part's passes, in their order.
fn pass_textures<'l>(loader: &'l Loader<'_>, part: &ModelPart) -> Vec<&'l str> {
    loader.materials[part.material as usize]
        .passes
        .iter()
        .filter_map(|p| Some(loader.texture_paths[p.texture? as usize].as_str()))
        .collect()
}

/// The flames along a lava shore: a later config whose own texture is on another UV map than the first one's is a part
/// of its own over the surface, and so are those after it that need other coordinates again; the order of the preset is
/// kept.
#[test]
fn a_config_on_other_coordinates_is_a_part_laid_over_the_surface() {
    let vfs = MemoryVfs::new();
    let mut loader = Loader::new(&vfs);
    let material = preset(vec![
        painted("rock.tex", 1, NONE),
        painted("moss.tex", 1, ADD),
        painted("flames.tex", 2, ADD),
        painted("glow.tex", 2, ADD),
        painted("dust.tex", 1, ADD),
    ]);
    let parts = parts(&mut loader, material);
    let seen: Vec<_> = parts
        .iter()
        .map(|p| (own_map(p), pass_textures(&loader, p)))
        .collect();
    assert_eq!(
        seen,
        [
            (1.0, vec!["moss.tex"]),
            (2.0, vec!["flames.tex", "glow.tex"]),
            (1.0, vec!["dust.tex"]),
        ]
    );
    for part in &parts[1..] {
        assert_eq!(part.mesh.vertices.len(), 3);
        let over = &loader.materials[part.material as usize];
        over.validate().unwrap();
        assert!(over.passes[0].replaces_base && !over.passes[0].lightmapped);
        assert_eq!(over.passes[0].program.blend(), ParticleBlend::from_gfu(ADD));
        // Whoever draws no passes draws nothing of it.
        assert_eq!((over.base_texture, over.base_color[3]), (None, 0.0));
        assert_eq!(over.alpha, AlphaMode::Blend);
    }
}

/// A surface of an animated model is laid over in the same way, and a preset on one map stays one material.
#[test]
fn an_animated_surface_has_the_parts_laid_over_it_too() {
    let vfs = MemoryVfs::new();
    let mut loader = Loader::new(&vfs);
    let two = preset(vec![
        painted("wing.tex", 1, NONE),
        painted("glow.tex", 2, ADD),
    ]);
    let maps: Vec<_> = loader
        .skinned_materials(Some(&two))
        .iter()
        .map(|d| d.uv_map)
        .collect();
    assert_eq!(maps, [Some(1), Some(2)]);
    let one = preset(vec![
        painted("wing.tex", 1, NONE),
        painted("glow.tex", 1, ADD),
    ]);
    assert_eq!(loader.skinned_materials(Some(&one)).len(), 1);
}

/// The lit windows of a tower: a glow after a reflection config finds its shade texture's own coordinates.
#[test]
fn a_shade_config_after_a_reflection_reads_its_layer_on_the_second_coordinates() {
    let vfs = MemoryVfs::new();
    let mut loader = Loader::new(&vfs);
    let mut glow = painted("glow.tex", 1, ADD);
    glow.params
        .extend([(20, tex("windows.tex")), (21, Param::UvMap(3))]);
    let material = preset(vec![
        config(
            "CReflectionShaderArgs",
            NONE,
            vec![
                (2, tex("cube.tex")),
                (20, tex("bump.tex")),
                (21, Param::UvMap(1)),
            ],
        ),
        glow,
    ]);
    let parts = parts(&mut loader, material);
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0].mask_uvs.as_ref().unwrap()[0][0], 3.0);
    let passes = &loader.materials[parts[0].material as usize].passes;
    let PassProgram::Shade(look) = &passes[1].program else {
        panic!("a shade pass: {passes:?}");
    };
    assert!(look.shades[0].is_some() && look.second_uv[0]);
}

/// A layer whose UV map id is 0 is on no map: the original multiplies by it all the same, read at the vertices' own
/// positions (a plain white one makes the surface twice as bright).
#[test]
fn a_layer_on_no_map_is_kept_and_read_at_the_positions() {
    let vfs = MemoryVfs::new();
    let mut loader = Loader::new(&vfs);
    let mut fire = painted("fire.tex", 1, NONE);
    fire.params
        .extend([(20, tex("white.tex")), (21, Param::UvMap(0))]);
    let parts = parts(&mut loader, preset(vec![fire]));
    assert_eq!(
        parts[0].mask_uvs.as_deref(),
        Some(&[[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]][..])
    );
    let look = loader.materials[parts[0].material as usize]
        .shade
        .as_ref()
        .unwrap();
    assert!(look.shades[0].is_some() && look.second_uv[0]);
}

/// A specular config's detail map, a reflection's shade map and a normal map may be on another UV map than the
/// config's first texture (the bones of the wasteland, the machines of the compound): the part's second coordinates.
#[test]
fn a_program_reads_its_map_on_the_second_coordinates() {
    let vfs = MemoryVfs::new();
    let mut loader = Loader::new(&vfs);
    let shiny = |detail: u32, shade: u32| {
        config(
            "CSpecularShaderArgs",
            NONE,
            vec![
                (10, tex("detail.tex")),
                (11, Param::UvMap(detail)),
                (21, tex("bone.tex")),
                (22, Param::UvMap(1)),
                (30, tex("shade.tex")),
                (31, Param::UvMap(shade)),
            ],
        )
    };
    let program = |loader: &Loader<'_>, part: &ModelPart| {
        loader.materials[part.material as usize].passes[0]
            .program
            .clone()
    };
    let drawn = parts(&mut loader, preset(vec![shiny(2, 1)]));
    assert_eq!((own_map(&drawn[0]), drawn.len()), (1.0, 1));
    assert_eq!(drawn[0].mask_uvs.as_ref().unwrap()[0][0], 2.0);
    let PassProgram::Specular(s) = program(&loader, &drawn[0]) else {
        panic!("a specular pass");
    };
    assert!(s.detail.unwrap().second_uv && !s.shade.unwrap().second_uv);
    // All on one map: no second coordinates.
    let drawn = parts(&mut loader, preset(vec![shiny(1, 1)]));
    assert!(drawn[0].mask_uvs.is_none());

    let mirror = config(
        "CReflectionShaderArgs",
        ADD,
        vec![
            (2, tex("cube.tex")),
            (10, tex("shade.tex")),
            (11, Param::UvMap(3)),
            (20, tex("bump.tex")),
            (21, Param::UvMap(1)),
        ],
    );
    let bumpy = config(
        "CPixelightShaderArgs",
        ADD,
        vec![
            (10, tex("skin.tex")),
            (11, Param::UvMap(1)),
            (20, tex("normals.tex")),
            (21, Param::UvMap(3)),
            (30, tex("height.tex")),
        ],
    );
    // As later configs, on the one second set they share.
    let drawn = parts(
        &mut loader,
        preset(vec![
            painted("body.tex", 1, NONE),
            mirror.clone(),
            bumpy.clone(),
        ]),
    );
    assert_eq!(drawn.len(), 1);
    assert_eq!(drawn[0].mask_uvs.as_ref().unwrap()[0][0], 3.0);
    let passes = &loader.materials[drawn[0].material as usize].passes;
    let (PassProgram::Reflection(r), PassProgram::NormalMapped(n)) =
        (&passes[0].program, &passes[1].program)
    else {
        panic!("a reflection and a normal-mapped pass: {passes:?}");
    };
    assert!(r.shade.unwrap().second_uv && !r.bump.unwrap().second_uv);
    assert!(n.normal.unwrap().second_uv && n.height.is_none());
    // One that needs another second set than the ones before it is laid over them.
    let drawn = parts(
        &mut loader,
        preset(vec![painted("body.tex", 1, NONE), mirror, shiny(2, 1)]),
    );
    let seconds: Vec<_> = drawn
        .iter()
        .map(|p| (own_map(p), p.mask_uvs.as_ref().unwrap()[0][0]))
        .collect();
    assert_eq!(seconds, [(1.0, 3.0), (1.0, 2.0)]);
}

/// What a placement hands down reaches a part laid over the surface (T04-077).
#[test]
fn a_placement_s_value_reaches_a_part_laid_over() {
    let vfs = MemoryVfs::new();
    let mut loader = Loader::new(&vfs);
    let constant = |source: &str, target: &str, colour| Modifier {
        class: "CConstantShaderModifier".into(),
        target: target.into(),
        source: source.into(),
        period: None,
        gradient: Vec::new(),
        graph: None,
        value: Some(Param::Color(colour)),
    };
    let mut glow = painted("glow.tex", 2, ADD);
    glow.params.push((1, Param::Color(0xFF7F_7F7F)));
    glow.modifiers = vec![constant("GlowColor", "constant color", 0xFF10_1010)];
    let parts = parts(
        &mut loader,
        preset(vec![painted("wall.tex", 1, NONE), glow]),
    );
    let own: Vec<u32> = parts.iter().map(|p| p.material).collect();
    let handed = Frame::of(&[constant("", "GlowColor", 0xFFFF_0000)]);
    let set = loader.placement_materials(&own, &handed).unwrap();
    assert_eq!(set[0], own[0], "the wall has no such value");
    let colour = |id: u32| match &loader.materials[id as usize].passes[0].program {
        PassProgram::Shade(s) => s.colour,
        other => panic!("a shade pass, not {other:?}"),
    };
    assert_eq!(colour(own[1])[0], 16.0 / 255.0);
    assert_eq!(colour(set[1]), [1.0, 0.0, 0.0, 1.0]);
    assert!(loader.materials[set[1] as usize].passes[0].replaces_base);
}

/// A conveyor's belt and a swamp's ripples: the modifiers of a specular and a reflection config move their maps.
#[test]
fn a_specular_and_a_reflection_config_keep_their_modifiers() {
    let offset = |layer, axis| Some(ShadeTarget::Offset { layer, axis });
    assert_eq!(
        specular_target("Diffuse offset U"),
        offset(ShadeLayer::Base, 0)
    );
    assert_eq!(
        specular_target("detail offset u"),
        offset(ShadeLayer::Shade(0), 0)
    );
    assert_eq!(
        specular_target("shade offset V"),
        offset(ShadeLayer::Shade(1), 1)
    );
    assert_eq!(specular_target("diffuse color"), Some(ShadeTarget::Colour));
    assert_eq!(
        specular_target("diffuse rotation"),
        Some(ShadeTarget::Rotation)
    );
    assert_eq!(specular_target("detail rotation"), None);
    assert_eq!(specular_target("specular color"), None);
    assert_eq!(
        reflection_target("bump offset v"),
        offset(ShadeLayer::Shade(0), 1)
    );
    assert_eq!(
        reflection_target("reflection color"),
        Some(ShadeTarget::Colour)
    );

    let vfs = MemoryVfs::new();
    let mut loader = Loader::new(&vfs);
    let mut blinking = config(
        "CReflectionShaderArgs",
        NONE,
        vec![
            (2, tex("cube.tex")),
            (20, tex("bump.tex")),
            (21, Param::UvMap(1)),
        ],
    );
    blinking.modifiers = vec![Modifier {
        class: "CGradientShaderModifier".into(),
        target: "reflection color".into(),
        source: String::new(),
        period: Some(2.0),
        gradient: vec![(0.0, 0xFF00_0000), (1.0, 0xFFFF_FFFF)],
        graph: None,
        value: None,
    }];
    let drawn = parts(&mut loader, preset(vec![blinking]));
    let pass = &loader.materials[drawn[0].material as usize].passes[0];
    let PassProgram::Reflection(r) = &pass.program else {
        panic!("a reflection pass: {pass:?}");
    };
    let tracks = &r.animation.as_ref().unwrap().tracks;
    assert_eq!(tracks.len(), 1);
    assert_eq!(
        (tracks[0].target, tracks[0].period),
        (ShadeTarget::Colour, 2.0)
    );
}
