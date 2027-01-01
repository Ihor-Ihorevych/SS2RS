//! ss2-ui — UI framework, HUD, menus and localization (track T10)

pub mod accessibility;
pub mod coop_overlays;
#[cfg(test)]
mod coop_overlays_tests;
pub mod data_wizard;
#[cfg(test)]
mod data_wizard_tests;
pub mod devconsole;
pub mod draw;
pub mod finger;
pub mod geometry;
pub mod high_contrast;
pub mod hud;
pub mod import_screen;
pub mod import_texts;
pub mod key_words;
pub mod l10n;
mod menu_strings;
pub mod own_text;
pub mod pad_words;
pub mod trouble_texts;
pub use menu_strings::menu_text as say_menu;

pub use draw::*;
pub use geometry::*;
pub mod menu;
pub mod menu_skin;
pub use menu::*;
#[cfg(test)]
mod about_tests;
#[cfg(test)]
mod census_tests;
pub mod coop_addr;
pub mod coop_menu;
#[cfg(test)]
mod draw_tests;
pub mod layout;
pub mod level_select;
pub mod loading;
pub mod name_entry;
mod nav;
pub mod notice;
pub mod options_hub;
pub mod options_panel;
mod pointer;
pub mod profile_hub;
pub mod profile_screen;
pub mod question;
pub mod scale;
pub mod session_screens;
#[cfg(test)]
mod session_screens_tests;
pub mod settings_model;
pub mod side_actions;
pub mod single_setup;
mod skin;
pub mod slot_screen;
pub mod statistics_screen;
pub mod subtitles;
#[cfg(test)]
mod subtitles_tests;
mod tap_snap;
pub mod theme;
pub mod touch_keyboard;
