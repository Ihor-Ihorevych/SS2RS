//! Where the renderer's shaders come from (T04-033b): the text compiled into the program, or, in
//! developer mode, what [`Renderer::reload_shader`](crate::Renderer::reload_shader) read from disk.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::BTreeMap;

/// The folder the shader sources were compiled from. It exists on the machine that built the
/// program, which is where the developer mode is for.
pub const SHADER_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src");

/// Every shader of the renderer, relative to [`SHADER_DIR`].
pub const SHADER_FILES: [&str; 15] = [
    "bloom.wgsl",
    "debug_lines.wgsl",
    "flares.wgsl",
    "fxaa.wgsl",
    "gamma.wgsl",
    "particles.wgsl",
    "shader.wgsl",
    "world.wgsl",
    "world/crumbs.wgsl",
    "world/layered.wgsl",
    "world/outlines.wgsl",
    "world/passes.wgsl",
    "world/refraction.wgsl",
    "world/refraction_copy.wgsl",
    "world/water.wgsl",
];

// Per thread: a renderer is made and used on one, and tests on others keep their own.
thread_local! {
    static OVERRIDES: RefCell<BTreeMap<&'static str, String>> = const { RefCell::new(BTreeMap::new()) };
}

/// The source of the shader `file`: `embedded`, unless it was reloaded.
pub(crate) fn get(file: &str, embedded: &'static str) -> Cow<'static, str> {
    OVERRIDES.with_borrow(|o| match o.get(file) {
        Some(source) => Cow::Owned(source.clone()),
        None => Cow::Borrowed(embedded),
    })
}

/// Replace (or with `None` restore) the source of `file`; gives back what was there.
pub(crate) fn set(file: &'static str, source: Option<String>) -> Option<String> {
    OVERRIDES.with_borrow_mut(|o| match source {
        Some(source) => o.insert(file, source),
        None => o.remove(file),
    })
}

/// The line of a driver's refusal that says what is wrong: wgpu's text starts with headings and
/// the names of the calls that failed.
pub(crate) fn first_error_line(description: &str) -> &str {
    description
        .lines()
        .map(str::trim)
        .find(|l| {
            !l.is_empty()
                && !matches!(*l, "Validation Error" | "Caused by:")
                && !l.starts_with("In ")
        })
        .unwrap_or_else(|| description.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reloaded_source_wins_until_it_is_taken_back() {
        assert!(matches!(get("gamma.wgsl", "old"), Cow::Borrowed("old")));
        assert_eq!(set("gamma.wgsl", Some("new".into())), None);
        assert_eq!(get("gamma.wgsl", "old"), "new");
        assert_eq!(set("gamma.wgsl", None), Some("new".into()));
        assert_eq!(get("gamma.wgsl", "old"), "old");
    }

    #[test]
    fn the_error_line_skips_the_headings() {
        let text = "Validation Error\n\nCaused by:\n  In Device::create_shader_module, label = 'x'\n    \nShader 'x' parsing error: expected `;`\n  --> wgsl:3:1";
        assert_eq!(
            first_error_line(text),
            "Shader 'x' parsing error: expected `;`"
        );
        assert_eq!(first_error_line("plain"), "plain");
    }

    /// The list is what the developer mode watches: every file of it exists and every `.wgsl` of
    /// the renderer is in it.
    #[test]
    fn the_list_names_every_shader_file() {
        let mut found = Vec::new();
        for dir in ["", "world/"] {
            for entry in std::fs::read_dir(format!("{SHADER_DIR}/{dir}")).unwrap() {
                let name = entry.unwrap().file_name().to_string_lossy().into_owned();
                if name.ends_with(".wgsl") {
                    found.push(format!("{dir}{name}"));
                }
            }
        }
        found.sort();
        assert_eq!(found, SHADER_FILES);
    }
}
