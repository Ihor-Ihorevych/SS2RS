//! What the player is told when the card runs short of memory in play (T04-157). The sentences stand in `ss2_ui::own_text::MESSAGES` too, which
//! puts them into the player's language, and they name the rows of the options as those are labelled (T10-227).

/// Each pixel has `now` samples, and had `was`.
pub(crate) fn less_smoothing(was: u32, now: u32) -> String {
    format!(
        "The graphics card is short of memory: anti-aliasing went from {was}x to {now}x. Lower the Texture detail or the Resolution in the \
         video options to get it back."
    )
}

/// The world is drawn at `scale` of the window's size.
pub(crate) fn smaller_picture(scale: f32) -> String {
    format!(
        "The graphics card is short of memory: the 3D picture is drawn at {:.0} % of the window. Lower the Resolution in the video options \
         to get it back.",
        scale * 100.0
    )
}

/// Nothing is left to give up.
pub(crate) const NO_ROOM_FOR_PICTURE: &str = "The graphics card has no memory left for the 3D picture. Lower the Resolution and the \
     Texture detail in the video options.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_is_said_in_the_players_language() {
        let table = ss2_ui::l10n::own_table("rus");
        for (text, held) in [
            (less_smoothing(8, 4), "8x до 4x"),
            (smaller_picture(0.8), "80 %"),
            (NO_ROOM_FOR_PICTURE.to_owned(), "видеокарты"),
        ] {
            let said = ss2_ui::own_text::say(&table, &text);
            assert!(said != text && said.contains(held), "{said}");
        }
    }
}
