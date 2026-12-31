//! Android's input queue while a gamepad is there (T03-111). `winit` takes every event of it and passes on neither
//! sticks nor triggers, so with a pad attached this reads the queue first, in the window loop's `new_events`: the pad's
//! events through [`AndroidPads`], and the fingers and an attached keyboard's keys, which wait in the same queue, as
//! `winit` would have told them. Without a pad it touches nothing.

use std::time::{Duration, Instant};

use android_activity::input::{
    Axis, InputEvent as RawEvent, KeyAction, KeyEvent, KeyMapChar, MotionAction, MotionEvent,
    Pointer,
};
use android_activity::{AndroidApp, InputStatus};
use ss2_platform_api::{InputEvent, KeyCode};
use winit::event::TouchPhase;

use super::android_pads::{AndroidPads, RawAxes, RawKey, is_pad_source, keyboard_key};
use super::{GamepadConfig, GamepadTranslator, shared_stick_dead_zone};
use crate::{input, system_ui};

/// How often the system is asked which pads there are.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// How seldom a button the window library took is written to the log.
const MISS_NOTE_EVERY: Duration = Duration::from_secs(10);

/// Android's codes of the Back key and of the volume keys.
const BACK: u32 = 4;
const VOLUME: [u32; 3] = [24, 25, 164];

/// The pads of an Android device, read from the app's input queue.
pub struct AndroidInput {
    app: AndroidApp,
    pads: AndroidPads,
    looked: Option<Instant>,
    /// How much input had been thrown away unseen at the last look ([`system_ui::dropped_inputs`]).
    drops: u32,
    /// The window library got a pad's button and it was not known whose: what the pads hold is let go of.
    missed: bool,
    /// When a button the library took was last written to the log, and how many were taken since.
    miss_noted: Option<Instant>,
    misses: u32,
}

impl AndroidInput {
    /// The reader of the registered activity's queue. The mapping text is for `gilrs`, which has no part in this.
    ///
    /// # Errors
    /// If no activity was registered ([`crate::android::set_app`]).
    pub fn new(config: GamepadConfig, _mappings: Option<&str>) -> Result<Self, String> {
        let app = crate::android::app().ok_or("the Android activity was not registered")?;
        let translator =
            GamepadTranslator::new(config).with_stick_dead_zone(shared_stick_dead_zone().clone());
        Ok(Self {
            app,
            pads: AndroidPads::new(translator),
            looked: None,
            drops: system_ui::dropped_inputs(),
            missed: false,
            miss_noted: None,
            misses: 0,
        })
    }

    /// The window library got a pad's button before this: it is read here from now on, and the button itself is told
    /// here as the pad's (T03-145). Only when whose it was is not known (several pads) is everything the pads hold let go
    /// of, as the end of a press may be lost.
    pub fn missed_key(&mut self, code: u32, pressed: bool, repeat: bool) -> Vec<InputEvent> {
        self.misses += 1;
        let now = Instant::now();
        if self
            .miss_noted
            .is_none_or(|at| now.duration_since(at) >= MISS_NOTE_EVERY)
        {
            tracing::info!(
                "gamepad: the window library took a pad button (key code {code}, {}) before the queue was read here; {} since the last note",
                if pressed { "down" } else { "up" },
                self.misses
            );
            self.miss_noted = Some(now);
            self.misses = 0;
        }
        self.looked = None;
        self.pads
            .missed_key(code, pressed, repeat)
            .unwrap_or_else(|| {
                self.missed = true;
                Vec::new()
            })
    }

    /// Everything in the queue, if there is a pad.
    pub fn poll(&mut self, out: &mut Vec<InputEvent>) {
        self.look(out);
        let drops = system_ui::dropped_inputs();
        if std::mem::replace(&mut self.drops, drops) != drops || std::mem::take(&mut self.missed) {
            out.extend(self.pads.release_all());
        }
        if !self.pads.any() {
            return;
        }
        let Ok(mut events) = self.app.input_events_iter() else {
            return;
        };
        let (app, pads) = (&self.app, &mut self.pads);
        while events.next(|event| match event {
            RawEvent::KeyEvent(key) => take_key(app, pads, key, out),
            RawEvent::MotionEvent(motion) => take_motion(pads, motion, out),
            _ => InputStatus::Unhandled,
        }) {}
        if !out.is_empty() {
            super::used(self.pads.make());
        }
    }

    /// [`Self::poll`] while the window does not have the focus: a pad's coming and going is told, not what it does.
    pub fn poll_unfocused(&mut self, out: &mut Vec<InputEvent>) {
        self.poll(out);
        self.pads.release_all();
        out.retain(|event| {
            !matches!(
                event,
                InputEvent::GamepadButton { .. } | InputEvent::GamepadAxis { .. }
            )
        });
    }

    /// Releases of everything the pads hold.
    pub fn release_all(&mut self, out: &mut Vec<InputEvent>) {
        out.extend(self.pads.release_all());
    }

    /// Ask the system for its pads, now and then.
    fn look(&mut self, out: &mut Vec<InputEvent>) {
        let now = Instant::now();
        if self
            .looked
            .is_some_and(|at| now.duration_since(at) < LOOK_EVERY)
        {
            return;
        }
        self.looked = Some(now);
        if let Some(listed) = system_ui::system_ui().and_then(|ui| ui.pads()) {
            out.extend(self.pads.list(&listed));
        }
    }
}

/// One key event.
fn take_key(
    app: &AndroidApp,
    pads: &mut AndroidPads,
    key: &KeyEvent<'_>,
    out: &mut Vec<InputEvent>,
) -> InputStatus {
    let code: u32 = key.key_code().into();
    // The volume keys stay the system's.
    if VOLUME.contains(&code) {
        return InputStatus::Unhandled;
    }
    let pressed = key.action() == KeyAction::Down;
    let repeat = pressed && key.repeat_count() > 0;
    let raw = RawKey {
        device: key.device_id(),
        source: key.source().into(),
        code,
        pressed,
        repeat,
    };
    if let Some(events) = pads.key(raw) {
        out.extend(events);
        return InputStatus::Handled;
    }
    let named = if code == BACK {
        Some(KeyCode::Escape)
    } else {
        keyboard_key(code)
    };
    if let Some(key) = named {
        out.push(InputEvent::Key {
            key,
            pressed,
            repeat,
        });
    }
    if pressed
        && code != BACK
        && let Ok(map) = app.device_key_character_map(key.device_id())
        && let Ok(KeyMapChar::Unicode(typed)) = map.get(key.key_code(), key.meta_state())
        && let Some(text) = input::printable_text(typed.encode_utf8(&mut [0; 4]))
    {
        out.push(InputEvent::Text(text));
    }
    InputStatus::Handled
}

/// One motion event: a pad's axes, or fingers.
fn take_motion(
    pads: &mut AndroidPads,
    motion: &MotionEvent<'_>,
    out: &mut Vec<InputEvent>,
) -> InputStatus {
    let source = motion.source();
    if source.is_joystick_class() {
        if is_pad_source(source.into()) && motion.action() == MotionAction::Move {
            let at = motion.pointer_at_index(0);
            // One event tells all that moved since the last frame. A tap of the cross or a trigger that was shorter than that
            // is only in what came before (T03-128).
            for before in at.history() {
                let axes = axes_of(|axis| before.axis_value(axis));
                out.extend(pads.axes(motion.device_id(), &axes));
            }
            let axes = axes_of(|axis| at.axis_value(axis));
            out.extend(pads.axes(motion.device_id(), &axes));
        }
        return InputStatus::Handled;
    }
    let phase = match motion.action() {
        MotionAction::Down | MotionAction::PointerDown => TouchPhase::Started,
        MotionAction::Up | MotionAction::PointerUp => TouchPhase::Ended,
        MotionAction::Move => TouchPhase::Moved,
        MotionAction::Cancel => TouchPhase::Cancelled,
        _ => return InputStatus::Handled,
    };
    let mut touch = |finger: Pointer<'_>| {
        let (x, y) = (f64::from(finger.x()), f64::from(finger.y()));
        out.push(input::touch_event(finger.pointer_id() as u64, phase, x, y));
    };
    match phase {
        // One finger landed or lifted; the others are only along.
        TouchPhase::Started | TouchPhase::Ended => {
            touch(motion.pointer_at_index(motion.pointer_index()));
        }
        TouchPhase::Moved | TouchPhase::Cancelled => motion.pointers().for_each(touch),
    }
    InputStatus::Handled
}

fn axes_of(value: impl Fn(Axis) -> f32) -> RawAxes {
    RawAxes {
        left: (value(Axis::X), value(Axis::Y)),
        z_rz: (value(Axis::Z), value(Axis::Rz)),
        rx_ry: (value(Axis::Rx), value(Axis::Ry)),
        hat: (value(Axis::HatX), value(Axis::HatY)),
        left_trigger: (value(Axis::Ltrigger), value(Axis::Brake)),
        right_trigger: (value(Axis::Rtrigger), value(Axis::Gas)),
    }
}
