//! A diagnostic (T08-120): what each player of a team sees, drawn headless over a level screenshot or on the PLAYERS page, with the
//! functions the game itself draws these with and made-up players. `SS2_SHOT_TEAM=<players>:<names>:<what,...>`:
//! - players: 2 to 8 (the host and the guests);
//! - names: `short` (3 letters), `mid` (16), `long` (24), `cyr` (Cyrillic, 16 and 24) or `mixed`;
//! - what: `board` (the score table), `names` (the names over the heads, `bunch` puts them close together), `chat` (six lines),
//!   `team` (the death lines), `watch` (dead and watching somebody), `out` (out of lives and watching), `dead` (the prompt to
//!   come back), `wait` (the host does not answer), `loading` (the host is loading a level), `mission` (a line of the mission),
//!   `marks` (four marked places), `phone` (the chat where it stands with the touch controls), `tape` (the line of a recording that is watched), `guest` (the score table of seat 1, not of the host).

use ss2_core::math::Vec3;
use ss2_render_api::Camera;
use ss2_ui::l10n::StringTable;
use ss2_ui::{DrawList, Rect};

/// What `SS2_SHOT_TEAM` asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TeamShot {
    pub(crate) players: usize,
    pub(crate) names: Vec<String>,
    what: Vec<String>,
}

/// `base` made exactly `chars` letters long: cut, or filled with the digits of the seat and then letters.
fn exactly(base: &str, chars: usize, seat: usize) -> String {
    let mut out: String = base.chars().take(chars).collect();
    let filler: Vec<char> = format!("{seat}0123456789").chars().collect();
    let mut i = 0;
    while out.chars().count() < chars {
        out.push(filler[i % filler.len()]);
        i += 1;
    }
    out
}

/// The names of `count` players for the set `kind`.
pub(crate) fn names_of(kind: &str, count: usize) -> Vec<String> {
    const LATIN: [&str; 8] = ["Sam", "Ann", "Bob", "Cyd", "Dee", "Eve", "Fay", "Gus"];
    const WORDS: [&str; 8] = [
        "SeriousSamTheHero",
        "AnnTheKleerHunter",
        "BobbyBiomechCrusher",
        "CyrilTheZumZumSlayer",
        "DeeDeeDragonRider",
        "EveOfTheMentalLevel",
        "FayAndTheKamikazes",
        "GusTheGnaarKiller",
    ];
    const CYRILLIC: [&str; 8] = [
        "СемСерйозний",
        "АннаМисливиця",
        "БогданХмельницький",
        "ВолодимирВеликий",
        "ГригорійСковорода",
        "ДарсіяЗапорожець",
        "ЄвгенІванович",
        "ЖуковськийЮрій",
    ];
    (0..count)
        .map(|i| {
            let seat = i % 8;
            match kind {
                "short" => LATIN[seat].to_owned(),
                "mid" => exactly(WORDS[seat], 16, seat),
                "long" => exactly(WORDS[seat], 24, seat),
                "cyr" => exactly(CYRILLIC[seat], if i % 2 == 0 { 16 } else { 24 }, seat),
                // The mix: each of the sets in turn.
                _ => match i % 4 {
                    0 => LATIN[seat].to_owned(),
                    1 => exactly(WORDS[seat], 16, seat),
                    2 => exactly(WORDS[seat], 24, seat),
                    _ => exactly(CYRILLIC[seat], 24, seat),
                },
            }
        })
        .collect()
}

impl TeamShot {
    /// What `SS2_SHOT_TEAM` says, if it is set.
    pub(crate) fn from_env() -> Option<Self> {
        Self::parse(&std::env::var("SS2_SHOT_TEAM").ok()?)
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        let mut parts = text.splitn(3, ':');
        let players = parts.next()?.trim().parse::<usize>().ok()?.clamp(1, 8);
        let names = names_of(parts.next().unwrap_or("short").trim(), players);
        let what = parts
            .next()
            .unwrap_or("board,names,chat,team")
            .split(',')
            .map(|w| w.trim().to_owned())
            .collect();
        Some(Self {
            players,
            names,
            what,
        })
    }

    fn has(&self, what: &str) -> bool {
        self.what.iter().any(|w| w == what)
    }

    /// The seat whose screen it is: the host, or the first guest.
    fn local(&self) -> u8 {
        u8::from(self.has("guest") && self.players > 1)
    }

    /// The rows of the score table: big numbers, a ping that grows with the seat, the first one dead.
    pub(crate) fn rows(&self) -> Vec<crate::scoreboard::Row> {
        (0..self.players)
            .map(|i| crate::scoreboard::Row {
                slot: i as u8,
                name: self.names[i].clone(),
                alive: i != 1,
                loss_permille: (i > 0).then_some(15 * i as u32),
                kills: Some(if i == 0 { 12_345 } else { 987 * (8 - i as u32) }),
                deaths: if i == 2 { 10_001 } else { 3 + i as u32 },
                ping_us: (i > 0).then_some(25_000 + 130_000 * i as u64),
                local: i as u8 == self.local(),
            })
            .collect()
    }

    /// The things that go on the HUD itself.
    pub(crate) fn hud(&self, hud: &mut crate::hud_view::HudView) {
        // Out of lives, nobody waits to come back: the prompt is for the dead who have a life.
        if self.has("dead") || self.has("watch") {
            hud.set_announcements(true, false, "Mouse Button 1");
        }
        if self.has("mission") {
            hud.say(
                crate::hud_view::talker_of(ss2_game::entities::Speaker::Netricsa),
                "Find the way to the temple and destroy the generators.",
                600.0,
            );
        }
    }

    /// Everything the screen draws over the picture and the HUD for this team, for a window of `size` and `camera`.
    pub(crate) fn overlay(
        &self,
        camera: &Camera,
        size: (u32, u32),
        strings: &StringTable,
    ) -> DrawList {
        let mut list = DrawList::default();
        let Some(metrics) = crate::window_metrics(size.0, size.1) else {
            return list;
        };
        let area: Rect = metrics.visible_area();
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        if self.has("names") {
            let right = camera.rotation * Vec3::X;
            let ahead = camera.rotation * Vec3::NEG_Z;
            let feet_y = camera.position.y - 1.6;
            let bunch = self.has("bunch");
            let others: Vec<_> = (1..self.players)
                .map(|i| {
                    // Spread: near to far, left to right; bunched: close together, one behind the other.
                    let (d, x) = if bunch {
                        (6.0 + 0.4 * i as f32, 0.55 * (i as f32 - 2.0))
                    } else {
                        (3.0 + 5.5 * i as f32, 1.8 * (i as f32 - 2.0))
                    };
                    let feet = Vec3::new(camera.position.x, feet_y, camera.position.z)
                        + ahead * d
                        + right * x;
                    (self.names[i].clone(), feet, false, 100.0 - 11.0 * i as f32)
                })
                .collect();
            let tags = crate::name_tags::name_tags(camera, aspect, &others);
            crate::name_tags::draw(&tags, &mut list, area);
        }
        let mut chat = crate::chat::Chat::default();
        chat.set_touch(self.has("phone"));
        // The death lines are not drawn under the table (as the app does it).
        if self.has("team") && !self.has("board") {
            let mut notes = crate::team_notes::TeamNotes::default();
            for i in 1..self.players.min(4) {
                notes.tell(crate::team_notes::death_line(
                    strings,
                    ss2_game::coop::PlayerSlot(i as u8),
                    ss2_game::play::DeathCause::Other,
                    |s| self.names.get(usize::from(s.0)).map(String::as_str),
                ));
            }
            notes.draw(&mut list, area, chat.clear_below());
        }
        if self.has("chat") {
            for (i, name) in self.names.iter().enumerate().skip(1).take(3) {
                chat.heard(
                    name,
                    &format!("Line {i} of the chat: wait for me at the bridge!"),
                );
            }
            chat.note(&format!(
                "{} has joined the game.",
                self.names[self.players - 1]
            ));
            chat.note(&format!(
                "{} has left the game.",
                self.names[1.min(self.players - 1)]
            ));
            chat.heard(&self.names[0], "On my way, do not shoot the barrels");
            chat.draw(&mut list);
        }
        let watched = self.names[1.min(self.players - 1)].as_str();
        if (self.has("watch") || self.has("out"))
            && let Some(lines) = crate::spectate_hud::lines(
                self.has("out"),
                Some(watched),
                "Mouse Button 2",
                "Space",
            )
        {
            crate::spectate_hud::draw(&mut list, area, &lines);
        }
        if self.has("marks") {
            // One near each edge of the picture, one in the middle and one behind.
            let mut marks = crate::ping_marks::PingMarks::default();
            let right = camera.rotation * Vec3::X;
            let ahead = camera.rotation * Vec3::NEG_Z;
            let ss2_render_api::Projection::Perspective { fov_y, .. } = camera.projection else {
                return list;
            };
            let half = 20.0 * (fov_y / 2.0).tan() * aspect;
            for (i, (x, d)) in [(0.88, 20.0), (-0.88, 20.0), (0.1, 20.0), (0.5, -20.0)]
                .into_iter()
                .enumerate()
            {
                let at = camera.position + ahead * d + right * (half * x);
                let name = &self.names[i % self.names.len()];
                marks.add(ss2_game::coop::PlayerSlot(i as u8), name, at, i == 2);
            }
            marks.update(0.0, camera, aspect);
            marks.draw(&mut list, area);
        }
        if self.has("wait") {
            crate::coop_app::draw_banner(&mut list, "Waiting for the host...", false);
        }
        if self.has("tape") {
            let line = "Recording: 0:05 of 1:07:05\nJump: play faster. Menu: pause";
            crate::coop_watch::draw(&mut list, &ss2_ui::own_text::say(strings, line));
        }
        if self.has("loading") {
            crate::coop_app::draw_banner(
                &mut list,
                "Waiting for the host's first snapshot...",
                false,
            );
        }
        if self.has("board") {
            crate::scoreboard::draw(&mut list, area, &self.rows(), strings);
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_have_the_length_asked_for() {
        for n in names_of("long", 8) {
            assert_eq!(n.chars().count(), 24, "{n}");
        }
        for n in names_of("mid", 8) {
            assert_eq!(n.chars().count(), 16, "{n}");
        }
        for (i, n) in names_of("cyr", 8).iter().enumerate() {
            assert_eq!(n.chars().count(), if i % 2 == 0 { 16 } else { 24 }, "{n}");
        }
        assert!(names_of("short", 8).iter().all(|n| n.chars().count() == 3));
    }

    #[test]
    fn the_text_of_the_variable_is_read() {
        let shot = TeamShot::parse("4:long:board,names,bunch").unwrap();
        assert_eq!(shot.players, 4);
        assert!(shot.has("bunch") && !shot.has("chat"));
        assert_eq!(shot.rows().len(), 4);
        assert!(TeamShot::parse("many").is_none());
    }
}
