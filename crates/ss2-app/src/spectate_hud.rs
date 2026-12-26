//! The words a dead co-op player sees while watching a teammate (T08-061): whom, and which keys switch.

use ss2_ui::{Color, DrawList, Rect, TextAlign, TextRun, Vec2};

/// The two lines: the watched player's name (with no life left to come back with, that too, T09-775), and the keys. `None` when nobody is watched.
pub(crate) fn lines(
    out_of_lives: bool,
    watched: Option<&str>,
    next_key: &str,
    previous_key: &str,
) -> Option<[String; 2]> {
    let name = watched.filter(|n| !n.is_empty())?;
    Some([
        if out_of_lives {
            format!("Out of lives - watching {name}")
        } else {
            format!("Watching {name}")
        },
        format!("{next_key}: next player   {previous_key}: previous player"),
    ])
}

/// How far down the lines start, of the height. T08-120: the script's lines are at 0.77 to 0.85 and the prompt to come back at
/// 0.5, and the lines at 0.8 were written over the script's.
const WATCH_AT: f32 = 0.64;

/// Draws the lines low on the screen, over the picture.
pub(crate) fn draw(list: &mut DrawList, area: Rect, lines: &[String; 2]) {
    // T08-120: on a strip, as the script's lines are: yellow on sand and grass could not be read.
    let wide = crate::text_fit::width(&lines[0], 40.0)
        .max(crate::text_fit::width(&lines[1], 28.0))
        .min(area.w * 0.9)
        + 40.0;
    list.quads.push(ss2_ui::Quad {
        rect: Rect {
            x: area.x + (area.w - wide) / 2.0,
            y: area.y + area.h * WATCH_AT - 6.0,
            w: wide,
            h: 48.0 + 28.0 + 18.0,
        },
        color: Color([0.0, 0.0, 0.0, 0.55]),
    });
    for (i, (text, size, alpha)) in [(&lines[0], 40.0, 1.0), (&lines[1], 28.0, 0.8)]
        .into_iter()
        .enumerate()
    {
        list.texts.push(TextRun {
            pos: Vec2 {
                x: area.x + area.w / 2.0,
                y: area.y + area.h * WATCH_AT + i as f32 * 48.0,
            },
            text: text.clone().into(),
            size,
            color: Color([1.0, 0.95, 0.6, alpha]),
            align: TextAlign::Center,
            wrap: None,
            spans: Vec::new(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_shown_without_a_watched_player() {
        assert!(lines(false, None, "A", "B").is_none());
        assert!(lines(false, Some(""), "A", "B").is_none());
    }

    #[test]
    fn the_lines_name_the_player_and_the_keys() {
        let l = lines(false, Some("Ann"), "Mouse Button 2", "Space").unwrap();
        assert_eq!(l[0], "Watching Ann");
        assert!(l[1].contains("Mouse Button 2: next") && l[1].contains("Space: previous"));
    }

    /// T08-120: the lines were at 0.8 of the height, where the script's lines stand (0.77 to 0.85 of 1080).
    #[test]
    fn the_lines_are_above_the_scripts_lines() {
        let mut list = DrawList::default();
        let area = Rect {
            x: 0.0,
            y: 0.0,
            w: 1920.0,
            h: 1080.0,
        };
        draw(
            &mut list,
            area,
            &lines(false, Some("Ann"), "A", "B").unwrap(),
        );
        let last = list
            .texts
            .iter()
            .map(|t| t.pos.y + t.size)
            .fold(0.0, f32::max);
        assert!(last < 0.76 * 1080.0, "ends at {last}");
    }

    #[test]
    fn drawing_adds_two_texts() {
        let mut list = DrawList::default();
        let area = Rect {
            x: 0.0,
            y: 0.0,
            w: 1920.0,
            h: 1080.0,
        };
        draw(
            &mut list,
            area,
            &lines(true, Some("Ann"), "A", "B").unwrap(),
        );
        assert_eq!(list.texts.len(), 2);
    }
}
