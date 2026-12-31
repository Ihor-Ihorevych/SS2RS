//! What the options screen's Network page and the rule rows do in the app (T10-012b): the co-op preferences in `coop.toml` put to work, and the session
//! rules of the Game page given to the level that runs.

use ss2_game::play::PlaySession;

use super::App;

impl App {
    /// The co-op preferences in force go to the places that read them: the net graph, the most players of a hosted game and the remembered name.
    pub(super) fn apply_net_prefs(&mut self) {
        let prefs = &self.coop_ux.prefs;
        self.dev.set_net_graph(prefs.net_graph_on());
        crate::coop_net::set_max_players(prefs.host_max_players());
        crate::coop_upnp::set_enabled(prefs.router_port_on());
        crate::coop_tape::set_wanted(prefs.records_games());
    }

    /// The Network page's co-op rows changed: read them, keep the preferences in `coop.toml` and put them to work.
    pub(super) fn net_options_applied(&mut self) {
        let Some(screen) = self.menu.options_screen() else {
            return;
        };
        // T08-139: a name that was reset is one of his own again.
        let new = crate::net_options::prefs_over(screen, &self.coop_ux.prefs).named();
        // The console may have switched the net graph since the screen opened: the row decides only when it was moved.
        let graph_row = screen.applied(crate::net_options::NET_GRAPH) == Some("on");
        let graph_now = self.dev.net_graph_on();
        let moved = new != self.coop_ux.prefs;
        if !moved && graph_row == graph_now {
            return;
        }
        if let Some(name) = &new.name {
            // The multiplayer screen offers the name chosen here the next time it opens.
            self.coop_name = Some(name.clone());
        } else if new.name != self.coop_ux.prefs.name {
            self.coop_name = None;
        }
        self.coop_ux.prefs = new;
        self.dev.set_net_graph(graph_row);
        crate::coop_net::set_max_players(self.coop_ux.prefs.host_max_players());
        crate::coop_upnp::set_enabled(self.coop_ux.prefs.router_port_on());
        crate::coop_tape::set_wanted(self.coop_ux.prefs.records_games());
        if moved {
            self.save_coop_file();
        }
    }

    /// Whether the player is hosting a co-op game now: the rows that matter only to a host are shown.
    pub(super) fn hosting_coop(&self) -> bool {
        self.coop.as_ref().is_some_and(|c| !c.is_client())
    }

    /// Give a level that starts (or the one that runs) the rules of the Game page. A client does not: the host decides the rules of a co-op game, and its
    /// guest's own rows are kept for his own games. (The host's rules are not sent to a guest, so the guest's own "Enable sprinting" still sets the
    /// local session's, which his prediction uses; the host steps him with the host's. T10-193 found this and left it: no wire change.)
    pub(super) fn set_session_rules(&self, session: &mut PlaySession) {
        if self
            .coop
            .as_ref()
            .is_some_and(crate::coop_app::CoopApp::is_client)
        {
            return;
        }
        let rules = session.game_mode_mut().rules_mut();
        let toggles = self.game.rules.over(*rules.toggles());
        if toggles != *rules.toggles() {
            rules.set_toggles(toggles);
        }
    }
}
