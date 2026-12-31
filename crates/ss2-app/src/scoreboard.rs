//! The co-op scoreboard (T08-048): while the scoreboard key is held in a co-op run, a list of the players with their
//! kills, deaths and ping. Only the rows and the drawing live here; the numbers come from the session.

use ss2_ui::l10n::StringTable;
use ss2_ui::{Color, DrawList, Quad, Rect, TextAlign, TextRun, Vec2};

/// One player's row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    /// The seat number.
    pub(crate) slot: u8,
    pub(crate) name: String,
    /// Whether the player is alive now.
    pub(crate) alive: bool,
    /// Lost packets in tenths of a percent, when this machine can tell (the host for each client; a client for itself).
    pub(crate) loss_permille: Option<u32>,
    /// `None` is shown as "-" (the seat's kills are not known on this machine).
    pub(crate) kills: Option<u32>,
    pub(crate) deaths: u32,
    /// Round-trip time in microseconds, when this machine measures it for that player.
    pub(crate) ping_us: Option<u64>,
    /// The player of this machine.
    pub(crate) local: bool,
}

/// The cells of a row: name, kills, deaths, ping, loss.
pub(crate) fn cells(row: &Row) -> [String; 5] {
    let number = |n: Option<u32>| n.map_or("-".to_owned(), |n| n.to_string());
    [
        if row.local {
            format!("{} (you)", row.name)
        } else {
            row.name.clone()
        },
        number(row.kills),
        row.deaths.to_string(),
        row.ping_us
            .map_or("-".to_owned(), |us| format!("{} ms", us / 1000)),
        row.loss_permille
            .map_or("-".to_owned(), |l| format!("{}.{} %", l / 10, l % 10)),
    ]
}

/// The rows by seat (T08-073): the host (slot 0) first on every machine, so the order is the same everywhere and does
/// not jump while kills change; the own row is marked "(you)".
pub(crate) fn sorted(mut rows: Vec<Row>) -> Vec<Row> {
    rows.sort_by_key(|r| r.slot);
    rows
}

/// The lines of the console command `players`: one per seat, by seat number.
pub(crate) fn player_lines(rows: &[Row]) -> Vec<String> {
    let mut rows: Vec<&Row> = rows.iter().collect();
    rows.sort_by_key(|r| r.slot);
    let mut out = vec!["slot  name              ping    kills  alive".to_owned()];
    for r in rows {
        let [name, kills, _, ping, _] = cells(r);
        out.push(format!(
            "{:<5} {:<17} {:<7} {:<6} {}",
            r.slot,
            name,
            ping,
            kills,
            if r.alive { "yes" } else { "no" }
        ));
    }
    out
}

/// Draws the board over the picture, in the 1920x1080-style canvas of the HUD text of the name tags.
pub(crate) fn draw(list: &mut DrawList, area: Rect, rows: &[Row], strings: &StringTable) {
    // The original's column names where it has one (`ETRSScores.*`).
    const HEADER: [&str; 5] = [
        "ETRSScores.PlayerName=Player",
        "ETRSScores.Frags=Kills",
        "ETRSScores.Deaths=Deaths",
        "SS2RSScores.Ping=Ping",
        "SS2RSScores.Loss=Loss",
    ];
    const LINE: f32 = 36.0;
    let width = area.w * 0.6;
    let left = area.x + (area.w - width) / 2.0;
    let top = area.y + area.h * 0.2;
    list.quads.push(Quad {
        rect: Rect {
            x: left - 20.0,
            y: top - 16.0,
            w: width + 40.0,
            h: LINE * (rows.len() as f32 + 1.0) + 32.0,
        },
        color: Color([0.0, 0.0, 0.0, 0.6]),
    });
    let columns = [0.0, 0.45, 0.6, 0.74, 0.88].map(|f| left + width * f);
    // The mark of the own row (T10-151).
    let you = strings.translate("SS2RSScores.You=(you)").into_owned();
    // T08-120: a name that is wider than its column (all capitals, wide letters, 24 of them and "(you)") is cut, not run into the
    // kills.
    let room = width * 0.45 - 12.0;
    let mut put = |line: f32, texts: [String; 5], color: Color| {
        for (x, text) in columns.iter().zip(texts) {
            list.texts.push(TextRun {
                pos: Vec2 {
                    x: *x,
                    y: top + line * LINE,
                },
                text: text.into(),
                size: 30.0,
                color,
                align: TextAlign::Left,
                wrap: None,
                spans: Vec::new(),
            });
        }
    };
    put(
        0.0,
        HEADER.map(|h| strings.translate(h).into_owned()),
        Color([0.8, 0.8, 0.8, 1.0]),
    );
    for (i, row) in rows.iter().enumerate() {
        // T10-210: the table is drawn in the place of the death lines, so it shows who is dead.
        let color = match (row.alive, row.local) {
            (true, true) => Color([1.0, 0.95, 0.6, 1.0]),
            (true, false) => Color([1.0, 1.0, 1.0, 1.0]),
            (false, true) => Color([0.8, 0.45, 0.25, 1.0]),
            (false, false) => Color([0.75, 0.38, 0.38, 1.0]),
        };
        let mut texts = cells(row);
        texts[0] = if row.local {
            format!(
                "{} {you}",
                crate::text_fit::fit(
                    &row.name,
                    30.0,
                    room - crate::text_fit::width(&format!(" {you}"), 30.0)
                )
            )
        } else {
            crate::text_fit::fit(&row.name, 30.0, room)
        };
        put(i as f32 + 1.0, texts, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, kills: Option<u32>, deaths: u32, local: bool) -> Row {
        Row {
            slot: 0,
            alive: true,
            loss_permille: None,
            name: name.into(),
            kills,
            deaths,
            ping_us: None,
            local,
        }
    }

    #[test]
    fn cells_show_dashes_for_what_is_not_known() {
        let c = cells(&row("Sam", None, 2, true));
        assert_eq!(c, ["Sam (you)", "-", "2", "-", "-"]);
        let mut r = row("Ann", Some(5), 0, false);
        r.ping_us = Some(42_500);
        r.loss_permille = Some(125);
        assert_eq!(cells(&r), ["Ann", "5", "0", "42 ms", "12.5 %"]);
    }

    #[test]
    fn rows_are_in_slot_order_with_the_host_first_on_every_machine() {
        let at = |slot: u8, name: &str, local: bool| {
            let mut r = row(name, Some(u32::from(slot) * 9), 0, local);
            r.slot = slot;
            r
        };
        // A client's own row (slot 2) arrives in any order; the host is first.
        let rows = sorted(vec![
            at(2, "c", true),
            at(0, "host", false),
            at(1, "b", false),
        ]);
        let slots: Vec<_> = rows.iter().map(|r| r.slot).collect();
        assert_eq!(slots, [0, 1, 2]);
        assert!(cells(&rows[2])[0].ends_with("(you)"));
    }

    /// T10-210: a dead player's row has a colour of its own, the player's own row too.
    #[test]
    fn the_dead_are_told_from_the_living() {
        let color = |alive: bool, local: bool| {
            let mut r = row("Sam", None, 0, local);
            r.alive = alive;
            let mut list = DrawList::default();
            let area = Rect {
                x: 0.0,
                y: 0.0,
                w: 1920.0,
                h: 1080.0,
            };
            draw(&mut list, area, &[r], &StringTable::default());
            list.texts.last().unwrap().color
        };
        for local in [false, true] {
            assert_ne!(color(true, local), color(false, local));
        }
    }

    #[test]
    fn drawing_makes_a_header_and_a_row_per_player() {
        let mut list = DrawList::default();
        draw(
            &mut list,
            Rect {
                x: 0.0,
                y: 0.0,
                w: 1920.0,
                h: 1080.0,
            },
            &[row("Sam", Some(1), 0, true), row("Ann", Some(0), 1, false)],
            &StringTable::new(),
        );
        assert_eq!(list.texts.len(), 15);
        assert_eq!(list.quads.len(), 1);
    }

    /// T08-120: 24 wide letters and "(you)" ran into the kills.
    #[test]
    fn a_name_wider_than_its_column_is_cut_before_the_kills() {
        let mut list = DrawList::default();
        let area = Rect {
            x: 0.0,
            y: 0.0,
            w: 1440.0,
            h: 1080.0,
        };
        let wide = "WWWWWWWWWWWWWWWWWWWWWWWW";
        draw(
            &mut list,
            area,
            &[
                row(wide, Some(99_999), 0, true),
                row(wide, Some(1), 0, false),
            ],
            &StringTable::new(),
        );
        let kills_at = list.texts[1].pos.x;
        for run in list
            .texts
            .iter()
            .filter(|t| t.pos.x < kills_at && t.pos.y > 0.0)
        {
            let text = run.text.to_string();
            if text.starts_with('W') {
                assert!(text.ends_with('…') || text.ends_with("(you)"), "{text}");
                assert!(
                    run.pos.x + crate::text_fit::width(&text, run.size) < kills_at,
                    "{text} runs into the kills"
                );
            }
        }
    }

    #[test]
    fn players_lists_seats_in_order_with_ping_kills_and_alive() {
        let mut a = row("Ann", Some(3), 0, false);
        a.slot = 2;
        a.ping_us = Some(31_000);
        a.alive = false;
        let b = row("Sam", Some(7), 1, true);
        let lines = player_lines(&[a, b]);
        assert_eq!(lines.len(), 3);
        assert!(
            lines[1].starts_with("0")
                && lines[1].contains("Sam (you)")
                && lines[1].ends_with("yes")
        );
        assert!(lines[2].contains("31 ms") && lines[2].contains('3') && lines[2].ends_with("no"));
    }
}
