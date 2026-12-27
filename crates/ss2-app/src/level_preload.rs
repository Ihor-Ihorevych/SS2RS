//! What play would otherwise read the first time it shows, read as the level starts, behind the loading screen
//! (T03-047): every kind of enemy the level can ever have, the spawners' among them, and the weapons the player
//! carries or can find in it, lying or from a spawner. A model read in the frame it appears held that frame for 20
//! to 100 ms. The sounds of these are asked for by `GameSound::begin_level`, the particles read by
//! `LevelParticles::load_fight` and what flies by the entry itself (`app_entry`), which runs these steps a few a
//! frame (T03-095).

use ss2_game::entities::GameplayWorld;
use ss2_game::weapon_data::{WEAPON_STEMS, WeaponDataCache};
use ss2_game::weapon_switch::PlayerWeapons;
use ss2_render::Renderer;
use ss2_vfs::Vfs;

use crate::puppet_render::PuppetModelCache;
use crate::viewmodel::ViewModelCache;

/// One model to read.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum PlayStep {
    /// A kind of enemy, by its parameter file.
    Kind(String),
    /// A tool a character may hold.
    Tool(String),
    /// A weapon as it is held, in either hand, by its index.
    Weapon(u16),
    /// The numbers alone of a weapon the level does not have: whoever is given it changes to it before its model is
    /// read ([`crate::late_steps`]).
    Numbers(u16),
    /// The body of a player seen from outside.
    Body,
    /// A weapon in the hands of such a body.
    Held(u16),
    /// The body of a character other than Sam, by its model (T03-098).
    Look(String),
    /// What the power-ups look like (T04-164).
    PowerUps,
}

/// The models of the characters the players of `session` look like, other than Sam's own, each once (T03-098): the
/// bodies they are seen with. A player who is not at the table yet and takes a look after the level began is read by a
/// thread in play ([`crate::puppet_render::PuppetModelCache::read_in_background`]).
pub(crate) fn look_models(vfs: &dyn Vfs, session: &ss2_game::play::PlaySession) -> Vec<String> {
    let mut seats = session.seated();
    seats.push(session.local_player());
    let mut models: Vec<String> = Vec::new();
    for seat in seats {
        let Some(look) = ss2_game::player_look::find(vfs, session.player_look(seat)) else {
            continue;
        };
        if !look.id.is_empty() && !models.contains(&look.model) {
            models.push(look.model);
        }
    }
    models
}

/// The name the numbers of a weapon are set aside under by a plan, with the weapon's number.
pub(crate) const NUMBERS: &str = "weapon numbers";

/// What to read for the level of `gameplay`. `bodies`: players are seen from outside, the others of a co-op game or
/// oneself.
pub(crate) fn steps(
    gameplay: &GameplayWorld,
    inventory: Option<&PlayerWeapons>,
    bodies: bool,
    looks: &[String],
) -> Vec<PlayStep> {
    let kinds = gameplay.puppet_kinds();
    let mut out: Vec<PlayStep> = kinds
        .iter()
        .map(|(params, _)| PlayStep::Kind(params.clone()))
        .collect();
    out.extend(gameplay.tool_paths().into_iter().map(PlayStep::Tool));
    if bodies {
        out.push(PlayStep::Body);
        out.extend(looks.iter().cloned().map(PlayStep::Look));
    }
    let found = gameplay.level_weapons();
    let owned = inventory.map(PlayerWeapons::owned);
    for &(index, _) in WEAPON_STEMS {
        // Those he carries and those the level holds. Any other is read by threads when he is given it.
        if !owned.is_some_and(|o| o.contains(index)) && !found.contains(&index) {
            out.push(PlayStep::Numbers(index));
            continue;
        }
        out.push(PlayStep::Weapon(index));
        if bodies {
            out.push(PlayStep::Held(index));
        }
    }
    out.push(PlayStep::PowerUps);
    out
}

/// Have the numbers of weapon `index`: a plan's, or read here.
fn numbers(vfs: &dyn Vfs, weapons: &mut WeaponDataCache, index: u16) {
    if weapons.is_loaded(index) {
        return;
    }
    match crate::load_ahead::taken(NUMBERS, &index.to_string()) {
        Some(data) => weapons.insert(index, data),
        None => {
            weapons.get(vfs, index);
        }
    }
}

impl PlayStep {
    /// Read it into the caches play takes its models and weapon numbers from.
    pub(crate) fn run(
        &self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        puppets: &mut PuppetModelCache,
        weapons: &mut WeaponDataCache,
        views: &mut ViewModelCache,
    ) {
        match self {
            Self::Kind(params) => puppets.preload(renderer, vfs, params),
            Self::Tool(path) => puppets.load_tools(renderer, vfs, std::slice::from_ref(path)),
            Self::Weapon(index) => {
                numbers(vfs, weapons, *index);
                puppets.read_tools(vfs, *index);
                views.get(renderer, vfs, *index, false);
            }
            Self::Numbers(index) => {
                numbers(vfs, weapons, *index);
                puppets.read_tools(vfs, *index);
            }
            Self::Body => crate::puppet_render::preload_body(renderer, vfs, puppets),
            Self::Held(weapon) => {
                crate::puppet_render::preload_held(renderer, vfs, puppets, *weapon);
            }
            Self::Look(model) => crate::puppet_render::preload_look(renderer, vfs, puppets, model),
            Self::PowerUps => {
                puppets.load_power_ups(renderer, vfs);
            }
        }
    }

    /// What the log calls it.
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Self::Kind(_) => "enemy",
            Self::Tool(_) => "tool",
            Self::Weapon(_) | Self::Numbers(_) => "weapon",
            Self::Body => "player",
            Self::Held(_) => "held weapon",
            Self::Look(_) => "character",
            Self::PowerUps => "power-ups",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Uzi's and the Colt's `WeaponIndex`, and the auto shotgun's.
    const COLT: u16 = 12;
    const AUTO_SHOTGUN: u16 = 2;

    /// T03-098: the characters the players chose are among the things read before play, each once, Sam not.
    #[test]
    fn the_bodies_of_the_characters_the_players_chose_are_listed_once() {
        use ss2_game::coop::PlayerSlot;
        use ss2_world::collision::build_static;
        use ss2_world::scene::LevelScene;
        let mut vfs = ss2_vfs::MemoryVfs::new();
        for (file, text) in [
            (
                "SeriousSam.nfo",
                "NAME=\"Serious Sam\"\nMODEL=\"m/sam.mdl\"",
            ),
            ("Bob.nfo", "NAME=\"Bob\"\nMODEL=\"m/bob.mdl\""),
            ("Zed.nfo", "NAME=\"Zed\"\nMODEL=\"m/zed.mdl\""),
        ] {
            vfs.insert(
                &format!("Content/SeriousSam2/Models/Player/{file}"),
                text.into(),
            )
            .unwrap();
        }
        for model in ["m/sam.mdl", "m/bob.mdl", "m/zed.mdl"] {
            vfs.insert(model, Vec::new()).unwrap();
        }
        let room = std::sync::Arc::new(LevelScene::test_room());
        let physics = build_static(&room).unwrap();
        let mut session = ss2_game::play::PlaySession::new(room, physics);
        assert!(
            look_models(&vfs, &session).is_empty(),
            "Sam is read as it is"
        );
        session.set_player_look(PlayerSlot::HOST, "bob");
        assert_eq!(look_models(&vfs, &session), ["m/bob.mdl"]);
        assert!(session.seat_player(PlayerSlot(1), "Ann"));
        session.set_player_look(PlayerSlot(1), "bob");
        assert_eq!(look_models(&vfs, &session), ["m/bob.mdl"], "once");
        session.set_player_look(PlayerSlot(1), "zed");
        assert_eq!(look_models(&vfs, &session), ["m/bob.mdl", "m/zed.mdl"]);
        // Asked for as steps of the entry, after the body of Sam, only where bodies are shown.
        let looks = look_models(&vfs, &session);
        let gameplay = GameplayWorld::new();
        let with = steps(&gameplay, None, true, &looks);
        let named = |s: &PlayStep| matches!(s, PlayStep::Look(_));
        assert_eq!(with.iter().filter(|s| named(s)).count(), 2);
        let without = steps(&gameplay, None, false, &looks);
        // Of the weapons only their numbers: the level has none. And what the power-ups look like.
        let small = |s: &PlayStep| matches!(s, PlayStep::Numbers(_) | PlayStep::PowerUps);
        assert!(without.iter().all(small));
        assert_eq!(without.len(), WEAPON_STEMS.len() + 1);
    }

    #[test]
    fn the_jungle_s_enemies_and_weapons_are_read_before_play() {
        let dir = ss2_testkit::require_game_data!();
        let _guard = crate::test_frames::gpu_guard();
        let Ok(mut renderer) = Renderer::new_offscreen((64, 64)) else {
            return;
        };
        let vfs = ss2_vfs::mount_install(&dir).unwrap();
        let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
        let level = levels
            .iter()
            .find(|l| l.id == "1_1_jungle")
            .expect("1_1_jungle is in the retail install");
        let mut gameplay = GameplayWorld::new();
        gameplay
            .spawn_level(&vfs.read(&level.wld).unwrap())
            .unwrap();
        let mut puppets = PuppetModelCache::new();
        let mut weapons = WeaponDataCache::new(false);
        let mut views = ViewModelCache::default();
        for step in steps(&gameplay, None, true, &[]) {
            step.run(&mut renderer, &vfs, &mut puppets, &mut weapons, &mut views);
        }
        let kinds = gameplay.puppet_kinds();
        assert!(!kinds.is_empty(), "the jungle has spawners");
        for (params, _) in &kinds {
            assert!(puppets.holds(params), "{params}");
        }
        // The shotgun is a spawner's: not among the items of the level as it starts.
        assert!(weapons.is_loaded(AUTO_SHOTGUN));
        assert!(views.holds(AUTO_SHOTGUN));
        // Read only if the level has it (lying, made by a spawner or given by a chapter, T08-112) or it is carried;
        // one that is none of these is read when it is first taken up.
        assert_eq!(views.holds(COLT), gameplay.level_weapons().contains(&COLT));
        // The bodies of the players of a co-op game, only when there may be some.
        let count = |bodies| {
            let all = steps(&gameplay, None, bodies, &[]);
            let of = |s: &&PlayStep| matches!(s, PlayStep::Body | PlayStep::Held(_));
            all.iter().filter(of).count()
        };
        assert_eq!(count(false), 0);
        assert!(count(true) > 1);
    }
}
