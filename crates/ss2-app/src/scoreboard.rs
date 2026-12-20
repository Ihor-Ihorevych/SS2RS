//! The co-op scoreboard (T08-048): while the scoreboard key is held in a co-op run, a list of the players with their
//! kills, deaths and ping. Only the rows and the drawing live here; the numbers come from the session.

use ss2_ui::{Color, DrawList, Quad, Rect, TextAlign, TextRun, Vec2};

/// One player's row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) name: String,
    /// `None` is shown as "-" (the seat's kills are not known on this machine).
    pub(crate) kills: Option<u32>,
    pub(crate) deaths: u32,
    /// Round-trip time in microseconds, when this machine measures it for that player.
    pub(crate) ping_us: Option<u64>,
    /// The player of this machine.
    pub(crate) local: bool,
}

/// The cells of a row: name, kills, deaths, ping.
pub(crate) fn cells(row: &Row) -> [String; 4] {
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
    ]
}

/// The rows, the best first (most kills; unknown kills last, then by name so the order does not jump).
pub(crate) fn sorted(mut rows: Vec<Row>) -> Vec<Row> {
    rows.sort_by(|a, b| {
        b.kills
            .cmp(&a.kills)
            .then_with(|| a.deaths.cmp(&b.deaths))
            .then_with(|| a.name.cmp(&b.name))
    });
    rows
}

/// Draws the board over the picture, in the 1920x1080-style canvas of the HUD text of the name tags.
pub(crate) fn draw(list: &mut DrawList, area: Rect, rows: &[Row]) {
    const HEADER: [&str; 4] = ["Player", "Kills", "Deaths", "Ping"];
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
    let columns = [0.0, 0.55, 0.7, 0.85].map(|f| left + width * f);
    let mut put = |line: f32, texts: [String; 4], color: Color| {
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
            });
        }
    };
    put(0.0, HEADER.map(str::to_owned), Color([0.8, 0.8, 0.8, 1.0]));
    for (i, row) in rows.iter().enumerate() {
        let color = if row.local {
            Color([1.0, 0.95, 0.6, 1.0])
        } else {
            Color([1.0, 1.0, 1.0, 1.0])
        };
        put(i as f32 + 1.0, cells(row), color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, kills: Option<u32>, deaths: u32, local: bool) -> Row {
        Row {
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
        assert_eq!(c, ["Sam (you)", "-", "2", "-"]);
        let mut r = row("Ann", Some(5), 0, false);
        r.ping_us = Some(42_500);
        assert_eq!(cells(&r), ["Ann", "5", "0", "42 ms"]);
    }

    #[test]
    fn the_best_player_is_first_and_unknown_kills_last() {
        let rows = sorted(vec![
            row("b", None, 0, false),
            row("a", Some(1), 3, false),
            row("c", Some(4), 1, true),
        ]);
        let names: Vec<_> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["c", "a", "b"]);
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
        );
        assert_eq!(list.texts.len(), 12);
        assert_eq!(list.quads.len(), 1);
    }
}
