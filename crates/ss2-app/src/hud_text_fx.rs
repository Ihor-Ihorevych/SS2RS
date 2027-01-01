//! The HUD's text effect files (`*.tfx`, T10-058): read through the VFS and turned into the types `ss2-ui` draws
//! from (`ss2_ui::hud::textfx`). A file that cannot be read leaves its line on the HUD's stand-in fade.

use ss2_format_fx::graph::{Graph, GraphKind};
use ss2_format_fx::tfx::{LetterEffectKind, TextEffectConfiguration, TextEffectKind};
use ss2_ui::hud::TextEffects;
use ss2_ui::hud::textfx::{
    Curve, CurveKind, FxFont, LetterKind, LetterPart, Part, PartKind, Side, TextFx,
};
use ss2_vfs::{Vfs, VfsPath};

use crate::hud_assets::{MESSAGE_FONT, NUMBER_FONT, font_line};

const DIR: &str = "content/serioussam2/misc/texteffects";

/// Read the effect files of the pickup line, the extra life message, the left weapon's choice and the three conversation lines.
pub(crate) fn load(vfs: &dyn Vfs) -> TextEffects {
    let read = |name: &str| read_file(vfs, &format!("{DIR}/{name}.tfx"));
    TextEffects {
        pickup: read("itempicked"),
        extra_life: read("extralife"),
        choose_left: read("changeleftweapon"),
        player: read("playerconversation"),
        puppet: read("puppetconversation"),
        netricsa: read("netricsaconversation"),
    }
}

fn read_file(vfs: &dyn Vfs, path: &str) -> Option<TextFx> {
    let bytes = VfsPath::new(path).ok().and_then(|p| vfs.read(&p).ok());
    let Some(bytes) = bytes else {
        tracing::warn!("text effect {path} not found, the HUD's stand-in fade is used");
        return None;
    };
    match TextEffectConfiguration::from_bytes(&bytes) {
        Ok(cfg) => {
            let mut fx = convert(&cfg);
            fx.scale *= font_share(vfs, cfg.font.font.as_deref(), fx.font);
            Some(fx)
        }
        Err(e) => {
            tracing::warn!("text effect {path} not read: {e}");
            None
        }
    }
}

/// How large the letters of the font file a configuration names are against those the HUD writes it with. The file's scale
/// is for its own font, and a game without its patches, or a mod, names another one (T10-220).
fn font_share(vfs: &dyn Vfs, named: Option<&str>, font: FxFont) -> f32 {
    let drawn = match font {
        FxFont::Numbers => NUMBER_FONT,
        FxFont::Messages => MESSAGE_FONT,
    };
    let named = named.unwrap_or("").replace('\\', "/");
    if named.is_empty() || named.eq_ignore_ascii_case(drawn.path) {
        return 1.0;
    }
    let Some(line) = font_line(vfs, &named) else {
        return 1.0;
    };
    line as f32 / font_line(vfs, drawn.path).unwrap_or(drawn.line) as f32
}

fn rgba(c: u32) -> [f32; 4] {
    let ch = |shift: u32| ((c >> shift) & 0xFF) as f32 / 255.0;
    [ch(16), ch(8), ch(0), ch(24)]
}

fn curve(g: Option<&Graph>) -> Curve {
    let Some(g) = g else {
        return Curve::constant(0.0);
    };
    let kind = match g.kind {
        GraphKind::Value | GraphKind::Random => CurveKind::Value,
        GraphKind::Linear => CurveKind::Linear,
        GraphKind::Sine => CurveKind::Sine,
        GraphKind::StepUp | GraphKind::StepDown => CurveKind::Step,
    };
    Curve {
        kind,
        points: g.points.iter().map(|p| (p.x, p.y)).collect(),
        x_stretch: g.common.member_8,
        y_stretch: g.common.member_7,
    }
}

fn curves(graphs: &[Option<Graph>; 4]) -> [Curve; 4] {
    std::array::from_fn(|i| curve(graphs[i].as_ref()))
}

/// The configuration as the HUD draws it.
pub(crate) fn convert(cfg: &TextEffectConfiguration) -> TextFx {
    let mut parts = Vec::new();
    for e in cfg.effects.iter().filter(|e| e.base.enabled) {
        let kind = match &e.kind {
            TextEffectKind::Blend { from, to } => PartKind::Blend {
                from: rgba(*from),
                to: rgba(*to),
            },
            TextEffectKind::Stretch { values } => PartKind::Stretch(*values),
            TextEffectKind::Move { offset } => PartKind::Move(*offset),
        };
        parts.push(Part {
            kind,
            curves: curves(&e.base.graphs),
        });
    }
    let letters = cfg
        .letter_effects
        .iter()
        .filter(|e| e.base.enabled)
        .map(|e| LetterPart {
            delay: e.letter_delay,
            kind: match &e.kind {
                LetterEffectKind::Size { values } => LetterKind::Size(*values),
                LetterEffectKind::ScreenOffsetAppear { side, .. } => {
                    LetterKind::Appear(match side {
                        0 => Side::Top,
                        1 => Side::Bottom,
                        2 => Side::Left,
                        3 => Side::Right,
                        _ => Side::Random,
                    })
                }
                LetterEffectKind::Rotate { from, to } => LetterKind::Turn([*from, *to]),
            },
            curves: curves(&e.base.graphs),
        })
        .collect();
    let font = cfg.font.font.as_deref().unwrap_or("").to_ascii_lowercase();
    TextFx {
        timing: cfg.timing,
        position: (cfg.position[0], cfg.position[1]),
        box_width: cfg.box_size[0],
        font: if font.contains("zurich") {
            FxFont::Numbers
        } else {
            FxFont::Messages
        },
        scale: cfg.font.members_4_to_7[2],
        color: rgba(cfg.font.color),
        shadow: rgba(cfg.font.shadow_color),
        background: rgba(cfg.background_color),
        parts,
        letters,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Data-gated: the pickup line's file makes the original's 2.9 second line at (320, 300) in the numbers' font, and
    /// the conversation files make plain lines.
    #[test]
    fn the_install_text_effects_are_read() {
        let dir = ss2_testkit::require_game_data!();
        let game = crate::level_session::GameData::open(&dir).expect("the install mounts");
        let fx = load(game.vfs());
        let pickup = fx.pickup.expect("itempicked.tfx");
        assert!((pickup.duration() - 2.9).abs() < 1e-4);
        assert_eq!(pickup.position, (320.0, 300.0));
        assert_eq!(pickup.font, FxFont::Numbers);
        // It grows from nothing, is fully there while held, and fades out at the end.
        let start = pickup.at(0.0, false).unwrap().stretch;
        assert!(start.iter().all(|s| (0.0..0.01).contains(s)), "{start:?}");
        let held = pickup.at(1.8, false).unwrap();
        assert_eq!(held.color[3], 1.0);
        assert_eq!(held.position, (320.0, 300.0));
        assert!(pickup.at(2.9, false).unwrap().color[3] < 1e-4);
        // The ripple: a size effect with a delay, and the letters' own growth without one.
        let delays: Vec<f32> = pickup.letters.iter().map(|l| l.delay).collect();
        assert_eq!(delays, [0.02, 0.0]);
        let extra = fx.extra_life.expect("extralife.tfx");
        assert!(extra.duration() > 0.0 && extra.letters.is_empty());
        for conversation in [fx.player, fx.puppet, fx.netricsa] {
            let c = conversation.expect("a conversation file");
            assert!(c.parts.is_empty());
            assert_eq!(c.position, (320.0, 386.0));
            assert!(c.background[3] > 0.0);
        }
    }

    /// Data-gated, and only with the Renovation mod in the install: its left weapon's line is read, turning letters
    /// and all (T10-219). The mod hides it: no size, and a place below the screen.
    #[test]
    fn the_renovation_mods_turning_letters_are_read() {
        let dir = ss2_testkit::require_game_data!();
        let choice = crate::mod_choice::ModChoiceInput {
            command_line: Some(vec!["Sam2Renovation".to_owned()]),
            ..Default::default()
        };
        let game = crate::level_session::GameData::open_with_mods(&dir, &choice)
            .expect("the install mounts");
        if game.mods().active.is_empty() {
            eprintln!("skipped: the install has no Renovation mod");
            return;
        }
        let choose = load(game.vfs()).choose_left.expect("changeleftweapon.tfx");
        let turns = |l: &LetterPart| matches!(l.kind, LetterKind::Turn([from, to]) if from != to);
        assert!(choose.letters.iter().any(turns), "{:?}", choose.letters);
        assert_eq!(choose.scale, 0.0);
    }

    /// Data-gated: the left weapon's line is read with its letters' effects.
    #[test]
    fn the_left_weapon_choice_has_its_effect() {
        let dir = ss2_testkit::require_game_data!();
        let game = crate::level_session::GameData::open(&dir).expect("the install mounts");
        let choose = load(game.vfs()).choose_left.expect("changeleftweapon.tfx");
        assert!(choose.duration() > 0.0 && !choose.letters.is_empty());
        assert!(choose.at(0.5, false).is_some());
    }
}
