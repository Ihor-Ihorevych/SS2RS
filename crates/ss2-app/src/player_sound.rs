//! The player's own sounds (roadmap T06-030): its voice and its footsteps, and what an item
//! sounds like when it is taken.
//!
//! * **Voice**: events of the player model's sound scheme (`ss2_game::world_sounds::PlayerVoice`
//!   says when), not placed: the player is the listener. The model is that of the character the player chose
//!   ([`ss2_game::player_look`], T09-783), so the women have the women's voice; one whose model names no
//!   scheme that exists speaks as Sam.
//! * **Pickup**: `Pickup` of the item model's sound scheme, not placed.
//! * **Footsteps**: `Step` of the sound scheme of the material underfoot, at the feet. How often
//!   is the walker's own stride, not the original's animation events (**stand-in**). A step in
//!   shallow water is `Step` of the world's shallow-water material at the surface (T07-018).
//! * **Water** (T07-018): the dive's events of the voice, and `Diving` looped while under.
//!
//! Presentation only.

use std::collections::{BTreeMap, BTreeSet};

use ss2_audio_api::{Audio, PlayParams, Priority, SoundId, VoiceId};
use ss2_game::combat_fx::{Surface, SurfaceImpact};
use ss2_game::coop::PlayerSlot;
use ss2_game::weapon_contact::WeaponContact;
use ss2_game::world_sounds::{SHALLOW_WATER_MATERIAL, WorldSound};
use ss2_vfs::Vfs;

use crate::game_sound::SoundRng;
use crate::weapon_loops::ContactAudio;
use crate::world_sound::{SchemeBook, Voices, choose};

/// The player's model; its sound scheme holds the voice.
pub(crate) const PLAYER_MODEL: &str = "Content/SeriousSam2/Models/Player/SeriousSam/SeriousSam.mdl";
/// The events asked of the bank when a level starts.
pub(crate) const VOICE_EVENTS: [&str; 18] = [
    "ObjectGrab",
    "ObjectThrowPrepare",
    "ObjectThrow",
    "Jump",
    "Land",
    "WoundWeak",
    "WoundMedium",
    "WoundStrong",
    "WoundWater",
    "Death",
    "DeathWater",
    "DiveIn",
    "DiveOut",
    "InhaleEasy",
    "InhaleMedium",
    "InhaleHard",
    "UnderWaterBubbles",
    "Drown",
];
/// The event looped while the player is under water.
const DIVING_EVENT: &str = "Diving";
/// How fast the diving loop fades out as the player comes up.
const DIVING_FADE: std::time::Duration = std::time::Duration::from_millis(300);
/// The event of an item model's scheme played as it is taken.
const PICKUP_EVENT: &str = "Pickup";
/// The event of a material's scheme played for a footstep.
const STEP_EVENT: &str = "Step";
/// `psr_fStepHotSpot` and `psr_fStepFallOff` of the global parameters' puppet sound ranges.
const STEP_RANGE: (f32, f32) = (1.0, 25.0);

/// How far from the listener, metres, another player's pickup is still heard (T08-063).
pub(crate) const OTHER_PICKUP_NEAR: f32 = 20.0;
/// How loud another player's pickup is next to one's own.
pub(crate) const OTHER_PICKUP_VOLUME: f32 = 0.5;

/// The volume at which a pickup of another seat is heard from `distance` metres, or `None` when too far.
pub(crate) fn other_pickup_volume(distance: f32) -> Option<f32> {
    (distance <= OTHER_PICKUP_NEAR).then_some(OTHER_PICKUP_VOLUME)
}

/// The player's sounds of the level being played.
pub(crate) struct PlayerAudio {
    book: SchemeBook,
    steps: ContactAudio,
    voice: Voices,
    pickups: Voices,
    /// The cries and pickups of the other players (T08-063).
    others: Voices,
    /// Where the ears are (set each frame by [`Self::listen_at`]).
    listener: ss2_core::math::Vec3,
    /// The diving loop while it plays.
    diving: Option<VoiceId>,
    /// What a life added sounds like, and what a life by score sounds like with it (T06-069).
    lives: [Option<SoundId>; 2],
    /// Who each player looks like and the model whose voice that is; `None` is the listener.
    speakers: BTreeMap<Option<PlayerSlot>, (String, String)>,
    rng: SoundRng,
}

impl PlayerAudio {
    /// Another game in the same level (T02-049): what was read is kept, nothing sounds.
    pub(crate) fn begun_anew(self) -> Self {
        Self {
            book: self.book,
            steps: self.steps.begun_anew(),
            ..Self::new(Vec::new())
        }
    }

    /// For a level whose static materials are `materials`.
    pub(crate) fn new(materials: Vec<String>) -> Self {
        Self {
            book: SchemeBook::default(),
            steps: ContactAudio::with_range(materials, STEP_RANGE),
            voice: Voices::new(2),
            pickups: Voices::new(4),
            others: Voices::new(6),
            listener: ss2_core::math::Vec3::ZERO,
            diving: None,
            lives: [None; 2],
            speakers: BTreeMap::new(),
            rng: SoundRng::new(0x9A7_0030),
        }
    }

    /// Ask the bank for the voice, the level's footsteps and what its items (`items`: their
    /// models) sound like.
    pub(crate) fn prepare(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        items: impl IntoIterator<Item = String>,
    ) {
        for event in VOICE_EVENTS.into_iter().chain([DIVING_EVENT]) {
            self.book.choices(audio, vfs, PLAYER_MODEL, event);
        }
        for model in items.into_iter().collect::<BTreeSet<_>>() {
            self.book.choices(audio, vfs, &model, PICKUP_EVENT);
        }
        self.steps.prepare(audio, vfs, STEP_EVENT);
        self.steps
            .prepare_material(audio, vfs, SHALLOW_WATER_MATERIAL, STEP_EVENT);
        self.lives = ss2_game::world_sounds::read_extra_life_sounds(vfs)
            .map(|path| Some(audio.resources().sound(&path?)));
    }

    /// The listener has a life more, `by_score` or found.
    pub(crate) fn extra_life(&mut self, audio: &mut dyn Audio, by_score: bool) {
        let sounds = self.lives.iter().take(1 + usize::from(by_score));
        for sound in sounds.flatten() {
            let params = PlayParams::sfx().with_priority(Priority::HIGH);
            self.pickups.play(audio, *sound, &params);
        }
    }

    /// Who the players look like now (`None`: the listener), by the choice of [`ss2_game::player_look`]. A
    /// new one's cries are asked of the bank at once.
    pub(crate) fn speak_as<'a>(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        looks: impl IntoIterator<Item = (Option<PlayerSlot>, &'a str)>,
    ) {
        for (who, look) in looks {
            if self.speakers.get(&who).is_some_and(|(id, _)| id == look) {
                continue;
            }
            let model = ss2_game::player_look::find(vfs, look)
                .map(|l| l.model)
                .filter(|model| self.book.speaks(vfs, model))
                .unwrap_or_else(|| PLAYER_MODEL.to_owned());
            for event in VOICE_EVENTS.into_iter().chain([DIVING_EVENT]) {
                self.book.choices(audio, vfs, &model, event);
            }
            self.speakers.insert(who, (look.to_owned(), model));
        }
    }

    /// The model whose voice `who` has.
    fn voice_model(&self, who: Option<PlayerSlot>) -> String {
        self.speakers
            .get(&who)
            .map_or(PLAYER_MODEL, |(_, model)| model)
            .to_owned()
    }

    /// Where the ears are, for the pickups of other players that are heard only near.
    pub(crate) fn listen_at(&mut self, listener: ss2_core::math::Vec3) {
        self.listener = listener;
    }

    /// A footstep of another player at `position` on `material` (T08-063).
    pub(crate) fn other_step(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        material: ss2_physics::query::PhysMaterialId,
        position: ss2_core::math::Vec3,
    ) {
        self.world(audio, vfs, &[WorldSound::Step { material, position }]);
    }

    /// Play what of `events` is the player's.
    pub(crate) fn world(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, events: &[WorldSound]) {
        for event in events {
            match event {
                WorldSound::Player { event } => {
                    let model = self.voice_model(None);
                    let choices = self.book.choices(audio, vfs, &model, event);
                    if let Some((sound, params)) = choose(choices, &mut self.rng) {
                        self.voice
                            .play(audio, sound, &params.with_priority(Priority::HIGH));
                    }
                }
                WorldSound::PickedUp { model } => {
                    let choices = self.book.choices(audio, vfs, model, PICKUP_EVENT);
                    if let Some((sound, params)) = choose(choices, &mut self.rng) {
                        self.pickups.play(audio, sound, &params);
                    }
                }
                WorldSound::OtherPlayer {
                    slot,
                    event,
                    position,
                } => {
                    let model = self.voice_model(Some(*slot));
                    let choices = self.book.choices(audio, vfs, &model, event);
                    if let Some((sound, params)) = choose(choices, &mut self.rng) {
                        self.others.play(audio, sound, &params.at(*position));
                    }
                }
                WorldSound::OtherPickup { model, position } => {
                    if let Some(volume) = other_pickup_volume((*position - self.listener).length())
                    {
                        let choices = self.book.choices(audio, vfs, model, PICKUP_EVENT);
                        if let Some((sound, params)) = choose(choices, &mut self.rng) {
                            self.others.play(
                                audio,
                                sound,
                                &params.at(*position).with_volume(params.volume * volume),
                            );
                        }
                    }
                }
                WorldSound::Step { material, position } => {
                    self.steps.play(
                        audio,
                        vfs,
                        &WeaponContact {
                            event: STEP_EVENT,
                            impact: SurfaceImpact {
                                surface: Surface::World(*material),
                                point: *position,
                                normal: ss2_core::math::Vec3::Y,
                                direction: ss2_core::math::Vec3::NEG_Y,
                            },
                        },
                    );
                }
                WorldSound::WaterStep { position } => {
                    self.steps.play_material(
                        audio,
                        vfs,
                        SHALLOW_WATER_MATERIAL,
                        STEP_EVENT,
                        *position,
                        STEP_RANGE,
                    );
                }
                WorldSound::PlayerDiving { on } => self.dive(audio, vfs, *on),
                WorldSound::Broke { .. }
                | WorldSound::Spawned { .. }
                | WorldSound::Click { .. }
                | WorldSound::Voice { .. }
                | WorldSound::Delivered { .. } => {}
            }
        }
    }

    /// The shiver of a freezing player (T09-318), as loud as the player is frozen.
    pub(crate) fn shiver(&mut self, audio: &mut dyn Audio, volume: f32) {
        let sound = audio.resources().sound(crate::cold_breath::SHIVER);
        let params = PlayParams::sfx().with_volume(volume);
        self.voice.play(audio, sound, &params);
    }

    /// Start or stop the diving loop.
    fn dive(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, on: bool) {
        if let Some(old) = self.diving.take() {
            audio.stop(old, DIVING_FADE);
        }
        if !on {
            return;
        }
        let model = self.voice_model(None);
        let choices = self.book.choices(audio, vfs, &model, DIVING_EVENT);
        if let Some((sound, params)) = choose(choices, &mut self.rng) {
            match audio.play(sound, &params.looped()) {
                Ok(voice) => self.diving = Some(voice),
                Err(why) => tracing::warn!("diving sound not played: {why}"),
            }
        }
    }

    /// Whether the diving loop plays.
    #[cfg(test)]
    pub(crate) fn diving(&self, audio: &dyn Audio) -> bool {
        self.diving.is_some_and(|v| audio.is_playing(v))
    }

    /// Voice, pickup and footstep sounds playing now.
    #[cfg(test)]
    pub(crate) fn playing(&self, audio: &dyn Audio) -> [usize; 3] {
        [
            self.voice.playing(audio),
            self.pickups.playing(audio) + self.others.playing(audio),
            self.steps.playing(audio),
        ]
    }
}

#[cfg(test)]
#[path = "player_sound_tests.rs"]
mod tests;
