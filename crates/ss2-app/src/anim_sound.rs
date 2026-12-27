//! What animations sound like (roadmap T06-030, T06-016).
//!
//! * A **puppet's** shot, swing, roar or fall is a **sound event** of the animation it plays, naming
//!   an event of its model's sound scheme. It plays as the drawn animation passes the event, from
//!   where the puppet is, as far as the puppet's parameters say.
//! * Its **footstep events** (`SAnimEventStep`) play `Step` of the sound scheme of the ground's
//!   material under it, and the same material's `Step` effect (T04-110, [`CombatFx::Step`], handed back to be
//!   drawn like the splash below). Both are at the foot that comes down: the attachment slot the event names, as
//!   the puppet is drawn (T06-035; the puppet's own place when its model has no such slot). In shallow
//!   water (T07-065) it is the water's own step instead, as for the player: `Step` of the shallow-water
//!   material at the surface, with its splash grown by the puppet's `pfx_fStepEffectStretch`
//!   ([`CombatFx::Wade`], handed back to be drawn); deeper than 0.6 of the body there is none.
//! * A puppet's sounds have their **sources** on it and move with it (T06-090): an event of its voice ([`AnimCue::Voice`]) is
//!   handed to its cries ([`AnimAudio::take_spoken`]), so that the two cut each other; every other event takes the next of
//!   four in turn ([`SOURCES`]), so that the fifth cuts the first. The original's second source, that of the moving loop,
//!   plays the footfalls of a few big puppets; here they take one of the four (a **stand-in**).
//! * A sound whose scheme alternative **loops** (the machine gun turret's `Fire`) goes on while
//!   the animation that started it plays, and stops when the puppet plays something else
//!   (T09-233).
//! * A **static model** plays the sound events of the clip a script gave it (the switches) or its record starts it with (an
//!   advertisement, a mechanic's arm), as far as its record says; one that loops goes on until the clip is over (the turning
//!   walls of the jungle arena, T06-069).
//!
//! Presentation only: it follows what is drawn (`crate::puppet_render::playing`) and the clips the
//! scripts started.

use std::collections::{BTreeMap, BTreeSet};

use std::time::Duration;

use ss2_audio_api::{Audio, VoiceId, VoiceUpdate};
use ss2_core::math::Vec3;
use ss2_game::combat_fx::{CombatFx, Surface, SurfaceImpact};
use ss2_game::combat_fx_data::{
    PuppetSoundOverrides, SoundRange, puppet_sound_overrides, puppet_step_stretch,
};
use ss2_game::entities::{GameplayWorld, MacroAnimMode};
use ss2_game::fluids::{StepIn, step_in};
use ss2_game::weapon_contact::WeaponContact;
use ss2_game::world_sounds::SHALLOW_WATER_MATERIAL;
use ss2_physics::query::PhysMaterialId;
use ss2_sim::EntityId;
use ss2_vfs::{Vfs, VfsPath};

use crate::game_sound::SoundRng;
use crate::model_sounds::{AnimCue, anim_sounds};
use crate::puppet_render::{Playing, resolve_model_path};
use crate::weapon_loops::ContactAudio;
use crate::world_sound::{SchemeBook, Voices, placed};

/// The event of a material's scheme played for a footstep.
const STEP_EVENT: &str = "Step";
/// The most animation sounds at once. Only a bound: which of them are heard is the mixer's choice, by loudness (T06-069; it was
/// 16, taken in turn, so that the swings of a horde far away cut the shot of the enemy beside the player). **Chosen.**
const VOICES: usize = 64;
/// The most static models' animation sounds at once. **Chosen.**
const STATIC_VOICES: usize = 32;
/// How far into a newly started animation an event still counts, seconds.
pub(crate) const LATE: f32 = 0.1;
/// The sound sources a puppet's animations take in turn.
const SOURCES: usize = 4;
/// How long a looping animation sound fades out when its animation ends.
const LOOP_CUT: Duration = Duration::from_millis(15);

/// The animation sounds of one model: by animation name (lower case), when and what.
struct Table {
    model: String,
    clips: BTreeMap<String, Vec<(f32, AnimCue, bool)>>,
    /// A puppet's own hearing ranges.
    ranges: PuppetSoundOverrides,
    /// How big its step's splash in water is (`pfx_fStepEffectStretch`).
    step_stretch: f32,
}

/// One clip a static model plays, as it is now.
struct StaticClip<'a> {
    model: &'a str,
    position: Vec3,
    range: SoundRange,
    /// The tick it started at.
    started: u64,
    /// Seconds into it, not wrapped.
    at: f32,
    length: Option<f32>,
    looped: bool,
}

impl StaticClip<'_> {
    /// Whether it has run to its end.
    fn over(&self) -> bool {
        !self.looped && self.length.is_some_and(|length| self.at >= length)
    }
}

/// The animation sounds of the level being played.
pub(crate) struct AnimAudio {
    book: SchemeBook,
    /// By parameter file; `None` for one without a model that has any.
    tables: BTreeMap<String, Option<Table>>,
    /// Each puppet's animation and how far it was heard.
    heard: BTreeMap<EntityId, (String, f32)>,
    voices: Voices,
    /// The looping sound each puppet's animation started, by the animation (T09-233).
    loops: BTreeMap<EntityId, (String, VoiceId)>,
    /// The sound sources of each puppet's animations, and which is next (T06-090).
    sources: BTreeMap<EntityId, ([Option<VoiceId>; SOURCES], usize)>,
    /// The voices [`Self::hear`] started on the puppets' own voice sources, by puppet.
    spoken: Vec<(EntityId, VoiceId)>,
    /// The puppets' footsteps, on their own sources so they cut nothing else off.
    steps: ContactAudio,
    /// The static models' tables, by model file.
    static_tables: BTreeMap<String, Option<Table>>,
    /// How far each static model's script clip (and when it started) was heard.
    static_heard: BTreeMap<(EntityId, String), (u64, f32)>,
    static_voices: Voices,
    /// The looping sound each static model's clip started.
    static_loops: BTreeMap<(EntityId, String), VoiceId>,
    rng: SoundRng,
    /// `GameplayWorld::roster_serial` last prepared for.
    roster: Option<u64>,
}

impl AnimAudio {
    /// Another game in the same level (T02-049): what was read is kept, nothing sounds.
    pub(crate) fn begun_anew(self) -> Self {
        Self {
            book: self.book,
            tables: self.tables,
            static_tables: self.static_tables,
            steps: self.steps.begun_anew(),
            ..Self::new(Vec::new())
        }
    }

    /// For a level whose static materials are `materials`.
    pub(crate) fn new(materials: Vec<String>) -> Self {
        Self {
            book: SchemeBook::default(),
            tables: BTreeMap::new(),
            heard: BTreeMap::new(),
            voices: Voices::new(VOICES),
            loops: BTreeMap::new(),
            sources: BTreeMap::new(),
            spoken: Vec::new(),
            steps: ContactAudio::new(materials),
            static_tables: BTreeMap::new(),
            static_heard: BTreeMap::new(),
            static_voices: Voices::new(STATIC_VOICES),
            static_loops: BTreeMap::new(),
            rng: SoundRng::new(0xA71_0030),
            roster: None,
        }
    }

    /// Ask the bank for the level's footsteps and for what the static models its scripts animate
    /// sound like.
    pub(crate) fn prepare(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        gameplay: &GameplayWorld,
    ) {
        self.steps.prepare(audio, vfs, STEP_EVENT);
        self.steps
            .prepare_material(audio, vfs, SHALLOW_WATER_MATERIAL, STEP_EVENT);
        // T06-009: the plants that sway by themselves among them, or each one's model is read when it first plays.
        for model in gameplay.animated_static_models() {
            self.static_table(audio, vfs, model);
            ss2_platform::system_ui::answer_input();
        }
    }

    /// Ask the bank for what the level's puppets' animations play, when they changed.
    pub(crate) fn sync(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, gameplay: &GameplayWorld) {
        if self.roster == Some(gameplay.roster_serial()) {
            return;
        }
        self.roster = Some(gameplay.roster_serial());
        for path in gameplay
            .alive_puppets()
            .filter_map(|p| p.params_path.as_deref())
        {
            self.table(audio, vfs, path);
        }
    }

    /// Ask the bank for what the animations of the puppets with the parameter file `params` play, so that the
    /// first of them to appear does not (T03-047).
    pub(crate) fn prepare_kind(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, params: &str) {
        self.table(audio, vfs, params);
    }

    fn table(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, params: &str) {
        if self.tables.contains_key(params) {
            return;
        }
        let table = VfsPath::new(params)
            .ok()
            .and_then(|p| resolve_model_path(vfs, &p))
            .and_then(|model| read_table(&mut self.book, audio, vfs, model))
            .map(|table| Table {
                ranges: puppet_sound_overrides(vfs, params),
                step_stretch: puppet_step_stretch(vfs, params),
                ..table
            });
        self.tables.insert(params.to_owned(), table);
    }

    fn static_table(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, model: &str) {
        if !self.static_tables.contains_key(model) {
            let table = read_table(&mut self.book, audio, vfs, model.to_owned());
            self.static_tables.insert(model.to_owned(), table);
        }
    }

    /// Play the events the puppets' animations have passed since the last frame. `ground` is the
    /// material under a place, `foot` where a puppet's attachment slot is as it is drawn;
    /// footsteps out of earshot of `ears` are left out. Gives back the
    /// splashes of the steps taken in water, for the particles to draw.
    pub(crate) fn hear<'a>(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        ears: Vec3,
        ground: &dyn Fn(Vec3) -> Option<PhysMaterialId>,
        foot: &dyn Fn(EntityId, &str) -> Option<Vec3>,
        playing: impl Iterator<Item = Playing<'a>>,
    ) -> Vec<CombatFx> {
        let mut splashes = Vec::new();
        let mut seen = BTreeMap::new();
        let mut places = BTreeMap::new();
        for now in playing {
            places.insert(now.id, now.position);
            self.table(audio, vfs, now.ep_path);
            let before = self.heard.get(&now.id).filter(|(clip, _)| clip == now.clip);
            let (from, mark) = passed(before.map(|b| b.1), now.phase, now.looped);
            seen.insert(now.id, (now.clip.to_owned(), mark));
            let Some(Some(table)) = self.tables.get(now.ep_path) else {
                continue;
            };
            let Some(events) = table.clips.get(&now.clip.to_ascii_lowercase()) else {
                continue;
            };
            let ranges = table.ranges.ranges(now.evil);
            for (delay, cue, first_only) in events {
                if !crossed(*delay, from, mark)
                    || (*first_only && !in_first_pass(*delay, from, mark, now.pass))
                {
                    continue;
                }
                match cue {
                    AnimCue::Scheme(event) | AnimCue::Voice(event) => {
                        let drawn =
                            self.book
                                .draw_source(audio, vfs, &table.model, event, &mut self.rng);
                        let Some((sound, params)) = drawn else {
                            continue;
                        };
                        let params = placed(params, now.position, ranges.puppet);
                        let own_voice = matches!(cue, AnimCue::Voice(_));
                        if !params.looped {
                            let started = self.voices.play(audio, sound, &params);
                            let Some(voice) = started else {
                                continue;
                            };
                            if own_voice {
                                self.spoken.push((now.id, voice));
                                continue;
                            }
                            let (sources, next) = self.sources.entry(now.id).or_default();
                            if let Some(old) = sources[*next].replace(voice) {
                                audio.stop(old, LOOP_CUT);
                            }
                            *next = (*next + 1) % SOURCES;
                            continue;
                        }
                        // T09-233: a looping sound (the machine gun turret's `Fire`) goes on
                        // while the animation that started it plays, however often it passes the
                        // event again (`OnAnimEventProduceSound` puts it on the list of sounds
                        // the animation's end terminates).
                        if self.loops.get(&now.id).is_some_and(|(clip, voice)| {
                            clip == now.clip && audio.is_playing(*voice)
                        }) {
                            continue;
                        }
                        if let Some((_, old)) = self.loops.remove(&now.id) {
                            audio.stop(old, LOOP_CUT);
                        }
                        match audio.play(sound, &params) {
                            Ok(voice) => {
                                self.loops.insert(now.id, (now.clip.to_owned(), voice));
                                if own_voice {
                                    self.spoken.push((now.id, voice));
                                }
                            }
                            Err(why) => tracing::warn!("sound not played: {why}"),
                        }
                    }
                    AnimCue::Step(slot) => {
                        if ears.distance(now.position) >= ranges.step.fall_off {
                            continue;
                        }
                        let range = (ranges.step.hot_spot, ranges.step.fall_off);
                        match step_in(now.wading) {
                            StepIn::Silent => continue,
                            StepIn::Splash(surface) => {
                                let at = Vec3::new(now.position.x, surface, now.position.z);
                                self.steps.play_material(
                                    audio,
                                    vfs,
                                    SHALLOW_WATER_MATERIAL,
                                    STEP_EVENT,
                                    at,
                                    range,
                                );
                                splashes.push(CombatFx::Wade {
                                    point: at,
                                    stretch: table.step_stretch,
                                });
                                continue;
                            }
                            StepIn::Ground => {}
                        }
                        let Some(material) = ground(now.position) else {
                            continue;
                        };
                        let point = slot
                            .as_deref()
                            .and_then(|slot| foot(now.id, slot))
                            .filter(|at| at.is_finite())
                            .unwrap_or(now.position);
                        let impact = SurfaceImpact {
                            surface: Surface::World(material),
                            point,
                            normal: Vec3::Y,
                            direction: Vec3::NEG_Y,
                        };
                        self.steps.play_within(
                            audio,
                            vfs,
                            &WeaponContact {
                                event: STEP_EVENT,
                                impact: impact.clone(),
                            },
                            range,
                        );
                        // T04-110: and the dust the material raises, by the puppet's own stretch.
                        splashes.push(CombatFx::Step {
                            impact,
                            stretch: table.step_stretch,
                        });
                    }
                }
            }
        }
        // A looping sound ends with the animation that started it; it follows its puppet.
        let ended: Vec<EntityId> = self
            .loops
            .iter()
            .filter(|(id, (clip, _))| seen.get(*id).is_none_or(|(now, _)| now != clip))
            .map(|(&id, _)| id)
            .collect();
        for id in ended {
            if let Some((_, voice)) = self.loops.remove(&id) {
                audio.stop(voice, LOOP_CUT);
            }
        }
        // The one-shots do too (T06-090): the shots of a craft at full speed do not fall behind it.
        self.sources.retain(|_, (sources, _)| {
            for source in sources.iter_mut() {
                *source = source.filter(|voice| audio.is_playing(*voice));
            }
            sources.iter().any(Option::is_some)
        });
        let looping = self.loops.iter().map(|(id, (_, voice))| (*id, *voice));
        let sounding = self
            .sources
            .iter()
            .flat_map(|(id, (sources, _))| sources.iter().flatten().map(|voice| (*id, *voice)));
        for (id, voice) in looping.chain(sounding) {
            if let Some(position) = places.get(&id).filter(|p| p.is_finite()) {
                let update = VoiceUpdate {
                    position: Some(*position),
                    ..VoiceUpdate::default()
                };
                // A voice the mixer dropped is not an error worth a line.
                let _ = audio.update_voice(voice, &update);
            }
        }
        self.heard = seen;
        splashes
    }

    /// The voices the last [`Self::hear`] started on the puppets' own voice sources, by puppet, in order (T06-090).
    pub(crate) fn take_spoken(&mut self) -> Vec<(EntityId, VoiceId)> {
        std::mem::take(&mut self.spoken)
    }

    /// Play the events the static models' clips have passed since the last frame.
    pub(crate) fn statics(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        gameplay: &GameplayWorld,
    ) {
        let before = std::mem::take(&mut self.static_heard);
        // The clips that are not over.
        let mut running = BTreeSet::new();
        for id in gameplay.script_animated() {
            let Some((model, range)) = gameplay.static_model_sound(id) else {
                continue;
            };
            let Some(position) = gameplay.entity_position(id) else {
                continue;
            };
            self.static_table(audio, vfs, model);
            for clip in gameplay.macro_animations(id) {
                let since = (gameplay.macro_clock_seconds()
                    - GameplayWorld::macro_tick_seconds(clip.started_tick))
                    * crate::script_anim::pace(clip);
                let now = StaticClip {
                    model,
                    position,
                    range,
                    started: clip.started_tick,
                    at: (since + clip.offset).max(0.0),
                    length: clip.seconds.filter(|s| *s > 0.0),
                    looped: clip.mode == MacroAnimMode::Loop,
                };
                let key = (id, clip.clip.to_ascii_lowercase());
                if !now.over() {
                    running.insert(key.clone());
                }
                let heard = before.get(&key).filter(|(tick, _)| *tick == now.started);
                let mark = self.static_clip(audio, vfs, &key, &now, heard.map(|b| b.1));
                self.static_heard.insert(key, (now.started, mark));
            }
        }
        self.end_static_loops(audio, &running);
    }

    /// The events of one clip of a static model since it was heard as far as `before`. Gives back how far it is heard now.
    fn static_clip(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        key: &(EntityId, String),
        now: &StaticClip<'_>,
        before: Option<f32>,
    ) -> f32 {
        let phase = match now.length {
            Some(length) if now.looped => now.at.rem_euclid(length),
            Some(length) => now.at.min(length),
            None => now.at,
        };
        let (from, mark) = passed(before, phase, now.looped);
        let Some(Some(table)) = self.static_tables.get(now.model) else {
            return mark;
        };
        let pass = crate::puppet_render::pass_of(now.at, now.length.unwrap_or(0.0), now.looped);
        for (delay, cue, first_only) in table.clips.get(&key.1).into_iter().flatten() {
            let (AnimCue::Scheme(event) | AnimCue::Voice(event)) = cue else {
                continue;
            };
            if !crossed(*delay, from, mark)
                || (*first_only && !in_first_pass(*delay, from, mark, pass))
            {
                continue;
            }
            let drawn = self
                .book
                .draw_source(audio, vfs, &table.model, event, &mut self.rng);
            let Some((sound, params)) = drawn else {
                continue;
            };
            let params = placed(params, now.position, now.range);
            if !params.looped {
                self.static_voices.play(audio, sound, &params);
            } else if !self.static_loops.contains_key(key) {
                match audio.play(sound, &params) {
                    Ok(voice) => {
                        self.static_loops.insert(key.clone(), voice);
                    }
                    Err(why) => tracing::warn!("sound not played: {why}"),
                }
            }
        }
        mark
    }

    /// A looping sound ends with the clip that started it: only those of `running` go on.
    fn end_static_loops(&mut self, audio: &mut dyn Audio, running: &BTreeSet<(EntityId, String)>) {
        self.static_loops.retain(|key, voice| {
            let on = running.contains(key);
            if !on {
                audio.stop(*voice, LOOP_CUT);
            }
            on
        });
    }

    /// How many animation sounds are playing.
    #[cfg(test)]
    pub(crate) fn playing(&self, audio: &dyn Audio) -> usize {
        self.voices.playing(audio)
    }
}

/// The sounds in the animations of `model`, asked of the bank.
fn read_table(
    book: &mut SchemeBook,
    audio: &mut dyn Audio,
    vfs: &dyn Vfs,
    model: String,
) -> Option<Table> {
    let events = anim_sounds(vfs, &model)
        .map_err(|why| tracing::warn!("no animation sounds: {why}"))
        .ok()?;
    let mut clips = BTreeMap::<String, Vec<(f32, AnimCue, bool)>>::new();
    // A character's and a static model's clips play forwards.
    for e in events.into_iter().filter(|e| e.forwards) {
        if let AnimCue::Scheme(event) | AnimCue::Voice(event) = &e.cue {
            book.choices(audio, vfs, &model, event);
        }
        clips.entry(e.clip.to_ascii_lowercase()).or_default().push((
            e.delay,
            e.cue,
            e.first_pass_only,
        ));
    }
    Some(Table {
        model,
        clips,
        ranges: PuppetSoundOverrides::default(),
        step_stretch: 1.0,
    })
}

/// Whether an event at `delay` lies in the span [`passed`] gave; `from > mark` means the loop
/// wrapped.
pub(crate) fn crossed(delay: f32, from: f32, mark: f32) -> bool {
    if from <= mark {
        delay > from && delay <= mark
    } else {
        delay > from || delay <= mark
    }
}

/// Whether the event at `delay`, crossed in the span `from`..`mark` of pass `pass`, is one of a looping play's first
/// pass: when the loop wrapped in this span, the events after `from` are still the pass before's.
pub(crate) fn in_first_pass(delay: f32, from: f32, mark: f32, pass: u32) -> bool {
    let wrapped = from > mark && delay > from;
    pass.saturating_sub(u32::from(wrapped)) == 0
}

/// The span of an animation passed since the last frame, as `(after, up to and including)`;
/// `before` is how far the same animation was heard. An `after` beyond the end of the span means
/// the loop wrapped round.
pub(crate) fn passed(before: Option<f32>, phase: f32, looped: bool) -> (f32, f32) {
    match before {
        None => (phase - LATE, phase),
        Some(at) if phase >= at => (at, phase),
        // A loop whose phase slid back a little (a movement clip follows the puppet's speed).
        Some(at) if looped && at - phase < LATE => (at, at),
        Some(at) if looped => (at, phase),
        // The same animation started again.
        Some(_) => (phase - LATE, phase),
    }
}

#[cfg(test)]
#[path = "anim_sound_tests.rs"]
mod tests;
