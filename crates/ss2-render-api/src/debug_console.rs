//! The `r_debug` console command (roadmap T04-018b): toggles a [`DebugOverlays`] category by
//! name, the way `r_debug physics` is written in `docs/DEBUG_DRAW.md`. It follows the pattern of
//! `ss2_game::cheats::Cheats`: a handle sharing state with the closure registered on the
//! [`Console`], so the game loop can read what the console set and apply it to its own
//! [`DebugDraw`] every tick.
//!
//! ```
//! use ss2_core::console::Console;
//! use ss2_render_api::{DebugCategory, DebugConsole, DebugDraw};
//!
//! let mut console = Console::new();
//! let debug_console = DebugConsole::register(&mut console).unwrap();
//! console.execute("r_debug physics").unwrap();
//!
//! let mut debug = DebugDraw::new(10_000, 256);
//! debug_console.apply(&mut debug); // once per tick, before recording shapes
//! assert!(debug.overlays().is_enabled(DebugCategory::Physics));
//! ```

use std::cell::RefCell;
use std::rc::Rc;

use ss2_core::console::Console;
use ss2_core::{Error, Result};

use crate::{DebugCategory, DebugDraw, DebugOverlays};

/// Registers `r_debug` on a [`Console`] and holds the overlay state it sets.
///
/// Cloning gives another handle to the same state.
#[derive(Clone, Default)]
pub struct DebugConsole {
    overlays: Rc<RefCell<DebugOverlays>>,
}

fn describe(overlays: &DebugOverlays) -> String {
    let on: Vec<&str> = overlays.enabled().map(DebugCategory::name).collect();
    if on.is_empty() {
        "no debug overlays are on".to_owned()
    } else {
        format!("on: {}", on.join(", "))
    }
}

impl DebugConsole {
    /// Declare `r_debug` on `console`: with no argument it lists the overlays that are on; with a
    /// category name it toggles that one (`physics`, `navigation`, `culling`, `net`, `audio`,
    /// `gameplay`, `render`, `misc`); `all`/`none` switch every overlay on or off.
    ///
    /// # Errors
    /// [`Error::Invalid`] when `r_debug` is already registered, or for a name that is not a known
    /// category, `all` or `none`.
    pub fn register(console: &mut Console) -> Result<Self> {
        let state = Self::default();
        let shared = Rc::clone(&state.overlays);
        console.register_command(
            "r_debug",
            "r_debug [<category>|all|none]: toggle a debug overlay (physics, navigation, \
             culling, net, audio, gameplay, render, misc)",
            move |_cvars, args| {
                let mut overlays = shared.borrow_mut();
                match args {
                    [] => Ok(describe(&overlays)),
                    [name] if name.eq_ignore_ascii_case("all") => {
                        overlays.enable_all();
                        Ok("all debug overlays on".to_owned())
                    }
                    [name] if name.eq_ignore_ascii_case("none") => {
                        overlays.disable_all();
                        Ok("all debug overlays off".to_owned())
                    }
                    [name] => {
                        let category = DebugCategory::from_name(name).ok_or_else(|| {
                            Error::invalid("r_debug", format!("{name:?} is not a debug category"))
                        })?;
                        let on = overlays.toggle(category);
                        Ok(format!(
                            "{} {}",
                            category.name(),
                            if on { "on" } else { "off" }
                        ))
                    }
                    _ => Err(Error::invalid(
                        "r_debug",
                        "usage: r_debug [<category>|all|none]",
                    )),
                }
            },
        )?;
        Ok(state)
    }

    /// The overlays as the command left them.
    pub fn overlays(&self) -> DebugOverlays {
        *self.overlays.borrow()
    }

    /// Switch `category` without the command (an overlay an app starts with).
    pub fn set(&self, category: DebugCategory, on: bool) {
        self.overlays.borrow_mut().set(category, on);
    }

    /// Copy the current state onto `debug`, so recording this tick uses what the console set.
    pub fn apply(&self, debug: &mut DebugDraw) {
        *debug.overlays_mut() = self.overlays();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn console() -> (Console, DebugConsole) {
        let mut console = Console::new();
        let debug_console = DebugConsole::register(&mut console).unwrap();
        (console, debug_console)
    }

    #[test]
    fn toggling_a_category_by_name_flips_it_and_applies_to_a_debug_draw() {
        let (mut console, dc) = console();
        assert_eq!(
            console.execute("r_debug").unwrap(),
            "no debug overlays are on"
        );
        assert_eq!(console.execute("r_debug physics").unwrap(), "physics on");
        assert_eq!(console.execute("r_debug physics").unwrap(), "physics off");
        console.execute("r_debug net").unwrap();
        let mut debug = DebugDraw::new(100, 10);
        dc.apply(&mut debug);
        assert!(debug.overlays().is_enabled(DebugCategory::Net));
        assert!(!debug.overlays().is_enabled(DebugCategory::Physics));
    }

    #[test]
    fn all_and_none_switch_every_category() {
        let (mut console, dc) = console();
        console.execute("r_debug all").unwrap();
        for c in DebugCategory::ALL {
            assert!(dc.overlays().is_enabled(c));
        }
        let listed = console.execute("r_debug").unwrap();
        for c in DebugCategory::ALL {
            assert!(listed.contains(c.name()), "{listed}");
        }
        console.execute("r_debug none").unwrap();
        assert_eq!(dc.overlays(), DebugOverlays::default());
    }

    #[test]
    fn an_unknown_name_is_an_error_and_changes_nothing() {
        let (mut console, dc) = console();
        console.execute("r_debug physics").unwrap();
        assert!(console.execute("r_debug nope").is_err());
        assert!(console.execute("r_debug physics net").is_err());
        assert!(dc.overlays().is_enabled(DebugCategory::Physics));
    }

    #[test]
    fn registering_twice_on_one_console_is_an_error_not_a_panic() {
        let mut console = Console::new();
        DebugConsole::register(&mut console).unwrap();
        assert!(DebugConsole::register(&mut console).is_err());
    }
}
