//! The co-op rows of the options screen's Network page (T10-012b): the player's name, the port a hosted game listens on, how many players it takes,
//! the net graph and ping and loss in the scoreboard.
//!
//! Like the touch controls' rows these are not part of `options.toml`: they live in `coop.toml` beside the settings file
//! ([`crate::coop_lan::CoopPrefs`]), where the multiplayer screen already keeps the name. The screen is built with [`rows`], the values in force are
//! [`load`]ed into it, and when the player changes one [`prefs_over`] reads the screen back.

use ss2_ui::settings_model::{RowKind, RowSpec, SettingsScreen};

use crate::coop_lan::{
    CoopPrefs, DEFAULT_HOST_PORT, DEFAULT_MAX_PLAYERS, LOWEST_PORT, PLAYER_LIMITS,
};

/// The rows' names (also the keys the screen is read back by); none is one of the settings screen's own.
pub(crate) const NAME: &str = "player_name";
pub(crate) const PORT: &str = "host_port";
pub(crate) const MAX_PLAYERS: &str = "max_players";
pub(crate) const NET_GRAPH: &str = "net_graph";
pub(crate) const SCOREBOARD_PING: &str = "scoreboard_ping";
pub(crate) const OPEN_ROUTER_PORT: &str = "open_router_port";
pub(crate) const RECORD_GAMES: &str = "record_games";
pub(crate) const LOOK_FOR_UPDATES: &str = "look_for_updates";

/// The name row's own default. It stands for no name: a player without one gets one that others do not have
/// ([`CoopPrefs::named`]).
pub(crate) const DEFAULT_NAME: &str = crate::coop_lan::EVERYBODYS_NAME;
/// How many characters the name takes (the multiplayer screen's limit).
const NAME_CHARS: usize = ss2_ui::coop_menu::MAX_NAME_CHARS;
/// How far one step of the port row moves.
const PORT_STEP: u32 = 100;

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// The rows, at the default values.
pub(crate) fn rows() -> Vec<RowSpec> {
    vec![
        RowSpec::new(
            NAME,
            "Player name",
            RowKind::Text { max: NAME_CHARS },
            DEFAULT_NAME,
        )
        .hint("Your name in a co-op game. Enter, then type; Enter keeps it."),
        RowSpec::new(
            PORT,
            "Host port (UDP)",
            RowKind::Count {
                min: u32::from(LOWEST_PORT),
                max: u32::from(u16::MAX),
                step: PORT_STEP,
            },
            &DEFAULT_HOST_PORT.to_string(),
        )
        .hint("The port a game you host listens on. Friends need it open on your router."),
        RowSpec::new(
            MAX_PLAYERS,
            "Max players",
            RowKind::Count {
                min: u32::from(PLAYER_LIMITS.0),
                max: u32::from(PLAYER_LIMITS.1),
                step: 1,
            },
            &DEFAULT_MAX_PLAYERS.to_string(),
        )
        .hint("How many players a game you host takes, you included. From the next game."),
        RowSpec::new(NET_GRAPH, "Net graph", RowKind::Toggle, "off")
            .hint("Shows ping, loss and traffic in a corner during a co-op game."),
        RowSpec::new(
            SCOREBOARD_PING,
            "Ping and loss in scoreboard",
            RowKind::Toggle,
            "on",
        )
        .hint("The scoreboard (held in a co-op game) lists each player's ping and loss."),
        RowSpec::new(
            OPEN_ROUTER_PORT,
            "Open port on router",
            RowKind::Toggle,
            "off",
        )
        .hint("Host only: asks your router (UPnP) to forward the host port while you host. From the next game."),
        RowSpec::new(
            RECORD_GAMES,
            "Record joined games",
            RowKind::Toggle,
            "off",
        )
        .hint("Keeps the next co-op games you join as files, with names and chat, to watch them again or to report a fault."),
        RowSpec::new(
            LOOK_FOR_UPDATES,
            "Look for new versions",
            RowKind::Toggle,
            "on",
        )
        .hint("When the game starts it asks GitHub for a newer version. It downloads one only if you say yes."),
    ]
}

/// Put the values `prefs` holds into the rows of `screen` (a screen built with [`rows`]; one without them is left alone).
pub(crate) fn load(screen: &mut SettingsScreen, prefs: &CoopPrefs, net_graph_now: bool) {
    let values = [
        (
            NAME,
            prefs
                .name
                .clone()
                .filter(|n| n.chars().count() <= NAME_CHARS)
                .unwrap_or_else(|| DEFAULT_NAME.to_owned()),
        ),
        (PORT, prefs.host_port().to_string()),
        (MAX_PLAYERS, prefs.host_max_players().to_string()),
        (NET_GRAPH, on_off(net_graph_now).to_owned()),
        (
            SCOREBOARD_PING,
            on_off(prefs.scoreboard_ping_on()).to_owned(),
        ),
        (OPEN_ROUTER_PORT, on_off(prefs.router_port_on()).to_owned()),
        (RECORD_GAMES, on_off(prefs.records_games()).to_owned()),
        (
            LOOK_FOR_UPDATES,
            on_off(prefs.looks_for_updates()).to_owned(),
        ),
    ];
    for (id, text) in values {
        if screen.row(id).is_some()
            && let Err(e) = screen.load(id, &text)
        {
            tracing::warn!("network row {id}: {e}");
        }
    }
}

/// `base` with what the applied rows of `screen` say; a screen without the rows gives `base` back. A value still equal to what the row shows for the
/// default stays unchosen (`None`), so a file the player never touched stays as it is.
pub(crate) fn prefs_over(screen: &SettingsScreen, base: &CoopPrefs) -> CoopPrefs {
    let mut out = base.clone();
    if let Some(text) = screen.applied(NAME) {
        let shown = base.name.as_deref().unwrap_or(DEFAULT_NAME);
        if text != shown {
            out.name = (!text.is_empty()).then(|| text.to_owned());
        }
    }
    if let Some(n) = screen.applied(PORT).and_then(|t| t.parse::<u16>().ok())
        && n != base.host_port()
    {
        out.port = Some(n);
    }
    if let Some(n) = screen
        .applied(MAX_PLAYERS)
        .and_then(|t| t.parse::<u8>().ok())
        && n != base.host_max_players()
    {
        out.max_players = Some(n);
    }
    if let Some(on) = screen.applied(NET_GRAPH).map(|t| t == "on")
        && Some(on) != base.net_graph
        && (on || base.net_graph.is_some())
    {
        out.net_graph = Some(on);
    }
    if let Some(on) = screen.applied(SCOREBOARD_PING).map(|t| t == "on")
        && on != base.scoreboard_ping_on()
    {
        out.scoreboard_ping = Some(on);
    }
    if let Some(on) = screen.applied(OPEN_ROUTER_PORT).map(|t| t == "on")
        && on != base.router_port_on()
    {
        out.open_router_port = Some(on);
    }
    if let Some(on) = screen.applied(RECORD_GAMES).map(|t| t == "on")
        && on != base.records_games()
    {
        out.record_games = Some(on);
    }
    if let Some(on) = screen.applied(LOOK_FOR_UPDATES).map(|t| t == "on")
        && on != base.looks_for_updates()
    {
        out.look_for_updates = Some(on);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_ui::settings_model::{SettingsScreen, TabSpec};

    fn screen() -> SettingsScreen {
        SettingsScreen::new(vec![TabSpec::new("Network", rows())], 15.0).unwrap()
    }

    #[test]
    fn the_rows_start_at_the_defaults_and_read_back_as_nothing_chosen() {
        let mut s = screen();
        load(&mut s, &CoopPrefs::default(), false);
        assert_eq!(s.applied(NAME), Some("Sam"));
        assert_eq!(s.applied(PORT), Some("25600"));
        assert_eq!(s.applied(MAX_PLAYERS), Some("4"));
        assert_eq!(
            s.applied(OPEN_ROUTER_PORT),
            Some("off"),
            "off unless chosen"
        );
        assert_eq!(s.applied(LOOK_FOR_UPDATES), Some("on"));
        assert_eq!(prefs_over(&s, &CoopPrefs::default()), CoopPrefs::default());
    }

    #[test]
    fn values_in_the_file_show_and_a_change_is_written_back() {
        let base = CoopPrefs {
            name: Some("Ann".into()),
            port: Some(26000),
            max_players: Some(6),
            net_graph: Some(true),
            scoreboard_ping: Some(false),
            open_router_port: Some(true),
            look_for_updates: Some(false),
            ..CoopPrefs::default()
        };
        let mut s = screen();
        load(&mut s, &base, true);
        assert_eq!(s.applied(NAME), Some("Ann"));
        assert_eq!(s.applied(PORT), Some("26000"));
        assert_eq!(s.applied(MAX_PLAYERS), Some("6"));
        assert_eq!(s.applied(NET_GRAPH), Some("on"));
        assert_eq!(s.applied(SCOREBOARD_PING), Some("off"));
        assert_eq!(s.applied(OPEN_ROUTER_PORT), Some("on"));
        assert_eq!(s.applied(LOOK_FOR_UPDATES), Some("off"));
        assert_eq!(prefs_over(&s, &base), base, "nothing moved");
        // Edit and apply: the name, the port and the toggles.
        s.set_text(NAME, "Bob").unwrap();
        s.set_text(PORT, "27000").unwrap();
        s.set_text(MAX_PLAYERS, "8").unwrap();
        s.set_text(NET_GRAPH, "off").unwrap();
        s.set_text(SCOREBOARD_PING, "on").unwrap();
        s.set_text(OPEN_ROUTER_PORT, "off").unwrap();
        s.set_text(LOOK_FOR_UPDATES, "on").unwrap();
        s.apply(0.0).unwrap();
        let out = prefs_over(&s, &base);
        assert_eq!(out.name.as_deref(), Some("Bob"));
        assert_eq!(out.port, Some(27000));
        assert_eq!(out.max_players, Some(8));
        assert_eq!(out.net_graph, Some(false));
        assert_eq!(out.scoreboard_ping, Some(true));
        assert_eq!(out.open_router_port, Some(false));
        assert!(out.looks_for_updates());
        // And the file round-trips.
        assert_eq!(CoopPrefs::parse(&out.render()), out);
    }

    #[test]
    fn the_name_row_refuses_too_long_a_name_and_takes_an_empty_one() {
        let mut s = screen();
        assert!(s.set_text(NAME, &"x".repeat(NAME_CHARS + 1)).is_err());
        assert!(s.set_text(NAME, &"x".repeat(NAME_CHARS)).is_ok());
        assert!(s.set_text(NAME, "").is_ok());
        s.apply(0.0).unwrap();
        let out = prefs_over(
            &s,
            &CoopPrefs {
                name: Some("Ann".into()),
                ..CoopPrefs::default()
            },
        );
        assert_eq!(out.name, None, "an empty name goes back to the default");
    }

    #[test]
    fn a_screen_without_the_rows_changes_nothing() {
        let s = SettingsScreen::new(
            vec![TabSpec::new(
                "Network",
                vec![RowSpec::new("other", "Other", RowKind::Toggle, "off")],
            )],
            15.0,
        )
        .unwrap();
        let base = CoopPrefs {
            port: Some(30000),
            ..CoopPrefs::default()
        };
        assert_eq!(prefs_over(&s, &base), base);
    }
}
