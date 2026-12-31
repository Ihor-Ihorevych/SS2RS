//! A guess of how wide a name is drawn (T08-120): the font's metrics are not known where a name is put on the screen, so a
//! name that is wider than its place is cut by this guess. The widths are those of the placeholder font (Inter) to within a few
//! per cent (a test measures them): a letter's width in em, and an em is the size of a run.

/// The width of `c` in em of the font.
fn em_of(c: char) -> f32 {
    match c {
        'i' | 'j' | 'l' | '!' | '|' | '.' | ',' | ':' | ';' | '\'' | '`' => 0.28,
        ' ' | 'f' | 't' | 'r' | 'I' | '(' | ')' | '[' | ']' | '-' => 0.38,
        'm' | 'w' | 'M' | 'W' | '@' | '%' => 0.85,
        c if c.is_ascii_digit() => 0.58,
        // Chinese, Japanese and Korean letters are as wide as they are tall.
        c if (c as u32) >= 0x2E80 => 1.0,
        'ж' | 'м' | 'ф' | 'ш' | 'щ' | 'ы' | 'ю' | 'Ж' | 'М' | 'Ф' | 'Ш' | 'Щ' | 'Ы' | 'Ю' => {
            0.85
        }
        c if c.is_uppercase() => 0.7,
        // The small Cyrillic letters are a little wider than the Latin ones.
        'а'..='ӿ' => 0.58,
        _ => 0.55,
    }
}

/// How many canvas units `text` takes in a run of `size`.
pub(crate) fn width(text: &str, size: f32) -> f32 {
    text.chars().map(em_of).sum::<f32>() * size
}

/// `text` cut, with an ellipsis, so that it takes no more than `room` canvas units in a run of `size`.
pub(crate) fn fit(text: &str, size: f32, room: f32) -> String {
    if width(text, size) <= room {
        return text.to_owned();
    }
    let dots = width("…", size);
    let mut out = String::new();
    let mut used = dots;
    for c in text.chars() {
        used += em_of(c) * size;
        if used > room {
            break;
        }
        out.push(c);
    }
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T10-203: the guess was a quarter too small, so strips were narrower than their lines and subtitles ran over the screen.
    #[test]
    fn the_guess_is_near_what_the_font_takes() {
        for text in [
            "Mouse Button 2: next player   Space: previous player",
            "Watching AnnTheKleerHunte",
            "SeriousSamTheHero0012345",
            "Find the way to the temple and destroy the generators.",
            "Find den Weg zum Tempel und zerstöre die Generatoren.",
            "Прыжок: быстрее. Меню: пауза",
            "АннаМисливиця10123456789",
            "THE WHOLE TEAM IS DEAD",
        ] {
            let (guess, drawn) = (width(text, 30.0), ss2_render::text_width(text, 30.0));
            let part = guess / drawn;
            assert!((0.93..1.12).contains(&part), "{text}: {guess} of {drawn}");
        }
    }

    #[test]
    fn a_name_that_fits_is_left_alone() {
        assert_eq!(fit("Sam", 30.0, 400.0), "Sam");
    }

    #[test]
    fn a_wide_name_is_cut_to_its_room_and_a_dot_dot_dot_ends_it() {
        let name = "WWWWWWWWWWWWWWWWWWWWWWWW";
        let cut = fit(name, 30.0, 300.0);
        assert!(cut.ends_with('…') && cut.chars().count() < name.chars().count());
        assert!(width(&cut, 30.0) <= 300.0 + 1.0, "{}", width(&cut, 30.0));
    }

    #[test]
    fn capitals_and_cyrillic_are_wider_than_small_letters() {
        assert!(width("ABCDEF", 30.0) > width("abcdef", 30.0));
        assert!(width("АБВГДЕ", 30.0) > width("abcdef", 30.0));
        assert!(width("日本語", 30.0) > width("abc", 30.0));
    }
}
