//! Every WGSL shader of the renderer passes naga's validation and translates for the three back ends the game runs on (T05-009):
//! SPIR-V for Vulkan, MSL for Metal and HLSL for Direct3D 12. No adapter is needed, so it runs on every machine and in CI.
//!
//! A shader is checked **in the form the renderer gives the device**: the only one edited in code before use is the flares' (its
//! depth texture is multisampled when the world's targets are), and both forms are listed. A new `.wgsl` file that is not in
//! [`shaders`] fails `every_wgsl_file_is_checked`, so a shader cannot be added without being checked.
//!
//! Validation uses no optional capabilities (the strictest set): the renderer asks the device for none of the features a shader
//! would need, so a shader that wants one would fail on a device without it.

use std::path::{Path, PathBuf};

use naga::back::{hlsl, msl, spv};
use naga::valid::{Capabilities, ModuleInfo, ValidationFlags, Validator};
use ss2_render_api::particles::ParticleBlend;

/// One shader as the renderer builds it: the source the device gets and each set of pipeline constants it is built with
/// (`override` values; the empty set when it has none).
struct Shader {
    name: &'static str,
    source: String,
    constants: Vec<Vec<(&'static str, f64)>>,
}

/// The name of each shader, its source as the renderer hands it to `create_shader_module` and the constants it is used with.
fn shaders() -> Vec<Shader> {
    let plain = |name: &'static str, source: &str| Shader {
        name,
        source: source.to_string(),
        constants: vec![Vec::new()],
    };
    // `A2C` is set on the fragment stage of a multisampled target and left at its default otherwise
    // (`world::coverage_options`).
    let a2c = |name: &'static str, source: &str| Shader {
        constants: vec![Vec::new(), vec![("A2C", 1.0)]],
        ..plain(name, source)
    };
    // `FOG_TOWARDS` is set per blend mode (`world::fog_neutral`).
    let fog: Vec<Vec<(&'static str, f64)>> = ParticleBlend::ALL
        .iter()
        .map(|&b| vec![("FOG_TOWARDS", f64::from(crate::world::fog_neutral(b)))])
        .collect();
    vec![
        plain("bloom.wgsl", include_str!("bloom.wgsl")),
        plain("debug_lines.wgsl", include_str!("debug_lines.wgsl")),
        Shader {
            name: "flares.wgsl (one sample)",
            source: crate::flares::wgsl(false),
            constants: vec![Vec::new()],
        },
        Shader {
            name: "flares.wgsl (multisampled)",
            source: crate::flares::wgsl(true),
            constants: vec![Vec::new()],
        },
        plain("fxaa.wgsl", include_str!("fxaa.wgsl")),
        plain("gamma.wgsl", include_str!("gamma.wgsl")),
        Shader {
            constants: fog,
            ..plain("particles.wgsl", include_str!("particles.wgsl"))
        },
        plain("shader.wgsl", include_str!("shader.wgsl")),
        a2c("world.wgsl", include_str!("world.wgsl")),
        a2c("world/crumbs.wgsl", include_str!("world/crumbs.wgsl")),
        plain("world/layered.wgsl", include_str!("world/layered.wgsl")),
        plain("world/outlines.wgsl", include_str!("world/outlines.wgsl")),
        plain("world/passes.wgsl", include_str!("world/passes.wgsl")),
        plain(
            "world/refraction.wgsl",
            include_str!("world/refraction.wgsl"),
        ),
        plain(
            "world/refraction_copy.wgsl",
            include_str!("world/refraction_copy.wgsl"),
        ),
        plain("world/water.wgsl", include_str!("world/water.wgsl")),
    ]
}

/// The Metal Shading Language version checked: 2.3, what macOS 11 (the first with Apple silicon) and iOS 14 give (the
/// renderer asks for the newest the system has; `@invariant` positions need 2.1 or later).
const MSL_VERSION: (u8, u8) = (2, 3);

/// `source` parsed and validated, or what is wrong with it.
fn validated(name: &str, source: &str) -> Result<(naga::Module, ModuleInfo), String> {
    let module = naga::front::wgsl::parse_str(source)
        .map_err(|e| format!("{name}: does not parse: {}", e.emit_to_string(source)))?;
    let info = Validator::new(ValidationFlags::all(), Capabilities::empty())
        .validate(&module)
        .map_err(|e| format!("{name}: does not validate: {}", e.emit_to_string(source)))?;
    Ok((module, info))
}

/// The three translations of one validated shader, each an error text when the back end refuses it.
fn translated(name: &str, module: &naga::Module, info: &ModuleInfo) -> Vec<String> {
    let mut problems = Vec::new();
    // Vulkan.
    match spv::write_vec(module, info, &spv::Options::default(), None) {
        Ok(words) if words.first() == Some(&0x0723_0203) => {}
        Ok(_) => problems.push(format!("{name}: SPIR-V without its magic number")),
        Err(e) => problems.push(format!("{name}: SPIR-V: {e}")),
    }
    // Metal.
    let options = msl::Options {
        lang_version: MSL_VERSION,
        ..msl::Options::default()
    };
    match msl::write_string(module, info, &options, &msl::PipelineOptions::default()) {
        Ok((text, _)) if text.contains("metal_stdlib") => {}
        Ok(_) => problems.push(format!("{name}: MSL without its header")),
        Err(e) => problems.push(format!("{name}: MSL: {e}")),
    }
    // Direct3D 12.
    let mut text = String::new();
    let options = hlsl::Options::default();
    let pipeline = hlsl::PipelineOptions::default();
    match hlsl::Writer::new(&mut text, &options, &pipeline).write(module, info, None) {
        Ok(_) if !text.is_empty() => {}
        Ok(_) => problems.push(format!("{name}: HLSL is empty")),
        Err(e) => problems.push(format!("{name}: HLSL: {e}")),
    }
    problems
}

#[test]
fn every_shader_validates_and_translates_for_vulkan_metal_and_direct3d_12() {
    let mut problems = Vec::new();
    for shader in shaders() {
        let name = shader.name;
        let (module, info) = match validated(name, &shader.source) {
            Ok(checked) => checked,
            Err(e) => {
                problems.push(e);
                continue;
            }
        };
        assert!(!module.entry_points.is_empty(), "{name} has no entry point");
        for set in &shader.constants {
            // The shader as one pipeline builds it: its `override`s given the pipeline's values.
            let mut given = naga::back::PipelineConstants::default();
            for (key, value) in set {
                given.insert((*key).to_string(), *value);
            }
            let label = format!("{name} {set:?}");
            match naga::back::pipeline_constants::process_overrides(&module, &info, None, &given) {
                Ok((module, info)) => problems.extend(translated(&label, &module, &info)),
                Err(e) => problems.push(format!("{label}: overrides: {e}")),
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Every `.wgsl` file under `src` is in the list above.
#[test]
fn every_wgsl_file_is_checked() {
    fn find(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                find(&path, out);
            } else if path.extension().is_some_and(|e| e == "wgsl") {
                out.push(path);
            }
        }
    }
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    find(&src, &mut files);
    assert!(files.len() >= 14, "found only {files:?}");
    let listed: Vec<String> = shaders()
        .into_iter()
        .map(|s| s.name.split(' ').next().unwrap().to_string())
        .collect();
    for file in files {
        let relative = file
            .strip_prefix(&src)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        assert!(
            listed.contains(&relative),
            "{relative} is not checked: add it to `shaders()`"
        );
    }
}

/// The check can fail: a shader with a type error is refused, so a pass above means something.
#[test]
fn a_broken_shader_is_refused() {
    let broken = "@fragment fn fs() -> @location(0) vec4<f32> { return 1.0; }";
    let error = validated("broken", broken).unwrap_err();
    assert!(error.contains("broken"), "{error}");
    let unknown = "@fragment fn fs() -> @location(0) vec4<f32> { return nothing; }";
    assert!(validated("unknown", unknown).is_err());
}
