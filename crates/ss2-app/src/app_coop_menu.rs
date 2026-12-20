//! The co-op screen of the main menu (T08-044): "CO-OP" opens `ss2_ui::coop_menu`, and its Start begins a hosted or joined
//! game exactly as `--host` / `--connect` do, without restarting the process.

use ss2_platform_api::{InputEvent, KeyCode};
use ss2_ui::UiInput;
use ss2_ui::coop_menu::{CoopMenu, CoopMenuCommand, CoopRequest};
use ss2_ui::data_wizard::WizardInput;

use super::App;
use crate::coop_runtime::{CoopArgs, CoopRole};

/// The level the screen offers first.
const DEFAULT_LEVEL: &str = "1_1_jungle";

/// The launch arguments a co-op request stands for.
pub(crate) fn args_of(request: &CoopRequest) -> CoopArgs {
    let role = if request.host {
        CoopRole::Host { port: request.port }
    } else {
        CoopRole::Client {
            addr: crate::coop_runtime::with_default_port(&request.address),
        }
    };
    CoopArgs {
        role,
        name: request.name.clone(),
    }
}

impl App {
    /// "CO-OP" of the main menu: show the screen.
    pub(super) fn open_coop_menu(&mut self) {
        let name = self.coop_name.clone().unwrap_or_else(|| "Sam".to_owned());
        self.coop_screen = Some(CoopMenu::new(self.levels.entries(), DEFAULT_LEVEL, &name));
    }

    /// Whether the screen is up and a text field has the focus (the keyboard types, the console key does not open).
    pub(super) fn coop_typing(&self) -> bool {
        self.coop_screen.as_ref().is_some_and(CoopMenu::typing)
    }

    /// A pointer or navigation input while the screen is up.
    pub(super) fn coop_ui_input(&mut self, input: UiInput) {
        self.coop_input(WizardInput::Ui(input));
    }

    /// Keys and typed text while the screen is up. F12 still takes a screenshot.
    pub(super) fn coop_key_input(&mut self, input: &InputEvent) {
        if let InputEvent::Key {
            key: KeyCode::F12,
            pressed: true,
            repeat,
        } = input
        {
            self.key_pressed(KeyCode::F12, *repeat);
            return;
        }
        let typing = self.coop_typing();
        if let Some(input) = self.wizard_keys.map(input, typing) {
            self.coop_input(input);
        }
    }

    fn coop_input(&mut self, input: WizardInput) {
        let Some(command) = self.coop_screen.as_mut().and_then(|s| s.handle(input)) else {
            return;
        };
        match command {
            CoopMenuCommand::Back => self.coop_screen = None,
            CoopMenuCommand::Start(request) => self.coop_start(&request),
        }
    }

    /// Begin the game the screen asked for: the settings are those the flags would have made, then the level loads.
    fn coop_start(&mut self, request: &CoopRequest) {
        let args = args_of(request);
        tracing::info!(host = request.host, level = %request.level, "co-op: started from the menu");
        self.coop_name = Some(request.name.clone());
        self.coop = None;
        self.coop_done = false;
        self.coop_from_menu = true;
        self.coop_menu_args = Some(args.clone());
        self.coop_screen = None;
        self.pending_carry = None;
        if request.host {
            self.start_loading(&request.level);
        } else {
            // T08-049: a joining player's level is the host's: connect first, the level loads when it is announced.
            self.coop_menu_args = None;
            self.begin_coop_wait(&args);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(host: bool, address: &str) -> CoopRequest {
        CoopRequest {
            host,
            level: "1_1_jungle".into(),
            port: 25601,
            address: address.into(),
            name: "Ann".into(),
        }
    }

    #[test]
    fn the_screen_makes_the_arguments_the_flags_make() {
        let host = args_of(&request(true, ""));
        assert_eq!(host.role, CoopRole::Host { port: 25601 });
        assert_eq!(host.name, "Ann");
        let join = args_of(&request(false, "192.168.1.20"));
        assert_eq!(
            join.role,
            CoopRole::Client {
                addr: "192.168.1.20:25600".into()
            }
        );
        let join = args_of(&request(false, "host.example:3000"));
        assert_eq!(
            join.role,
            CoopRole::Client {
                addr: "host.example:3000".into()
            }
        );
    }
}
