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

/// Draws the lines low on the screen, over the picture.
pub(crate) fn draw(list: &mut DrawList, area: Rect, lines: &[String; 2]) {
    for (i, (text, size, alpha)) in [(&lines[0], 40.0, 1.0), (&lines[1], 28.0, 0.8)]
        .into_iter()
        .enumerate()
    {
        list.texts.push(TextRun {
            pos: Vec2 {
                x: area.x + area.w / 2.0,
                y: area.y + area.h * 0.8 + i as f32 * 48.0,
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
