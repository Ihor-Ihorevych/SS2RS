//! What a level has to sound (roadmap T06-069): every sound its file, its models and its scripts name is listed and followed to
//! the voice the mixer would play. No window and no sound device: the sound system runs on one that makes nothing, and
//! writes down every play it is asked for ([`ss2_audio::GameAudio::set_journal`]). For each level:
//!
//! 1. the sound files the level's records name, by who holds them, and what became of each: read, broken, missing, or never
//!    asked for;
//! 2. the sound events of every model the level uses, and those of them that nobody asked for;
//! 3. every sound its scripts ask for, with its file, its length and, for a line, its text and how long that stays;
//! 4. a player who stands where the level starts, and what is asked to play meanwhile, the music's changes too;
//! 5. then everything is made to sound once (each static sound, break, item, projectile, cry): what the mixer is
//!    asked for is compared with the data.
//!
//! A line that begins with `HEARD !` is something to look at. One with `HEARD late` was asked for before its file was read:
//! it is held until then ([`ss2_audio`]'s `Held`), and here there are many, for the models' break and death sounds are read
//! with their pictures, which nobody draws here. How to start it: `docs/SCENARIOS.md`. It does nothing unless
//! asked, needs the game data, and what it prints is game content and stays out of the repository.

use std::collections::{BTreeMap, BTreeSet};

use ss2_audio::bank::SoundStatus;
use ss2_audio::game_audio::Asked;
use ss2_audio::{AudioEngine, EngineConfig, NullDevice};
use ss2_format_mat::{SchemeRef, SoundScheme};
use ss2_game::combat_fx::{
    CombatFx, DeathBurst, ProjectileBurst, ProjectileSource, ProjectileView,
};
use ss2_game::combat_fx_data;
use ss2_game::entities::StaticSoundCommand;
use ss2_game::projectile::ProjectileId;
use ss2_game::world_sounds::WorldSound;
use ss2_physics::query::PhysMaterialId;
use ss2_sim::wld_macro::{
    Binding, MacroBlock, MacroHandler, MacroStatement, MacroVariant, ObjExpr, ProgramRef,
    macro_program_file, macro_world_in,
};
use ss2_sim::wld_records::{ParsedWld, spawner_objects_in, world_records_in};
use ss2_sim::{Record, RecordValue};
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::collision::physical_materials;

use super::*;
use crate::model_sounds::{Alternative, event_alternatives, model_scheme};

/// The script actions that have to do with sound.
const ACTIONS: [&str; 15] = [
    "PlayOnce",
    "PlayOnceWait",
    "PlayLooping",
    "Stop",
    "StopLooping",
    "PlaySound",
    "PlaySchemeSound",
    "SayNetricsa",
    "SayPlayer",
    "SayPuppet",
    "ClearConversation",
    "SetMusic",
    "ForceMusic",
    "SetMusicVolume",
    "PlayMusic",
];

/// The members whose sound is read when it is heard: the music, and what is told of a secret and of a mission.
const LATER: [&str; 4] = [
    "CDynamicMusic",
    "Music",
    "CSecretEntity",
    "SMissionObjectiveEntity",
];

fn is_sound(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    path.ends_with(".wav") || path.ends_with(".ogg")
}

fn short(path: &str) -> &str {
    let at = "Content/SeriousSam2/";
    let head = path.get(..at.len());
    if head.is_some_and(|h| h.eq_ignore_ascii_case(at)) {
        &path[at.len()..]
    } else {
        path
    }
}

/// The sound files of a level, each looked at once.
struct Files<'a> {
    vfs: &'a dyn Vfs,
    seconds: BTreeMap<String, Result<f32, String>>,
}

impl Files<'_> {
    /// How long the sound at `path` is, or why it cannot be played.
    fn seconds(&mut self, path: &str) -> Result<f32, String> {
        let read = || {
            let at = VfsPath::new(path).map_err(|e| e.to_string())?;
            let bytes = self.vfs.read(&at).map_err(|_| "no such file".to_owned())?;
            let info = ss2_audio::decode::probe(&bytes).map_err(|e| e.to_string())?;
            let frames = info.frames.ok_or("no length")?;
            Ok(frames as f32 / info.rate as f32)
        };
        self.seconds
            .entry(path.to_ascii_lowercase())
            .or_insert_with(read)
            .clone()
    }

    fn told(&mut self, path: &str) -> String {
        match self.seconds(path) {
            Ok(s) => format!("{s:.1} s"),
            Err(why) => format!("NOT PLAYABLE: {why}"),
        }
    }
}

// ---- 1: the records -------------------------------------------------------------------------------------------------

/// Every sound file in `value`, with the member that holds it.
fn sounds_in(value: &RecordValue, holder: &str, out: &mut Vec<(String, String)>) {
    match value {
        RecordValue::File(path) if is_sound(path) => out.push((holder.to_owned(), path.clone())),
        RecordValue::List(list) => {
            for v in list {
                sounds_in(v, holder, out);
            }
        }
        RecordValue::Struct(members) => {
            for m in members {
                sounds_in(&m.value, &format!("{}.{}", m.owner, m.name), out);
            }
        }
        _ => {}
    }
}

fn record_sounds<'a>(records: impl Iterator<Item = &'a Record>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for record in records {
        for m in &record.members {
            let holder = format!("{} {}.{}", record.class, m.owner, m.name);
            sounds_in(&m.value, &holder, &mut out);
        }
    }
    out
}

// ---- 2: the models ---------------------------------------------------------------------------------------------------

/// The names of every event `scheme` answers to, its bases' too.
fn event_names(vfs: &dyn Vfs, scheme: &SchemeRef<SoundScheme>, out: &mut BTreeSet<String>) {
    let read;
    let scheme = match scheme {
        SchemeRef::None => return,
        SchemeRef::Embedded(s) => s.as_ref(),
        SchemeRef::External(path) => {
            let loaded = VfsPath::new(path)
                .and_then(|p| vfs.read(&p))
                .and_then(|b| SoundScheme::from_bytes(&b));
            match loaded {
                Ok(s) => {
                    read = s;
                    &read
                }
                Err(_) => return,
            }
        }
    };
    out.extend(scheme.events.iter().map(|e| e.name.clone()));
    event_names(vfs, &scheme.base, out);
}

/// A model's sound events and what each may play.
type Events = BTreeMap<String, Vec<Alternative>>;

fn events_of(vfs: &dyn Vfs, model: &str) -> Events {
    let read = || {
        let bytes = vfs.read(&VfsPath::new(model).ok()?).ok()?;
        model_scheme(&bytes).ok()
    };
    let Some(scheme) = read() else {
        return Events::new();
    };
    let mut names = BTreeSet::new();
    event_names(vfs, &scheme, &mut names);
    names
        .into_iter()
        .map(|name| {
            let plays = event_alternatives(vfs, &scheme, &name);
            (name, plays)
        })
        .collect()
}

/// The models a level uses, by what they are to it.
fn models_of(d: &Driver, vfs: &dyn Vfs) -> BTreeMap<String, &'static str> {
    let g = d.session().gameplay();
    let mut out = BTreeMap::new();
    let mut add = |model: String, role| {
        out.entry(model.to_ascii_lowercase()).or_insert(role);
    };
    for (params, _) in g.puppet_kinds() {
        let model = VfsPath::new(&params)
            .ok()
            .and_then(|p| crate::puppet_render::resolve_model_path(vfs, &p));
        if let Some(model) = model {
            add(model, "puppet");
        }
    }
    for (_, files) in g.static_model_files() {
        for file in files {
            add(file.to_owned(), "placed");
        }
    }
    for model in g.item_model_paths() {
        add(model, "item");
    }
    for model in g.alive_props().filter_map(|p| p.model_path.clone()) {
        add(model, "prop");
    }
    for (id, _) in g.doors() {
        if let Some(model) = g.door_placement(id).and_then(|p| p.model_path.clone()) {
            add(model, "door");
        }
    }
    for file in combat_fx_data::projectile_files(vfs) {
        if let Ok(sounds) = combat_fx_data::projectile_sounds(vfs, &file) {
            add(sounds.model, "projectile");
        }
    }
    add(crate::player_sound::PLAYER_MODEL.to_owned(), "player");
    out
}

// ---- 3: the scripts --------------------------------------------------------------------------------------------------

/// One action of a script that has to do with sound.
struct Said {
    object: String,
    name: String,
    args: Vec<MacroVariant>,
}

fn object_name(object: &ObjExpr) -> String {
    match object {
        ObjExpr::Var(name) => name.clone(),
        ObjExpr::This => "This".into(),
        ObjExpr::Call { name, .. } => format!("{name}()"),
        other => format!("{other:?}"),
    }
}

fn in_handlers(handlers: &[MacroHandler], out: &mut Vec<Said>) {
    for h in handlers {
        in_block(&h.body, out);
    }
}

fn in_block(block: &MacroBlock, out: &mut Vec<Said>) {
    for statement in &block.statements {
        match statement {
            MacroStatement::Action {
                object, name, args, ..
            } if ACTIONS.contains(&name.as_str()) => out.push(Said {
                object: object_name(object),
                name: name.clone(),
                args: args.clone(),
            }),
            MacroStatement::If { clauses, otherwise } => {
                for (_, body) in clauses {
                    in_block(body, out);
                }
                if let Some(body) = otherwise {
                    in_block(body, out);
                }
            }
            MacroStatement::Foreach { body, .. }
            | MacroStatement::For { body, .. }
            | MacroStatement::Block(body) => in_block(body, out),
            MacroStatement::HandledBlock { body, handlers } => {
                in_block(body, out);
                in_handlers(handlers, out);
            }
            _ => {}
        }
    }
}

/// Tell what the scripts of `parsed` ask to be heard. Gives back the files they name.
fn scripts(parsed: &ParsedWld<'_>, vfs: &dyn Vfs, files: &mut Files<'_>) -> BTreeSet<String> {
    let world = macro_world_in(parsed);
    let mut named = BTreeSet::new();
    let mut told = BTreeSet::new();
    for entity in &world.entities {
        let from_file;
        let program = match &entity.program {
            ProgramRef::Embedded(id) => match world.programs.get(id) {
                Some(Ok(p)) => p,
                _ => continue,
            },
            ProgramRef::File(path) => {
                let read = VfsPath::new(path)
                    .ok()
                    .and_then(|p| vfs.read(&p).ok())
                    .and_then(|b| macro_program_file(&b).ok());
                match read {
                    Some(p) => {
                        from_file = p;
                        &from_file
                    }
                    None => continue,
                }
            }
            ProgramRef::Missing => continue,
        };
        let mut said = Vec::new();
        for function in &program.functions {
            in_block(&function.body, &mut said);
            in_handlers(&function.handlers, &mut said);
        }
        let bound = |name: &str| {
            let of = entity.variables.iter().find(|(n, _)| n == name);
            of.map(|(_, b)| b)
        };
        for s in said {
            let args: Vec<String> = s
                .args
                .iter()
                .map(|a| match a {
                    MacroVariant::Str(text) => text.clone(),
                    MacroVariant::Var(name) => match bound(name) {
                        Some(Binding::Resource(Some(path)) | Binding::Str(path)) => path.clone(),
                        Some(Binding::Resource(None)) => format!("{name}=NOT BOUND"),
                        other => format!("{name}={other:?}"),
                    },
                    other => format!("{other:?}"),
                })
                .collect();
            // Names are looked up as they are written: one the level spells otherwise would find nothing.
            let spelled = entity
                .variables
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(&s.object));
            let object = match spelled {
                Some((n, _)) if *n != s.object && bound(&s.object).is_none() => {
                    format!("{}=SPELLED {n}", s.object)
                }
                _ => s.object,
            };
            let mut line = format!("{object}.{}(", s.name);
            for (i, arg) in args.iter().enumerate() {
                if i > 0 {
                    line += ", ";
                }
                line += short(arg);
                if is_sound(arg) {
                    line += &format!(" [{}]", files.told(arg));
                    named.insert(arg.to_ascii_lowercase());
                }
            }
            told.insert(line + ")");
        }
    }
    for line in told {
        let wrong = ["NOT PLAYABLE", "NOT BOUND", "=SPELLED"]
            .iter()
            .any(|w| line.contains(w));
        let mark = if wrong { "!" } else { "script" };
        eprintln!("HEARD {mark} {}", line.replace('\n', " "));
    }
    named
}

// ---- 4 and 5: the plays ----------------------------------------------------------------------------------------------

/// What the plays of one sound had in common.
#[derive(Default)]
struct Plays {
    count: usize,
    late: usize,
    lost: usize,
    looped: usize,
    how: BTreeSet<String>,
}

fn plays_of(asked: &[Asked]) -> BTreeMap<String, Plays> {
    let mut out: BTreeMap<String, Plays> = BTreeMap::new();
    for a in asked {
        let p = out.entry(a.path.to_ascii_lowercase()).or_default();
        p.count += 1;
        p.looped += usize::from(a.params.looped);
        match &a.file {
            Some(SoundStatus::Ready { .. }) => {}
            Some(SoundStatus::Pending) => p.late += 1,
            _ => p.lost += 1,
        }
        let range = a.params.spatial.map_or("flat".to_owned(), |s| {
            format!("{:.0}..{:.0} m", s.min_distance, s.max_distance)
        });
        p.how.insert(format!(
            "{:?} {range} volume {:.2} priority {}",
            a.params.bus, a.params.volume, a.params.priority.0
        ));
    }
    out
}

/// Tell the plays `asked`, and what of them is not as the schemes `data` have it.
fn tell_plays(what: &str, asked: &[Asked], data: &BTreeMap<String, Vec<(String, Alternative)>>) {
    for (path, p) in plays_of(asked) {
        let how: Vec<_> = p.how.iter().take(3).cloned().collect();
        eprintln!(
            "HEARD {what} {} x{}{}: {}",
            short(&path),
            p.count,
            if p.looped > 0 { " looped" } else { "" },
            how.join("; ")
        );
        if p.late > 0 {
            eprintln!(
                "HEARD late {what} {} was not there yet {} times",
                short(&path),
                p.late
            );
        }
        if p.lost > 0 {
            eprintln!("HEARD ! {what} {} was lost {} times", short(&path), p.lost);
        }
        let Some(known) = data.get(&path) else {
            continue;
        };
        // A door loops its `Moving` whatever the scheme says, as the original does.
        let door = known.iter().any(|(who, _)| who.starts_with("Moving of"));
        if !door
            && !known
                .iter()
                .any(|(_, a)| a.looped == (p.looped > 0) || (p.looped > 0 && p.looped < p.count))
        {
            let who: BTreeSet<_> = known.iter().map(|(who, _)| who.as_str()).collect();
            eprintln!(
                "HEARD ! {what} {} should {}loop: {who:?}",
                short(&path),
                if p.looped > 0 { "not " } else { "" }
            );
        }
    }
}

impl Driver {
    /// What was asked to play since the last call.
    fn asked_to_play(&mut self) -> Vec<Asked> {
        let audio = self.a.sound.game_audio().expect("a sound system");
        audio.take_journal()
    }

    /// The music that plays, by slot.
    fn music(&self) -> String {
        let view = self.session().gameplay().music_view();
        let Some(current) = view.current else {
            return "none".into();
        };
        let slot = &view.slots[current.index()];
        format!(
            "{current:?} {} gain {:.2}{}",
            slot.sound.as_deref().map_or("-", short),
            slot.gain,
            if slot.looped { "" } else { " once" },
        )
    }

    /// Make `events` and `fights` heard as if they had happened.
    fn happens(&mut self, vfs: &dyn Vfs, events: &[WorldSound]) {
        let Some(Phase::Playing(p)) = &mut self.a.phase else {
            return;
        };
        self.a.sound.happens(&mut p.sounds, vfs, events);
    }

    fn enemy_says(&mut self, vfs: &dyn Vfs, params: &str, event: &str) {
        let Some(Phase::Playing(p)) = &mut self.a.phase else {
            return;
        };
        let request = ss2_game::action_run::SoundRequest {
            entity: EntityId::NULL,
            position: p.session.feet(),
            scheme_id: event.to_owned(),
            params_path: Some(params.to_owned()),
        };
        self.a.sound.enemy_says(&mut p.sounds, vfs, &request);
    }

    /// A puppet of the parameter file `params` explodes where the player stands.
    fn explodes(&mut self, vfs: &dyn Vfs, params: &str) {
        let Some(Phase::Playing(p)) = &mut self.a.phase else {
            return;
        };
        let burst = CombatFx::Death(DeathBurst {
            entity: EntityId::NULL,
            params_path: params.to_owned(),
            transform: ss2_core::math::Mat4::from_translation(p.session.feet()),
            stretch: 1.0,
            impulse: 0.0,
            up_ratio: 0.0,
            hotspot: 0.0,
            falloff: 0.0,
        });
        self.a.sound.fight(&mut p.sounds, vfs, &[burst], &[]);
    }

    /// The projectile of `file` flies and bursts.
    fn projectile(&mut self, vfs: &dyn Vfs, file: &str, id: u64) {
        let Some(Phase::Playing(p)) = &mut self.a.phase else {
            return;
        };
        let source = ProjectileSource::of(file);
        let position = p.session.feet();
        let view = ProjectileView {
            id: ProjectileId(id),
            source,
            position,
            velocity: Vec3::X,
            fire_power: 0.0,
            facing: Vec3::X,
            age: 0.0,
            homing: false,
            turned: ss2_core::math::Quat::IDENTITY,
            touched_at: None,
        };
        self.a.sound.fight(&mut p.sounds, vfs, &[], &[view]);
        let burst = CombatFx::Burst(ProjectileBurst {
            id: ProjectileId(id),
            source,
            fire_power: 0.0,
            position,
            direction: Vec3::X,
            contact: None,
        });
        self.a.sound.fight(&mut p.sounds, vfs, &[burst], &[]);
    }
}

/// An app playing `level` (from `chapter`) whose sound goes to a device that makes nothing.
fn listen(level: &str, chapter: Option<&str>) -> Driver {
    Driver::start_with(level, chapter, |a, files| {
        let device = NullDevice::realtime(48_000);
        let engine = AudioEngine::start_null(EngineConfig::default(), &device).expect("no device");
        let mut audio = crate::audio_out::game_audio(engine, Some(files));
        audio.set_journal(true);
        a.sound = AppAudio::new(Some(audio));
    })
    .expect("game data")
}

/// Stand where the level starts for `seconds` and tell what is asked for.
fn stand(
    d: &mut Driver,
    seconds: f32,
    data: &BTreeMap<String, Vec<(String, Alternative)>>,
) -> Vec<Asked> {
    let mut music = String::new();
    let mut asked = d.asked_to_play();
    let end = d.time() + seconds;
    while d.time() < end && d.frame() && d.on_level() {
        let now = d.music();
        if now.split(" gain").next() != music.split(" gain").next() {
            eprintln!("HEARD music t={:.1} {now}", d.time());
        }
        music = now;
        asked.extend(d.asked_to_play());
    }
    if music.contains(" - gain") {
        eprintln!("HEARD quiet no music in the end: {music}");
    }
    tell_plays("stood", &asked, data);
    asked
}

/// How long it takes to find what the placed models of the level sound like (`crate::scenery_sound`).
fn placed_cost(d: &Driver, vfs: &dyn Vfs) {
    let began = Instant::now();
    let mut audio = ss2_audio_api::NullAudio::new();
    let g = d.session().gameplay();
    let breaking = crate::scenery_sound::SceneryAudio::new().prepare(&mut audio, vfs, g);
    eprintln!(
        "HEARD placed models looked at in {:.0} ms; with a sound of their break: {breaking:?}",
        began.elapsed().as_secs_f32() * 1000.0
    );
}

/// The sound files the game has asked for, all of a `model`'s or a material's sounds against them.
fn asked_files(d: &mut Driver) -> BTreeSet<String> {
    let audio = d.a.sound.game_audio().expect("a sound system");
    let asked = audio.bank().asked();
    asked.keys().map(|p| p.to_ascii_lowercase()).collect()
}

/// Tell the sound events of the models that nobody has asked for, now that everything has happened once.
fn unasked(
    d: &mut Driver,
    models: &BTreeMap<String, &'static str>,
    events: &BTreeMap<String, Events>,
) {
    let asked = asked_files(d);
    let mut silent: BTreeMap<(&str, &str), Vec<&str>> = BTreeMap::new();
    for (model, of) in events {
        for (event, plays) in of {
            let known = |a: &Alternative| asked.contains(&a.path.to_ascii_lowercase());
            if !plays.is_empty() && !plays.iter().any(known) {
                let kind = (models[model], event.as_str());
                silent.entry(kind).or_default().push(short(model));
            }
        }
    }
    for ((role, event), models) in silent {
        eprintln!("HEARD silent {role} {event}: {models:?}");
    }
}

/// Tell the sound events of the ground and the walls made of the material at `path` that nobody has asked for.
fn surface(d: &mut Driver, vfs: &dyn Vfs, path: &str, material: u16) {
    let read = VfsPath::new(path)
        .and_then(|p| vfs.read(&p))
        .and_then(|b| ss2_format_mat::PhysicalMaterial::from_bytes(&b));
    let Ok(read) = read else {
        eprintln!("HEARD ! material {material} {} cannot be read", short(path));
        return;
    };
    let mut names = BTreeSet::new();
    event_names(vfs, &read.sound_scheme, &mut names);
    let asked = asked_files(d);
    let mut silent = Vec::new();
    for name in &names {
        let plays = event_alternatives(vfs, &read.sound_scheme, name);
        let known = |a: &Alternative| asked.contains(&a.path.to_ascii_lowercase());
        if !plays.is_empty() && !plays.iter().any(known) {
            silent.push(name);
        }
    }
    eprintln!(
        "HEARD material {}: {} events, not asked for: {silent:?}",
        short(path),
        names.len()
    );
}

/// Tell the clips of the weapons that carry sounds: only the kinds of `WeaponClip` are heard.
fn weapons(vfs: &dyn Vfs) {
    for index in 0..17 {
        let Some((params, _)) = ss2_game::weapon_data::weapon_paths(index) else {
            continue;
        };
        let read = || {
            let params = ss2_format_ep::EntityParams::from_bytes(&vfs.read(&params).ok()?).ok()?;
            let model = ss2_game::weapon_data::nth_member(&params.root, "SBaseWeaponParams", 0)?;
            let bytes = vfs.read(&VfsPath::new(model.as_file()?).ok()?).ok()?;
            ss2_format_mdl::Model::from_bytes(&bytes).ok()
        };
        let Some(model) = read() else {
            eprintln!("HEARD ! weapon {index} has no model");
            continue;
        };
        if let Ok(data) = ss2_game::weapon_data::load_weapon(vfs, index, false) {
            let t = &data.timing;
            eprintln!(
                "HEARD weapon {index} recoil {} to {} s, its animation {} s",
                t.min_recoil_duration, t.max_recoil_duration, t.recoil_anim_duration
            );
        }
        for source in model.anim_sets {
            let set = match source {
                ss2_format_mdl::AnimSetSource::Embedded(set) => Some(set),
                ss2_format_mdl::AnimSetSource::External(path) => VfsPath::new(&path)
                    .and_then(|p| vfs.read(&p))
                    .and_then(|b| ss2_format_ans::AnimSet::from_bytes(&b))
                    .ok(),
                _ => None,
            };
            for clip in set.iter().flat_map(|s| &s.animations) {
                let of = |e: &ss2_format_ans::AnimEvent| {
                    let name = e.name_param("ssae_idSound").map(str::to_owned);
                    let sounds = e.class.contains("Sound");
                    let at = (e.frame - clip.first_frame as f32) * clip.seconds_per_frame;
                    sounds.then(|| (name.unwrap_or_else(|| e.class.clone()), at))
                };
                let events: Vec<_> = clip.events.iter().filter_map(of).collect();
                if !events.is_empty() {
                    eprintln!("HEARD weapon {index} clip {}: {events:?}", clip.name);
                }
            }
        }
    }
}

/// Everything about the sounds of `level`. Gives back its later chapters.
#[allow(clippy::too_many_lines)]
fn hear(level: &str, seconds: f32) -> Vec<String> {
    eprintln!("HEARD ==== {level}");
    let began = Instant::now();
    let mut d = listen(level, None);
    let audio = d.a.sound.game_audio().expect("a sound system");
    let loaded = audio.bank().asked();
    let stats = audio.bank().stats();
    eprintln!(
        "HEARD loaded in {:.1} s: {} sounds, {} MiB",
        began.elapsed().as_secs_f32(),
        loaded.len(),
        stats.decoded_bytes >> 20
    );
    for (path, status) in &loaded {
        if let SoundStatus::Failed(why) = status {
            eprintln!("HEARD ! {} cannot be played: {why}", short(path));
        }
    }
    let ready: BTreeSet<String> = loaded.keys().map(|p| p.to_ascii_lowercase()).collect();
    let dir = ss2_testkit::game_data_dir().expect("game data");
    let game = crate::level_session::GameData::open(&dir).expect("the install mounts");
    let vfs = game.vfs();
    let mut files = Files {
        vfs,
        seconds: BTreeMap::new(),
    };

    // 3 before 1: what only a script names is asked for when it says so.
    let wld = game.find(level).expect("the level").wld.clone();
    let bytes = vfs.read(&wld).expect("the level file");
    let parsed = ParsedWld::parse(&bytes).expect("a level file");
    let scripted = scripts(&parsed, vfs, &mut files);

    let records = world_records_in(&parsed).expect("records");
    let spawned = spawner_objects_in(&parsed).unwrap_or_default();
    let mut held: BTreeMap<(String, String), usize> = BTreeMap::new();
    for holder in record_sounds(records.iter().chain(spawned.values())) {
        *held.entry(holder).or_default() += 1;
    }
    for ((holder, path), count) in &held {
        let told = files.told(path);
        let known = ready.contains(&path.to_ascii_lowercase())
            || scripted.contains(&path.to_ascii_lowercase());
        let later = LATER.iter().any(|l| holder.contains(l));
        let mark = if told.starts_with("NOT") || !(known || later) {
            "!"
        } else {
            "record"
        };
        eprintln!(
            "HEARD {mark} {holder}: {} [{told}] x{count}{}",
            short(path),
            if known { "" } else { ", read when it is heard" }
        );
    }

    let mut data: BTreeMap<String, Vec<(String, Alternative)>> = BTreeMap::new();
    let models = models_of(&d, vfs);
    let mut events = BTreeMap::new();
    for model in models.keys() {
        let of = events_of(vfs, model);
        for (event, plays) in &of {
            for a in plays {
                if let Err(why) = files.seconds(&a.path) {
                    eprintln!("HEARD ! {event} of {}: {} {why}", short(model), a.path);
                }
                data.entry(a.path.to_ascii_lowercase())
                    .or_default()
                    .push((format!("{event} of {}", short(model)), a.clone()));
            }
        }
        events.insert(model.clone(), of);
    }
    placed_cost(&d, vfs);

    let stood = stand(&mut d, seconds, &data);
    let mut played: BTreeSet<String> = stood.iter().map(|a| a.path.to_ascii_lowercase()).collect();

    // 5: everything once.
    if d.playing().is_some() {
        let statics: Vec<_> = d
            .session()
            .gameplay()
            .static_sounds()
            .iter()
            .map(|s| (s.entity, s.sound.clone(), s.autoplay))
            .collect();
        for (entity, ..) in &statics {
            let g = d.playing_mut().session.gameplay_mut();
            g.inject_static_sound(StaticSoundCommand::PlayOnce(*entity));
        }
        d.frame();
        let asked = d.asked_to_play();
        played.extend(asked.iter().map(|a| a.path.to_ascii_lowercase()));
        for (_, path, auto) in &statics {
            if !played.contains(&path.to_ascii_lowercase()) {
                eprintln!(
                    "HEARD ! the static sound {} does not play{}",
                    short(path),
                    if *auto { " (by itself)" } else { "" }
                );
            }
        }
        let feet = d.session().feet();
        for (i, file) in combat_fx_data::projectile_files(vfs).iter().enumerate() {
            d.projectile(vfs, file, 1_000_000 + i as u64);
        }
        for (model, role) in &models {
            let of = &events[model];
            let at = |model: &str| WorldSound::Broke {
                model: model.to_owned(),
                position: feet,
            };
            match *role {
                "placed" | "prop" => d.happens(vfs, &[at(model)]),
                "item" => d.happens(
                    vfs,
                    &[WorldSound::PickedUp {
                        model: model.clone(),
                    }],
                ),
                "player" => {
                    for &event in &crate::player_sound::VOICE_EVENTS {
                        d.happens(vfs, &[WorldSound::Player { event }]);
                        if !of.contains_key(event) {
                            eprintln!("HEARD silent the player has no {event}");
                        }
                    }
                }
                _ => {}
            }
        }
        for (params, _) in d.session().gameplay().puppet_kinds() {
            for event in crate::enemy_sound::SCHEME_EVENTS {
                d.enemy_says(vfs, &params, event);
            }
            d.explodes(vfs, &params);
        }
        let ground = physical_materials(d.session().scene());
        for i in 0..ground.len() {
            let step = WorldSound::Step {
                material: PhysMaterialId(u16::try_from(i + 1).expect("few materials")),
                position: feet,
            };
            d.happens(vfs, &[step]);
        }
        let asked = d.asked_to_play();
        tell_plays("made", &asked, &data);
        for (path, material) in ground.iter().zip(1..) {
            surface(&mut d, vfs, path, material);
        }
        unasked(&mut d, &models, &events);
    }
    eprintln!("HEARD done in {:.1} s", began.elapsed().as_secs_f32());
    if d.playing().is_none() {
        return Vec::new();
    }
    let g = d.session().gameplay();
    g.chapter_chain()
        .into_iter()
        .skip(1)
        .filter_map(|id| g.entity_name(id).map(str::to_owned))
        .collect()
}

/// `SS2_HEARD_LEVEL` names levels (commas), `all` for the campaign or `every` for the others too; `SS2_HEARD_PART=i/n` takes
/// every n-th of them; `SS2_HEARD_SECONDS` says how long the player stands, `SS2_HEARD_CHAPTER_SECONDS` how long at each
/// later chapter (0 leaves them out). With `SS2_HEARD_WEAPONS` the weapons' clips are told first.
#[test]
fn everything_a_level_has_to_sound() {
    let (Ok(dir), Ok(mut asked)) = (
        ss2_testkit::game_data_dir(),
        std::env::var("SS2_HEARD_LEVEL"),
    ) else {
        eprintln!("skipped: no game data, or no SS2_HEARD_LEVEL");
        return;
    };
    let number = |key: &str, or: f32| {
        let set = std::env::var(key).ok().and_then(|v| v.parse().ok());
        set.unwrap_or(or)
    };
    if asked == "every" {
        let game = crate::level_session::GameData::open(&dir).expect("the real install mounts");
        let ids: Vec<_> = game.levels().iter().map(|l| l.id.clone()).collect();
        asked = ids.join(",");
    }
    let seconds = number("SS2_HEARD_SECONDS", 5.0);
    let at_chapters = number("SS2_HEARD_CHAPTER_SECONDS", 0.0);
    if std::env::var("SS2_HEARD_WEAPONS").is_ok() {
        weapons(&ss2_vfs::mount_install(&dir).expect("the real install mounts"));
    }
    for level in super::sweep::asked_levels(&dir, &asked, "SS2_HEARD_PART") {
        let heard = std::panic::catch_unwind(|| {
            let chapters = hear(&level, seconds);
            if at_chapters > 0.0 {
                for chapter in chapters {
                    eprintln!("HEARD ---- {level}/{chapter}");
                    let mut d = listen(&level, Some(&chapter));
                    stand(&mut d, at_chapters, &BTreeMap::new());
                }
            }
        });
        if heard.is_err() {
            eprintln!("HEARD ! {level} was not heard to its end");
        }
    }
}
