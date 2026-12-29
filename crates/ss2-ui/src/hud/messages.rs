//! The lines the HUD shows for a while: what a level script made the player, Netricsa or a puppet say (T10-003;
//! `docs/re/hud-classes.md` section 5, `CConversationHudElement`) and the "picked up" line
//! (`CItemPickedHudElement`).
//!
//! **From the original** (`CConversationHudElement`): the lines wait in a queue; when nothing is shown the next
//! one is taken, shown for the seconds its script gave (`stay`) and cleared; only then does the next one start.
//! The line sits in a 400 by 60 box centred at (320, 386) of the 640 x 480 canvas, centred, in
//! `SeriousVerdana_HD` at scale 0.175 (the three `*Conversation.tfx` files agree on all of it).
//! `CItemPickedHudElement` keeps one line: picking up the **same item again within its effect's duration adds to
//! the amount** shown, anything else replaces the line.
//!
//! With the text effect files read (T10-058, `textfx`) the lines are drawn as the original does: the pickup line by
//! `ItemPicked.tfx` (its place, size and colour change over its 2.9 seconds; picking up the same item again starts the
//! effect again, but not from its beginning), the conversation lines by their files, which have no effects and so no
//! fade at all.
//!
//! **Chosen, not read**: when the files are not read, a fade in of [`FADE_IN`] seconds and a fade out of
//! [`FADE_OUT`] seconds, the stay of a line whose script gave none ([`DEFAULT_STAY`]) and the stay of the pickup
//! line ([`PICKUP_STAY`]); the pickup line's "full" form is [`PickupLine::full`].

use std::collections::VecDeque;

use crate::draw::Color;

/// Who says a line (`Talker`): decides the shadow colour only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Talker {
    /// Netricsa (`SayNetricsa`): the shadow of its `.tfx` is a dark blue (0xFF000081).
    Netricsa,
    /// The player (`SayPlayer`).
    Player,
    /// A puppet (`SayPuppet`).
    Puppet,
}

/// Seconds a line fades in.
pub const FADE_IN: f32 = 0.25;
/// Seconds a line fades out at the end of its stay.
pub const FADE_OUT: f32 = 0.5;
/// Seconds a line stays when its script gave none.
pub const DEFAULT_STAY: f32 = 4.0;
/// Seconds the pickup line stays after the last pickup, and the window in which the same item adds up.
pub const PICKUP_STAY: f32 = 2.0;
/// Lines kept waiting; the oldest is dropped beyond this.
pub const MAX_QUEUED: usize = 8;
/// Seconds a line said while the sound is held (a lost focus) may wait for it to come back: the mixer drops a one-shot
/// that waited this long (`ss2_audio::STALE_HELD_MS`), so its voice never comes and its line must not show late.
pub const HELD_LINE_STALE: f32 = 2.0;

/// A line being shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    /// Who says it.
    pub talker: Talker,
    /// The text.
    pub text: String,
    /// Seconds since it appeared.
    pub age: f32,
    /// Seconds it stays.
    pub stay: f32,
}

impl Shown {
    /// The opacity now, 0 to 1: a fade in, full, a fade out over the last [`FADE_OUT`] seconds.
    pub fn opacity(&self) -> f32 {
        fade(self.age, self.stay)
    }
}

/// The opacity of something `age` seconds into a stay of `stay` seconds.
pub fn fade(age: f32, stay: f32) -> f32 {
    let fade_in = (age / FADE_IN).clamp(0.0, 1.0);
    let fade_out = ((stay - age) / FADE_OUT).clamp(0.0, 1.0);
    fade_in.min(fade_out)
}

/// The queue of spoken lines.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MessageLog {
    queue: VecDeque<(Talker, String, f32)>,
    shown: Option<Shown>,
    /// While the sound is held: the seconds so far and the lines said meanwhile, each with the seconds at which it was said.
    held: Option<Held>,
}

/// The lines said while the sound is held (T10-196).
#[derive(Clone, Debug, Default, PartialEq)]
struct Held {
    elapsed: f32,
    lines: Vec<(f32, Talker, String, f32)>,
}

impl MessageLog {
    /// Queue a line. `stay` is the script's seconds (0 or less: [`DEFAULT_STAY`]). An empty text is ignored.
    pub fn say(&mut self, talker: Talker, text: &str, stay: f32) {
        let text = super::text::strip_key(text);
        if text.trim().is_empty() {
            return;
        }
        let stay = if stay.is_finite() && stay > 0.0 {
            stay
        } else {
            DEFAULT_STAY
        };
        if let Some(held) = &mut self.held {
            // The voice of this line waits too (or is dropped, if the wait is long): the line is not shown yet.
            if held.lines.len() >= MAX_QUEUED {
                held.lines.remove(0);
            }
            held.lines
                .push((held.elapsed, talker, text.to_owned(), stay));
            return;
        }
        self.enqueue(talker, text.to_owned(), stay);
    }

    fn enqueue(&mut self, talker: Talker, text: String, stay: f32) {
        if self.queue.len() >= MAX_QUEUED {
            self.queue.pop_front();
        }
        self.queue.push_back((talker, text, stay));
    }

    /// The sound is held (`true`: the window lost its focus) or goes on again. While it is held the shown line does not
    /// age and none starts, as the voice that goes with it waits where it is; a line said meanwhile waits too, and when the
    /// sound is back it is shown only if its voice has not waited [`HELD_LINE_STALE`] seconds (the mixer drops it then).
    pub fn hold(&mut self, held: bool) {
        match (held, self.held.is_some()) {
            (true, false) => self.held = Some(Held::default()),
            (false, true) => {
                let Some(held) = self.held.take() else {
                    return;
                };
                for (at, talker, text, stay) in held.lines {
                    if held.elapsed - at <= HELD_LINE_STALE {
                        self.enqueue(talker, text, stay);
                    }
                }
            }
            _ => {}
        }
    }

    /// Whether the lines are held (the sound is).
    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }

    /// Advance `dt` seconds: age the shown line, end it when its stay is over, start the next one.
    pub fn update(&mut self, dt: f32) {
        if let Some(held) = &mut self.held {
            held.elapsed += dt.max(0.0);
            return;
        }
        if let Some(shown) = &mut self.shown {
            shown.age += dt.max(0.0);
            if shown.age >= shown.stay {
                self.shown = None;
            }
        }
        if self.shown.is_none()
            && let Some((talker, text, stay)) = self.queue.pop_front()
        {
            self.shown = Some(Shown {
                talker,
                text,
                age: 0.0,
                stay,
            });
        }
    }

    /// The line being shown.
    pub fn shown(&self) -> Option<&Shown> {
        self.shown.as_ref()
    }

    /// Lines waiting behind the shown one.
    pub fn waiting(&self) -> usize {
        self.queue.len()
    }

    /// Forget every line (a level change).
    pub fn clear(&mut self) {
        self.queue.clear();
        self.shown = None;
        if let Some(held) = &mut self.held {
            held.lines.clear();
        }
    }
}

/// The "picked up" line.
#[derive(Clone, Debug, PartialEq)]
pub struct PickupLine {
    name: String,
    amount: i64,
    /// `name` and `amount` as shown, rebuilt when an item is picked up (not every frame).
    label: String,
    /// Seconds since the line's effect started.
    age: f32,
    /// Seconds since the last pickup.
    since_last: f32,
    active: bool,
    /// Seconds the line lasts and seconds of its appearing state (the effect file's, or the stand-ins).
    stay: f32,
    intro: f32,
}

impl Default for PickupLine {
    fn default() -> Self {
        Self {
            name: String::new(),
            amount: 0,
            label: String::new(),
            age: 0.0,
            since_last: 0.0,
            active: false,
            stay: PICKUP_STAY,
            intro: FADE_IN,
        }
    }
}

impl PickupLine {
    /// Use the effect file's times: the line lasts `stay` seconds and its appearing state `intro` seconds.
    pub fn set_timing(&mut self, stay: f32, intro: f32) {
        self.stay = stay.max(0.0);
        self.intro = intro.max(0.0);
    }

    /// An item was picked up: `amount` of `name` (an amount of 0 shows the name alone). The same name within the
    /// line's duration of the last pickup adds to the amount and starts the effect again, but not from its
    /// beginning: from the shorter of its appearing state and the time since the last pickup (as the original does);
    /// another name (or a line that ended) replaces it and starts the effect from the beginning.
    pub fn picked(&mut self, name: &str, amount: i64) {
        if self.active && self.since_last <= self.stay && self.name == name {
            self.amount = self.amount.saturating_add(amount);
            self.age = self.intro.min(self.since_last);
        } else {
            self.name.clear();
            self.name.push_str(name);
            self.amount = amount;
            self.age = 0.0;
        }
        self.label.clear();
        self.label.push_str(&self.name);
        if self.amount != 0 {
            self.label.push(' ');
            self.label.push_str(&self.amount.to_string());
        }
        self.since_last = 0.0;
        self.active = true;
    }

    /// An item was picked up and the player cannot take more of it (T09-491): the line reads `name full` (`full` being
    /// the translated word) and starts its effect from the beginning. As in the original it does not touch what the
    /// next pickup adds up to: the item, the amount and the time of the last pickup stay as they were.
    pub fn full(&mut self, name: &str, full: &str) {
        self.label.clear();
        self.label.push_str(name);
        self.label.push(' ');
        self.label.push_str(full);
        self.age = 0.0;
        self.active = true;
    }

    /// Advance `dt` seconds.
    pub fn update(&mut self, dt: f32) {
        if self.active {
            let dt = dt.max(0.0);
            self.age += dt;
            self.since_last += dt;
            if self.age >= self.stay {
                self.active = false;
            }
        }
    }

    /// The line's text (`name amount`) and its opacity (the stand-in fade), while it is up.
    pub fn shown(&self) -> Option<(&str, f32)> {
        self.active
            .then(|| (self.label.as_str(), fade(self.age, self.stay)))
    }

    /// The line's text and the seconds since its effect started, while it is up.
    pub fn shown_age(&self) -> Option<(&str, f32)> {
        self.active.then_some((self.label.as_str(), self.age))
    }

    /// The name and the summed amount of the line, while it is up.
    pub fn item(&self) -> Option<(&str, i64)> {
        self.active.then_some((self.name.as_str(), self.amount))
    }

    /// Forget the line.
    pub fn clear(&mut self) {
        self.active = false;
    }
}

/// The shadow colour of a talker's line.
pub fn shadow_of(talker: Talker) -> Color {
    match talker {
        // 0xFF000081 of the Netricsa effect file.
        Talker::Netricsa => Color([0.0, 0.0, 129.0 / 255.0, 1.0]),
        // The other two files have a transparent shadow; a black one is drawn for legibility (chosen).
        Talker::Player | Talker::Puppet => Color([0.0, 0.0, 0.0, 1.0]),
    }
}
