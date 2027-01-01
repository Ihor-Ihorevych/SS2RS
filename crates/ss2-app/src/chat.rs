//! The co-op chat (T10-014b, our own look): the chat key opens a line at the lower left, Enter says it to everybody and
//! Escape drops it. What is said shows for ten seconds, longer while the line is open. The words go through the host
//! ([`crate::coop_app::CoopApp::say`]), so everybody reads them in the same order, the one who said them too.

use ss2_platform_api::{InputEvent, KeyCode};
use ss2_ui::DrawList;
use ss2_ui::coop_overlays::{ChatBox, ChatCommand, ChatConfig, ChatKey, ChatKind};

/// Where the lines end on a PC, canvas units from the top: above the script's lines, which stand at 830 to 910 (T08-120: at 880
/// the last rows of the chat were written over them).
const PC_BOTTOM: f32 = 800.0;

/// Where the lines end on a phone, canvas units: above the team's buttons and the move stick.
const TOUCH_BOTTOM: f32 = 300.0;

/// The room under the lines on a phone, canvas units.
const GAP: f32 = 12.0;

/// Ticks a second of the box's times.
const TICKS: f32 = 60.0;

/// The chat of the co-op game.
pub(crate) struct Chat {
    lines: ChatBox,
    /// The touch controls are on ([`Self::set_touch`]).
    touch: bool,
    /// What was typed and is not on its way yet.
    said: Option<String>,
    /// Time not yet made into a tick.
    owed: f32,
    /// A key went down since the line was opened: until then a repeat is the key that opened it, still held (T08-185).
    fresh: bool,
    /// The next text is that of such a repeat.
    drop_text: bool,
}

/// The box for a PC, or for a phone (`touch`).
fn config(touch: bool) -> ChatConfig {
    let pc = ChatConfig {
        bottom: PC_BOTTOM,
        max_message_chars: ss2_game::play::coop_replication::MAX_CHAT_CHARS,
        ..ChatConfig::default()
    };
    if touch {
        ChatConfig {
            bottom: TOUCH_BOTTOM,
            max_rows: 5,
            ..pc
        }
    } else {
        pc
    }
}

impl Default for Chat {
    fn default() -> Self {
        Self {
            lines: ChatBox::new(config(false)),
            touch: false,
            said: None,
            owed: 0.0,
            fresh: false,
            drop_text: false,
        }
    }
}

impl Chat {
    /// Whether the touch controls are on: the lines keep out of their way.
    pub(crate) fn set_touch(&mut self, touch: bool) {
        self.touch = touch;
        self.lines.set_config(config(touch));
    }

    /// Where the death lines may begin, canvas units from the top (T10-210): under the chat on a phone, where it stands at the
    /// top left as they do; anywhere on a PC.
    pub(crate) fn clear_below(&self) -> f32 {
        if self.touch { TOUCH_BOTTOM + GAP } else { 0.0 }
    }

    /// Open the line to type in.
    pub(crate) fn open(&mut self) {
        self.lines.open(false);
        self.fresh = false;
        self.drop_text = false;
    }

    /// Whether the line is open: the keyboard is the chat's then.
    pub(crate) fn is_open(&self) -> bool {
        self.lines.is_open()
    }

    /// Close the line and forget what was typed in it; the lines above stay.
    pub(crate) fn close(&mut self) {
        let _ = self.lines.handle_key(ChatKey::Escape);
    }

    /// A key or typed text while the line is open.
    pub(crate) fn input(&mut self, event: &InputEvent) {
        if let InputEvent::Key {
            pressed: true,
            repeat,
            ..
        } = event
        {
            self.fresh |= !repeat;
            self.drop_text = !self.fresh;
            if self.drop_text {
                return;
            }
        }
        let key = match event {
            InputEvent::Text(_) if std::mem::take(&mut self.drop_text) => return,
            InputEvent::Text(text) => return self.lines.handle_text(text),
            InputEvent::Key {
                key, pressed: true, ..
            } => key,
            _ => return,
        };
        let key = match key {
            KeyCode::Enter | KeyCode::NumpadEnter => ChatKey::Enter,
            KeyCode::Escape => ChatKey::Escape,
            KeyCode::Backspace => ChatKey::Backspace,
            KeyCode::Delete => ChatKey::Delete,
            KeyCode::ArrowLeft => ChatKey::Left,
            KeyCode::ArrowRight => ChatKey::Right,
            KeyCode::Home => ChatKey::Home,
            KeyCode::End => ChatKey::End,
            // Everybody is one team: there is nothing for Tab to switch.
            _ => return,
        };
        if let Some(ChatCommand::Send { text, .. }) = self.lines.handle_key(key) {
            self.said = Some(text);
        }
    }

    /// What was typed since the last call.
    pub(crate) fn take_said(&mut self) -> Option<String> {
        self.said.take()
    }

    /// `name` said `text`.
    pub(crate) fn heard(&mut self, name: &str, text: &str) {
        self.lines.push(ChatKind::Player, name, text);
    }

    /// A line of the game itself.
    pub(crate) fn note(&mut self, text: &str) {
        self.lines.push(ChatKind::System, "", text);
    }

    /// What the player said could not be sent.
    pub(crate) fn not_sent(&mut self, strings: &ss2_ui::l10n::StringTable) {
        // T10-196: in the player's language, as the sentence's key (`SS2RSMsg.ChatNotSent`) has a line for.
        let text = ss2_ui::own_text::say(strings, "Not sent: the host does not answer.");
        self.note(&text);
    }

    /// Let `dt` seconds pass.
    pub(crate) fn update(&mut self, dt: f32) {
        self.owed += dt.clamp(0.0, 1.0) * TICKS;
        while self.owed >= 1.0 {
            self.owed -= 1.0;
            self.lines.update();
        }
    }

    /// Draw what shows.
    pub(crate) fn draw(&self, list: &mut DrawList) {
        self.lines.draw_into(list);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(key: KeyCode) -> InputEvent {
        InputEvent::Key {
            key,
            pressed: true,
            repeat: false,
        }
    }

    fn texts(chat: &Chat) -> Vec<String> {
        let mut list = DrawList::default();
        chat.draw(&mut list);
        list.texts.iter().map(|t| t.text.to_string()).collect()
    }

    #[test]
    fn a_line_is_typed_and_said_with_enter_and_dropped_with_escape() {
        let mut chat = Chat::default();
        chat.input(&InputEvent::Text("lost".into()));
        assert!(texts(&chat).is_empty(), "closed: nothing is typed");
        chat.open();
        chat.input(&press(KeyCode::W));
        chat.input(&InputEvent::Text("Hi!".into()));
        chat.input(&press(KeyCode::Backspace));
        chat.input(&press(KeyCode::Enter));
        assert!(!chat.is_open());
        assert_eq!(chat.take_said().as_deref(), Some("Hi"));
        assert_eq!(chat.take_said(), None);
        // The numeric pad's Enter says it too (T10-170).
        chat.open();
        chat.input(&InputEvent::Text("5".into()));
        chat.input(&press(KeyCode::NumpadEnter));
        assert_eq!(chat.take_said().as_deref(), Some("5"));
        chat.open();
        chat.input(&InputEvent::Text("no".into()));
        chat.input(&press(KeyCode::Escape));
        assert!(!chat.is_open() && chat.take_said().is_none());
    }

    /// T08-185: the key that opened the line is held a little long: its repeats write nothing. A text without a key, from the
    /// keyboard of a phone, is written at once.
    #[test]
    fn the_key_that_opened_the_line_writes_nothing_while_it_is_held() {
        let mut chat = Chat::default();
        let typed = |chat: &mut Chat, key, text: &str, repeat| {
            chat.input(&InputEvent::Key {
                key,
                pressed: true,
                repeat,
            });
            chat.input(&InputEvent::Text(text.into()));
        };
        chat.open();
        typed(&mut chat, KeyCode::T, "t", true);
        typed(&mut chat, KeyCode::T, "t", true);
        typed(&mut chat, KeyCode::H, "h", false);
        typed(&mut chat, KeyCode::H, "h", true);
        chat.input(&press(KeyCode::Enter));
        assert_eq!(chat.take_said().as_deref(), Some("hh"));
        chat.open();
        chat.input(&InputEvent::Text("phone".into()));
        chat.input(&press(KeyCode::Enter));
        assert_eq!(chat.take_said().as_deref(), Some("phone"));
    }

    /// T08-120: the last rows of the chat were written over the script's lines, which stand at 830 to 910.
    #[test]
    fn the_chat_ends_above_the_scripts_lines() {
        let mut chat = Chat::default();
        for i in 0..20 {
            chat.heard("Ann", &format!("line number {i} of a long talk"));
        }
        let mut list = DrawList::default();
        chat.draw(&mut list);
        let bottom = list
            .quads
            .iter()
            .map(|q| q.rect.y + q.rect.h)
            .fold(0.0, f32::max);
        assert!(bottom <= 815.0, "the box ends at {bottom}");
    }

    /// T10-196: the note that a line did not get through is in the player's language (its key had lines; the note was English).
    #[test]
    fn the_not_sent_note_is_in_the_players_language() {
        let mut chat = Chat::default();
        chat.not_sent(&ss2_ui::l10n::StringTable::new());
        assert_eq!(texts(&chat), ["Not sent: the host does not answer."]);
        let mut chat = Chat::default();
        chat.not_sent(&ss2_ui::l10n::own_table("deu"));
        assert_eq!(
            texts(&chat),
            ["Nicht gesendet: Der Gastgeber antwortet nicht."]
        );
        let mut chat = Chat::default();
        chat.not_sent(&ss2_ui::l10n::own_table("rus"));
        assert_eq!(texts(&chat), ["Не отправлено: хост не отвечает."]);
    }

    #[test]
    fn what_is_heard_shows_with_the_name_and_goes() {
        let mut chat = Chat::default();
        chat.heard("Ann", "over here");
        assert_eq!(texts(&chat), ["Ann: over here"]);
        for _ in 0..12 {
            chat.update(1.0);
        }
        assert!(texts(&chat).is_empty());
    }
}
