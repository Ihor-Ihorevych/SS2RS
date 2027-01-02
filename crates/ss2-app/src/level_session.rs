//! Game data for the app (T03-036): find and mount the player's install, list its levels, load one and put it on
//! the GPU, and the offscreen `--level NAME --screenshot OUT` mode.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use ss2_core::crew::{both, stop_if_given_up};
use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_format_wld::World;
use ss2_game::entities::GameplayError;
use ss2_game::play::SpawnedLevel;
use ss2_game::settings::AA_FXAA_LEVEL;
use ss2_physics::controller::WalkConfig;
use ss2_render::{
    CrumbField, CrumbInstance, CrumbLighting, CrumbPart, CrumbRun, CrumbTile, LayerTexture,
    LayeredBatch, MeshHandle, PassLook, PassLookProgram, RefractionBatch, RefractionLook, Renderer,
    ShadeLook, SkinnedDraw, SkinnedMeshHandle, SkyBatch, TextureHandle, WaterBatch, WorldBatch,
};
use ss2_render_api::model_lod::MeshLod;
use ss2_render_api::particles::ParticleBlend;
use ss2_render_api::quality::QualityTier;
use ss2_render_api::scene_data::{
    AlphaMode, MaterialData, MaterialLayer, MeshData, RefractionMaterial, TextureData,
};
use ss2_render_api::skinning::attachment_transform;
use ss2_render_api::{Aabb, Camera};
use ss2_sim::wld_macro::macro_world_in;
use ss2_sim::wld_records::{ParsedWld, world_records_in};
use ss2_ui::Color;
use ss2_vfs::levels::{LevelInfo, discover_levels};
use ss2_vfs::{SystemEnvironment, Vfs};
use ss2_world::load::{LoadOptions, ini_number, load_level_from_world};
use ss2_world::scene::{
    AnimationPlayer, LevelScene, LoadProgress, LoadStage, ModelPart, PlacementRef, PlayMode,
    SkinnedModelData, SkinnedPart,
};

use crate::scenery_render::{SceneryDraws, Tag};

/// What shows where a level draws nothing, not even its sky (one with a ceiling has no floor): black, as the original clears
/// every view.
pub(crate) const SKY: Color = Color([0.0, 0.0, 0.0, 1.0]);

/// The install folder to use: `explicit` (`--data`), then `SS2_DATA_DIR`, then the first install the search finds
/// (Steam, the registry, common folders).
///
/// # Errors
/// When none of them gives a folder.
pub(crate) fn data_dir(explicit: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(dir) = explicit {
        return Ok(dir.to_path_buf());
    }
    if let Some(dir) = std::env::var_os(ss2_vfs::DATA_DIR_ENV).filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    ss2_vfs::discover(&SystemEnvironment, None)
        .candidates
        .into_iter()
        .next()
        .map(|c| c.dir)
        .ok_or_else(|| {
            format!(
                "no Serious Sam 2 install found: pass --data <folder> or set {}",
                ss2_vfs::DATA_DIR_ENV
            )
        })
}

/// A mounted install and its levels.
pub(crate) struct GameData {
    /// The install, its long texts read in the chosen language ([`GameData::set_locale`]).
    vfs: Arc<ss2_vfs::LocalizedVfs>,
    levels: Vec<LevelInfo>,
    /// The install's folder (T10-165, the demos are read from it); `None` for a file system given ready.
    root: Option<PathBuf>,
    /// The options screen's crumbs level for the levels loaded from now on ([`GameData::set_crumbs_level`]).
    crumbs_level: AtomicU8,
    /// The mods this run plays with and what was said about the choice (T13-001b).
    mods: crate::mod_choice::ModsInUse,
    /// The watched loose files of the developer mode (`--hot-reload`, T02-011b).
    loose: Option<ss2_vfs::LooseContent>,
}

/// No crumbs level chosen: the install's `Sam2.ini` decides.
const CRUMBS_AS_INSTALLED: u8 = u8::MAX;

impl GameData {
    /// Mount the install in `dir` and list its levels.
    ///
    /// The archives hold the game; the player's settings ([`OPTIONS_FILE`]) lie loose beside them, so that one file
    /// is served over the archives when it is there (T04-090).
    ///
    /// # Errors
    /// When the folder cannot be mounted or its levels cannot be listed.
    pub(crate) fn open(dir: &Path) -> Result<Self, String> {
        let vfs = ss2_vfs::mount_install(dir)
            .map_err(|e| format!("cannot mount the game data in {}: {e}", dir.display()))?;
        Self::open_mounted(dir, vfs, crate::mod_choice::ModsInUse::none(dir))
    }

    /// [`GameData::open`] with the mods the player asked for (`--mod`, then the saved choice, then the install's own, T13-001b).
    /// What cannot be started is told in [`GameData::mods`] and the plain game is opened instead; with no mod chosen this is
    /// [`GameData::open`].
    ///
    /// # Errors
    /// As [`GameData::open`].
    pub(crate) fn open_with_mods(
        dir: &Path,
        choice: &crate::mod_choice::ModChoiceInput,
    ) -> Result<Self, String> {
        let start = ss2_vfs::start_mods(dir, choice.command_line.as_deref(), &choice.saved)
            .map_err(|e| format!("cannot mount the game data in {}: {e}", dir.display()))?;
        let mut mods = crate::mod_choice::ModsInUse::of(dir, &start);
        // T13-041: the player's choice file could not be read; said first, since it is why these mods run.
        mods.notices.splice(0..0, choice.notices.iter().cloned());
        Self::open_mounted(dir, start.vfs, mods)
    }

    fn open_mounted(
        dir: &Path,
        mut vfs: ss2_vfs::LayeredVfs,
        mods: crate::mod_choice::ModsInUse,
    ) -> Result<Self, String> {
        // Under the player's own files, which stay on top.
        let loose = crate::app_hot_reload::mount(dir, &mut vfs, crate::app_hot_reload::enabled());
        // T10-197: found whatever the case of its folders (a phone's file system tells them apart), so that the language an
        // edition set in it (`str_strCurrentLocale`) is honoured there too.
        let read = |path: &str| std::fs::read(ss2_vfs::find_ignoring_case(dir, path)?).ok();
        let mut options = read(OPTIONS_FILE);
        let mut profiles = loose_profiles(dir, PROFILES_DIR);
        // T13-045: the original keeps a mod's settings and profiles in the folder of the mod. They are served in the place of
        // the base game's, where everything looks for them; of several mods the last one that has settings counts.
        let own = (mods.active.iter().rev())
            .find_map(|m| Some((m, read(&format!("Content/{0}/{0}.ini", m.id))?)));
        if let Some((m, own)) = own {
            options = Some(with_language_of(own, options.as_deref()));
            let folder = format!("Content/{}/PlayerProfiles", m.id);
            profiles = loose_profiles(dir, &folder).or(profiles);
        }
        if let Some(bytes) = options {
            let mut loose = ss2_vfs::MemoryVfs::new();
            loose
                .insert(OPTIONS_FILE, bytes)
                .map_err(|e| e.to_string())?;
            vfs.mount(OPTIONS_FILE, loose);
        }
        if let Some(profiles) = profiles {
            vfs.mount(PROFILES_DIR, profiles);
        }
        let mut game = Self::from_vfs(Arc::new(vfs))?;
        game.mods = mods;
        game.loose = loose;
        game.root = Some(dir.to_path_buf());
        Ok(game)
    }

    /// The install's folder, when the game was opened from one.
    pub(crate) fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// The loose files watched in the developer mode; `None` without it.
    pub(crate) fn loose(&self) -> Option<&ss2_vfs::LooseContent> {
        self.loose.as_ref()
    }

    /// The mods this run plays with, and what was said about the choice.
    pub(crate) fn mods(&self) -> &crate::mod_choice::ModsInUse {
        &self.mods
    }

    /// Use an already mounted file system.
    pub(crate) fn from_vfs(vfs: Arc<dyn Vfs + Send + Sync>) -> Result<Self, String> {
        let levels =
            discover_levels(vfs.as_ref()).map_err(|e| format!("cannot list the levels: {e}"))?;
        Ok(Self {
            // T03-098: what the main thread reads in a frame of play is counted.
            vfs: Arc::new(ss2_vfs::LocalizedVfs::new(Arc::new(
                crate::frame_reads::Watched(vfs),
            ))),
            levels,
            root: None,
            crumbs_level: AtomicU8::new(CRUMBS_AS_INSTALLED),
            mods: crate::mod_choice::ModsInUse::default(),
            loose: None,
        })
    }

    /// The language folder the long texts are read from, from now on; empty for none.
    pub(crate) fn set_locale(&self, locale: &str) {
        self.vfs.set_locale(locale);
    }

    /// Load the next levels with the player's crumbs level (`None`: the install's own).
    pub(crate) fn set_crumbs_level(&self, level: Option<u8>) {
        self.crumbs_level
            .store(level.unwrap_or(CRUMBS_AS_INSTALLED), Ordering::Relaxed);
    }

    /// The crumbs level of the last load ([`Self::set_crumbs_level`]).
    pub(crate) fn crumbs_level(&self) -> Option<u8> {
        Some(self.crumbs_level.load(Ordering::Relaxed))
            .filter(|level| *level != CRUMBS_AS_INSTALLED)
    }

    /// The gameplay entities of `level` made again for another game in it (T02-049), by the code and from the file
    /// [`Self::load_world`] makes them, with the file's bytes; `nav` is the navigation mesh of the game before.
    pub(crate) fn spawn_again(
        &self,
        level: &LevelInfo,
        nav: Option<ss2_world::nav::NavGraph>,
    ) -> Result<(Vec<u8>, SpawnedLevel), String> {
        let failed = |e: &dyn std::fmt::Display| format!("cannot load {}: {e}", level.id);
        let wld_bytes = self.vfs.read(&level.wld).map_err(|e| failed(&e))?;
        let parsed = ParsedWld::parse(&wld_bytes).map_err(|e| failed(&e))?;
        stop_if_given_up();
        let mut spawned = SpawnedLevel::from_parsed(&parsed).map_err(|e| failed(&e))?;
        drop(parsed);
        spawned.set_nav_graph(nav);
        spawned.read_ahead(self.vfs.as_ref());
        Ok((wld_bytes, spawned))
    }

    /// The description text of the level `id` (its `.dsc` next to its `.nfo`, T10-052), empty without one.
    pub(crate) fn description_of(&self, id: &str) -> String {
        let read = || {
            let level = self.levels.iter().find(|l| l.id == id)?;
            let (stem, _) = level.nfo.as_str().rsplit_once('.')?;
            let path = ss2_vfs::VfsPath::new(&format!("{stem}.dsc")).ok()?;
            let bytes = self.vfs.read(&path).ok()?;
            // T10-169: a description of another language is UTF-16 or has an 8-bit code page, and a Macintosh file has lone CRs.
            Some(
                ss2_vfs::decode_text(&bytes)
                    .replace("\r\n", "\n")
                    .replace('\r', "\n"),
            )
        };
        read().unwrap_or_default()
    }

    /// Every level of the install, sorted by group, then id.
    pub(crate) fn levels(&self) -> &[LevelInfo] {
        &self.levels
    }

    /// The mounted install, to read files that are not part of any level (T04-049: a weapon's `.ep`/`.mdl`
    /// files, read directly rather than through a `.wld` placement).
    pub(crate) fn vfs(&self) -> &dyn Vfs {
        self.vfs.as_ref()
    }

    /// The mounted install to share with another thread (the sound bank reads its files on its own).
    pub(crate) fn shared_vfs(&self) -> Arc<dyn Vfs> {
        self.vfs.clone()
    }

    /// The level whose id (its folder name) or world file name is `name`, ignoring case and a `.wld` ending.
    pub(crate) fn find(&self, name: &str) -> Option<&LevelInfo> {
        let name = name.trim().to_ascii_lowercase();
        let name = name.strip_suffix(".wld").unwrap_or(&name);
        self.levels.iter().find(|l| {
            l.id == name
                || l.wld
                    .file_name()
                    .is_some_and(|f| f.strip_suffix(".wld") == Some(name))
        })
    }

    /// [`GameData::load_scene`], the scene shared and the world's bytes dropped.
    #[cfg(test)]
    pub(crate) fn load(
        &self,
        level: &LevelInfo,
        progress: &mut dyn FnMut(LoadProgress),
    ) -> Result<Arc<LevelScene>, String> {
        self.load_scene(level, progress)
            .map(|(scene, _)| Arc::new(scene))
    }

    /// Load `level` with the default options, reporting progress, and give its scene with the raw `.wld` bytes it
    /// read, so that the caller need not read them again.
    ///
    /// # Errors
    /// When the world file itself cannot be read (anything else is listed in [`LevelScene::skipped`]).
    pub(crate) fn load_scene(
        &self,
        level: &LevelInfo,
        progress: &mut dyn FnMut(LoadProgress),
    ) -> Result<(LevelScene, Vec<u8>), String> {
        self.load_world(level, false, progress)
            .map(|loaded| (loaded.scene, loaded.wld_bytes))
    }

    /// [`Self::load_scene`], with `spawn` also making the level's gameplay entities on a second thread while the
    /// scene is built (T07-091). The `.wld` is read and decoded once for all of it (T02-045), and the decoded file
    /// is dropped as soon as the world, what is carried in it and the entities are read from it.
    ///
    /// # Errors
    /// As [`Self::load_scene`].
    pub(crate) fn load_world(
        &self,
        level: &LevelInfo,
        spawn: bool,
        progress: &mut dyn FnMut(LoadProgress),
    ) -> Result<LoadedWorld, String> {
        let failed = |e: &dyn std::fmt::Display| format!("cannot load {}: {e}", level.id);
        let options = LoadOptions {
            crumbs_level: self.crumbs_level(),
            ..LoadOptions::default()
        };
        let world_stage = |done| LoadProgress {
            stage: LoadStage::World,
            done,
            total: 1,
        };
        progress(world_stage(0));
        let wld_bytes = self.vfs.read(&level.wld).map_err(|e| failed(&e))?;
        let parsed = Arc::new(ParsedWld::parse(&wld_bytes).map_err(|e| failed(&e))?);
        let (mut scene, carried, animated, spawned) = std::thread::scope(|scope| {
            let spawner = spawn
                .then(|| {
                    let parsed = Arc::clone(&parsed);
                    std::thread::Builder::new()
                        .name(format!("spawn {}", level.id))
                        .spawn_scoped(scope, move || SpawnedLevel::from_parsed(&parsed))
                        .ok()
                })
                .flatten();
            // T07-059: what a mover carries is drawn and collided at its live placement, so it leaves the baked
            // batches and the static collision. A world that cannot be read for its records keeps everything baked.
            // T09-081: so are the static models a level script makes `Disappear`/`Appear`, which must be
            // drawn and collided only while they are there.
            // T09-277: so are the doors a script opens by a clip, whose hulls then move with it.
            let carried = || {
                let records = world_records_in(&parsed).ok();
                records.map(|records| {
                    let macros = macro_world_in(&parsed);
                    let vfs = Some(self.vfs.as_ref() as &dyn Vfs);
                    let mut carried = ss2_game::entities::mover_child_serials(&records);
                    carried.extend(ss2_game::entities::macro_hidden_serials_in(
                        &macros, &records, vfs,
                    ));
                    let mut animated =
                        ss2_game::entities::macro_animated_serials_in(&macros, &records, vfs);
                    // T09-275: and those the level configures a clip for.
                    animated.extend(ss2_game::entities::posed_hull_candidates(&records));
                    (carried, animated)
                })
            };
            let (carried, world) = both(carried, || {
                World::from_decoded(&parsed.container, &parsed.decoded)
            });
            let mut world = world.map_err(|e| failed(&e))?;
            let nav_mesh = world.nav_mesh.take();
            let (carried, animated) = carried.unwrap_or_default();
            // The spawner holds the other reference: the decoded file goes when both are done with it.
            drop(parsed);
            stop_if_given_up();
            progress(world_stage(1));
            let scene =
                load_level_from_world(self.vfs.as_ref(), &level.wld, &world, &options, progress);
            // A spawner that panicked leaves the spawn to `build_session`.
            let spawned = spawner.and_then(|s| s.join().ok()).map(|spawned| {
                spawned.map(|mut spawned| {
                    spawned.set_nav_mesh(nav_mesh);
                    spawned
                })
            });
            Ok::<_, String>((scene, carried, animated, spawned))
        })?;
        stop_if_given_up();
        let mut carried = carried;
        carried.extend(ss2_game::entities::animated_hull_serials(
            self.vfs.as_ref(),
            &scene,
            &animated,
        ));
        let detached = scene.detach_entities(&carried);
        if detached > 0 {
            tracing::info!(level = %level.id, placements = detached, "placements carried by a mover set apart");
        }
        // T09-027c/T09-163: what the models that break turn into.
        let breakable = ss2_game::play::add_destruction_substitutes(self.vfs.as_ref(), &mut scene);
        if breakable > 0 {
            tracing::info!(level = %level.id, placements = breakable, "placements that can break");
        }
        for line in &scene.skipped {
            tracing::debug!(level = %level.id, "skipped: {line}");
        }
        if !scene.skipped.is_empty() {
            tracing::info!(
                level = %level.id,
                skipped = scene.skipped.len(),
                "the level loaded without some of its parts"
            );
        }
        log_memory(&level.id, &scene, "scene memory as loaded");
        Ok(LoadedWorld {
            scene,
            wld_bytes,
            spawned,
        })
    }
}

/// What [`GameData::load_world`] read.
pub(crate) struct LoadedWorld {
    pub(crate) scene: LevelScene,
    /// The raw `.wld` bytes.
    pub(crate) wld_bytes: Vec<u8>,
    /// The level's gameplay entities and navigation mesh, when they were asked for and the thread for them ran.
    pub(crate) spawned: Option<Result<SpawnedLevel, GameplayError>>,
}

/// Log what a loaded level keeps on the CPU, in KiB by kind (T02-021).
pub(crate) fn log_memory(level: &str, scene: &LevelScene, what: &str) {
    let m = scene.memory();
    let kib = |bytes: usize| bytes / 1024;
    tracing::info!(
        level,
        total_kib = kib(m.total()),
        textures_kib = kib(m.textures),
        lightmaps_kib = kib(m.lightmaps),
        meshes_kib = kib(m.meshes),
        skinned_kib = kib(m.skinned_meshes),
        animations_kib = kib(m.animations),
        collision_kib = kib(m.collision),
        crumbs_kib = kib(m.crumbs),
        "{what}"
    );
}

/// What [`upload`] put on the GPU.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct UploadReport {
    /// Meshes uploaded (one per model part that has instances).
    pub meshes: usize,
    /// Textures uploaded.
    pub textures: usize,
    /// Textures drawn white because the GPU cannot use their format or the upload failed.
    pub textures_replaced: usize,
    /// Instances placed, summed over all batches.
    pub instances: usize,
    /// Whether the level's sky was set.
    pub sky: bool,
    /// Placements drawn with their own lightmap (one batch each per model part).
    pub lightmapped: usize,
    /// Animated placements (RFC 0013 amendment 8).
    pub skinned_instances: usize,
    /// Skinned draws: one per part of each animated placement.
    pub skinned_draws: usize,
    /// Attachment slots read across every animated model (RFC 0013 amendment 11, T04-046).
    pub attachments: usize,
    /// Of those, filled and not hidden: drawn every frame as world batches, one per part of the held model.
    pub attachments_drawn: usize,
    /// Placements a mover carries, drawn apart from the baked batches (T07-059, `crate::mover_render`).
    pub mover_parts: usize,
    /// Ground crumbs (grass tufts, pebbles) handed to the renderer, over every field (T04-064).
    pub crumbs: usize,
    /// Model parts drawn as layered ground (T04-065).
    pub layered: usize,
    /// Model parts drawn as water (T04-066).
    pub water: usize,
}

/// One part of one attachment's held model, uploaded once (T04-046): the mesh and material stay fixed; only the
/// instance matrix (which follows the bone) is rebuilt every frame.
#[derive(Clone, Debug, PartialEq)]
struct AttachmentPart {
    mesh: MeshHandle,
    texture: Option<TextureHandle>,
    tint: [f32; 4],
    alpha_cutoff: Option<f32>,
    shade: Option<ShadeLook>,
    /// Its material's later configs (RFC 0013 amendment 26).
    passes: Vec<PassLook>,
}

/// One visible, filled attachment of one animated placement (T04-046): which bone of the placement's own palette
/// it follows, its bone-space offset, and its held model's draw parts.
struct AttachmentDraw {
    /// Index into [`ss2_world::scene::LevelScene::skinned_instances`].
    skinned_instance: usize,
    /// Index into the placement's model's skeleton bones (`ss2_world::scene::Attachment::bone`).
    bone: usize,
    /// The slot's placement relative to the bone.
    offset: Mat4,
    parts: Vec<AttachmentPart>,
}

/// What [`upload`] keeps on hand so attachments can be re-posed every frame ([`pose_attachments`]) without
/// recreating any mesh: the static batches and the items' stay as they were sent ([`Renderer::set_world_after`]), and
/// only the attachments' freshly computed instance matrices follow them.
pub(crate) struct WorldUpload {
    pub(crate) report: UploadReport,
    /// [`pose_attachments`] sends them when somebody else sent a list, or when `sent` is `None`: whoever changes them
    /// does either.
    pub(crate) static_batches: Vec<WorldBatch>,
    /// What the list the renderer draws begins with, if [`pose_attachments`] was the last to send one (T03-104).
    sent: Option<SentWorld>,
    /// The first of `static_batches` that has changed since they were sent (T03-109).
    changed: Option<usize>,
    attachments: Vec<AttachmentDraw>,
    /// The level's own animated placements, posed at time 0 (T04-048, same draws [`upload_skinned`]
    /// built): [`Renderer::set_skinned`] replaces the whole skinned pool too, so T09-040's puppet
    /// models (drawn in the same pool, appended after these) are resent together with these every
    /// time the puppet roster changes, without rebuilding the level's own part from scratch.
    pub(crate) base_skinned: Vec<SkinnedDraw>,
    /// Where the placements a mover carries sit in `base_skinned` (T07-059); `crate::mover_render::pose`
    /// moves them every frame.
    pub(crate) movers: crate::mover_render::MoverDraws,
    /// The placements that break (T09-163); `crate::scenery_render::show` switches their phases.
    pub(crate) scenery: crate::scenery_render::SceneryDraws,
    /// The level's own flares, as they were sent (T09-264: the crystals' are sent with them).
    pub(crate) flares: Vec<ss2_render_api::flares::Flare<TextureHandle>>,
    /// Those that stand now (T06-068: a flare goes with the model it hangs on).
    pub(crate) flares_shown: Vec<ss2_render_api::flares::Flare<TextureHandle>>,
}

impl WorldUpload {
    /// [`WorldUpload::static_batches`] have changed from the one at `first` on: [`pose_attachments`] sends them.
    pub(crate) fn changed_from(&mut self, first: usize) {
        let first = self.changed.map_or(first, |before| before.min(first));
        self.changed = Some(first);
    }
}

/// The list that begins with [`WorldUpload::static_batches`] and the items' batches.
struct SentWorld {
    /// [`Renderer::world_serial`] after it was sent.
    serial: u64,
    /// Held, so that another list of items is never at the same place in memory.
    items: Arc<[WorldBatch]>,
}

/// The lightmap a part of a lit placement is drawn with: the placement's `lightmap`, unless the part has no
/// `lightmap_uvs` (its model has none: it is lit like a model without one) or its material renames the lightmap away (T04-079,
/// RFC 0013 amendment 28: the original draws it without, lit as an unlit placement's part or full bright).
pub(crate) fn part_lightmap<T>(
    lightmap: Option<T>,
    lightmap_uvs: bool,
    material: &MaterialData,
) -> Option<T> {
    lightmap.filter(|_| lightmap_uvs && !material.drops_lightmap)
}

/// How a material's alpha is drawn: a blended shade material keeps all of its texels (the renderer blends it); any
/// other blending is drawn as a cutout, but a plain faint pane (the loader's stand-in for glass) as screen-door
/// transparency, which a cutout would drop altogether.
pub(crate) fn alpha_cutoff(material: &MaterialData) -> Option<f32> {
    // A surface the renderer blends (RFC 0013 amendments 17 and 29) keeps all of its texels.
    if material
        .shade
        .as_ref()
        .is_some_and(|s| drawn_blended(s.blend))
    {
        return None;
    }
    if material.alpha == AlphaMode::Blend
        && material.base_texture.is_none()
        && material.base_color[3] < 0.5
    {
        return Some(-1.0);
    }
    match material.alpha {
        AlphaMode::Opaque => None,
        AlphaMode::Mask { cutoff } => Some(cutoff),
        AlphaMode::Blend => Some(0.5),
    }
}

/// Whether the renderer draws a shade material with blend mode `blend` blended: every mode but the unblended one; the
/// order-free ones in the order given (RFC 0013 amendment 17), alpha and premultiplied blending back to front
/// (amendment 29, T04-072).
fn drawn_blended(blend: ParticleBlend) -> bool {
    blend != ParticleBlend::Opaque
}

/// Whether a part's mesh is to carry its second coordinates for `material`'s shade textures (RFC 0013 amendment 29):
/// the part has them and the material reads a texture there, in its own look or in a pass's (T04-084; T04-154: of any
/// program).
pub(crate) fn reads_second_uvs(material: &MaterialData, part_has_them: bool) -> bool {
    let reads = ss2_render_api::scene_data::ShadeMaterial::reads_second_uvs;
    part_has_them
        && (material.shade.as_ref().is_some_and(reads)
            || material.passes.iter().any(|p| p.program.reads_second_uvs()))
}

/// Whether a part's material reads a shade or add texture on the part's third coordinates (T04-086), as
/// [`reads_second_uvs`]; the part has them only together with its second ones.
pub(crate) fn reads_third_uvs(material: &MaterialData, part_has_them: bool) -> bool {
    let reads = ss2_render_api::scene_data::ShadeMaterial::reads_third_uvs;
    part_has_them
        && (material.shade.as_ref().is_some_and(reads)
            || material.passes.iter().any(|p| p.program.reads_third_uvs()))
}

/// Which extra texture coordinates a part's mesh was made with, for [`shade_look`] and [`pass_looks`]: a layer on a set
/// the mesh does not have is left out. A `bool` is the second coordinates alone (an animated mesh has no third ones).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MeshUvs {
    pub second: bool,
    pub third: bool,
}

impl From<bool> for MeshUvs {
    fn from(second: bool) -> Self {
        MeshUvs {
            second,
            third: false,
        }
    }
}

/// The extra coordinates a static part's mesh is made with for `material` ([`create_part_mesh`]).
pub(crate) fn model_part_uvs(material: &MaterialData, part: &ModelPart) -> MeshUvs {
    let second = reads_second_uvs(material, part.mask_uvs.is_some());
    MeshUvs {
        second,
        third: second && reads_third_uvs(material, part.third_uvs.is_some()),
    }
}

/// A shade material's look for the renderer (RFC 0013 amendment 17, T04-067), its textures looked up by `texture`
/// (a layer whose texture is missing is left out); `None` for the other materials. A shade or add texture on the
/// mesh part's second or third coordinates (amendments 29 and 35) is kept when the mesh is made with them (`uvs`: a
/// static mesh by [`model_part_uvs`], a level's skinned mesh when its part has second ones) and left out otherwise.
pub(crate) fn shade_look(
    material: &MaterialData,
    uvs: impl Into<MeshUvs>,
    texture: impl Fn(u32) -> Option<TextureHandle>,
) -> Option<ShadeLook> {
    let uvs = uvs.into();
    let s = material.shade.as_ref()?;
    let layer =
        |l: Option<ss2_render_api::scene_data::MaterialLayer>, second: bool, third: bool| {
            let l = l.filter(|_| (uvs.second || !second) && (uvs.third || !third))?;
            Some(LayerTexture {
                texture: texture(l.texture)?,
                colour: l.colour,
                uv: l.uv,
            })
        };
    // The renderer multiplies by the shades in order: a missing one ends the list.
    let mut shades = [None; 3];
    for (slot, l) in shades.iter_mut().zip(
        s.shades
            .iter()
            .zip(s.second_uv.into_iter().zip(s.third_uv))
            .map(|(l, (second, third))| layer(*l, second, third))
            .take_while(Option::is_some),
    ) {
        *slot = l;
    }
    let add = layer(s.add, s.second_uv[3], s.third_uv[3]);
    // T04-133: a blend-layers material that lost a texture its masks need is drawn as its base texture alone.
    let count = 1 + shades.iter().flatten().count();
    let layers = s.layers.filter(|l| {
        l.is_drawable(count) && (uvs.second || !l.base_second_uv) && (uvs.third || !l.base_third_uv)
    });
    if s.layers.is_some() && layers.is_none() {
        shades = [None; 3];
    }
    let kept = |on: [bool; 4], has: bool| if has { on } else { [false; 4] };
    Some(ShadeLook {
        colour: s.colour,
        full_bright: s.full_bright,
        one_sided: !material.double_sided,
        blend: if drawn_blended(s.blend) {
            s.blend
        } else {
            ParticleBlend::Opaque
        },
        base_uv: s.base_uv,
        shades,
        add,
        second_uv: kept(s.second_uv, uvs.second),
        third_uv: kept(s.third_uv, uvs.third),
        layers,
        animation: s.animation.clone(),
    })
}

/// Upload a static model part's mesh, with its second and third coordinates when `material`'s shade textures read them
/// ([`model_part_uvs`]; T04-084: a door's, mover's, item's, held model's or tool's; T04-086: the third), and say which
/// it carries: [`shade_look`]'s `uvs`.
pub(crate) fn create_part_mesh(
    renderer: &mut Renderer,
    part: &ModelPart,
    material: &MaterialData,
) -> Result<(MeshHandle, MeshUvs), ss2_render::RenderError> {
    let uvs = model_part_uvs(material, part);
    match &part.mask_uvs {
        Some(second) if uvs.second => {
            let third = part.third_uvs.as_deref().filter(|_| uvs.third);
            Ok((renderer.create_shade_mesh(&part.mesh, second, third)?, uvs))
        }
        _ => Ok((renderer.create_mesh(&part.mesh)?, MeshUvs::default())),
    }
}

/// Upload an animated model part's mesh, with its second and third coordinates when it has them (the loader gives
/// them to a part only when its shade material reads a texture there, T04-072, T04-086): a level's animated placement,
/// a character, a door or the view model (T04-084). Its draws pass [`skinned_part_uvs`] to [`shade_look`].
pub(crate) fn create_skinned_part_mesh(
    renderer: &mut Renderer,
    part: &SkinnedPart,
) -> Result<SkinnedMeshHandle, ss2_render::RenderError> {
    match (&part.mask_uvs, &part.third_uvs) {
        (Some(second), Some(third)) => {
            renderer.create_skinned_mesh_with_third_uvs(&part.mesh, second, third)
        }
        (Some(second), None) => renderer.create_skinned_mesh_with_second_uvs(&part.mesh, second),
        (None, _) => renderer.create_skinned_mesh(&part.mesh),
    }
}

/// The extra coordinates [`create_skinned_part_mesh`] made `part`'s mesh with, for [`shade_look`] and [`pass_looks`].
pub(crate) fn skinned_part_uvs(part: &SkinnedPart) -> MeshUvs {
    let second = part.mask_uvs.is_some();
    MeshUvs {
        second,
        third: second && part.third_uvs.is_some(),
    }
}

/// A layered material's look for the renderer (RFC 0013 amendment 15, T04-065) on `mesh` (made with the mask
/// coordinates), drawn at `instances`.
pub(crate) fn layered_batch(
    mesh: MeshHandle,
    look: &ss2_render_api::scene_data::LayeredMaterial,
    textures: &[TextureHandle],
    instances: Vec<Mat4>,
    lightmap: Option<TextureHandle>,
) -> LayeredBatch {
    let texture = |l: ss2_render_api::scene_data::MaterialLayer| LayerTexture {
        texture: textures[l.texture as usize],
        colour: l.colour,
        uv: l.uv,
    };
    LayeredBatch {
        mesh,
        mask: LayerTexture {
            texture: textures[look.mask as usize],
            colour: [0.5; 4],
            uv: look.mask_uv,
        },
        layers: look.layers.map(|l| l.map(texture)),
        turns: look.turns,
        shades: look.shades.map(|l| l.map(texture)),
        instances,
        lightmap,
        // T04-076: the layers' scrolling (lava, the fire place).
        animation: look.animation.clone(),
    }
}

/// A water material's look for the renderer (RFC 0013 amendment 16, T04-066, T04-076) on `mesh` (made with the mask
/// coordinates, `has_mask_uvs`: a mask without its own coordinates would be read at one texel), drawn at `instances`.
pub(crate) fn water_batch(
    mesh: MeshHandle,
    look: &ss2_render_api::scene_data::WaterMaterial,
    has_mask_uvs: bool,
    textures: &[TextureHandle],
    instances: Vec<Mat4>,
) -> WaterBatch {
    let layer = |l: ss2_render_api::scene_data::MaterialLayer| (textures[l.texture as usize], l.uv);
    WaterBatch {
        mesh,
        reflection: textures[look.reflection as usize],
        bump: look.bump.map(layer),
        bump_rotation: look.bump_rotation,
        scattering: look.scattering,
        mask: look.mask.filter(|_| has_mask_uvs).map(layer),
        colour: look.colour,
        fresnel: look.fresnel,
        ripple: look.ripple,
        // T04-076: the waves and their modifiers (the rivers' travelling waves, scrolling bump maps).
        waves: look.waves,
        wave_strength: look.wave_strength,
        flatness: look.flatness,
        full_bright: look.full_bright,
        opaque: look.opaque,
        one_sided: look.one_sided,
        animation: look.animation.clone(),
        instances,
    }
}

/// A refraction material's look for the renderer (RFC 0013 amendment 25, T04-078). Its shade mask is left out on a
/// mesh made without the mask coordinates (`mask_uvs`), where it would be read at one texel.
pub(crate) fn refraction_look(
    look: &RefractionMaterial,
    mask_uvs: bool,
    textures: &[TextureHandle],
) -> RefractionLook {
    let layer = |l: MaterialLayer| (textures[l.texture as usize], l.uv);
    RefractionLook {
        bump: look.bump.map(layer),
        mask: look.mask.filter(|_| mask_uvs).map(layer),
        colour: look.colour,
        distortion: look.distortion,
        ripple: look.ripple,
        two_sided: look.two_sided,
        animation: look.animation.clone(),
    }
}

/// Whether `material` is glass: it refracts and is not water, whose refraction is only what is under its surface.
pub(crate) fn is_glass(material: &MaterialData) -> bool {
    material.refraction.is_some() && material.water.is_none()
}

/// A glass part outside the level's placements (T04-087: a projectile's body, a shard), on the GPU.
pub(crate) struct GlassPart {
    mesh: MeshHandle,
    bounds: Aabb,
    look: RefractionLook,
}

impl GlassPart {
    /// Upload `mesh` with the coordinates of its shade mask, `mask_uvs`; `None` when `material` is not glass.
    pub(crate) fn upload(
        renderer: &mut Renderer,
        mesh: &MeshData,
        mask_uvs: Option<&[[f32; 2]]>,
        material: &MaterialData,
        textures: &[TextureHandle],
    ) -> Result<Option<Self>, ss2_render::RenderError> {
        let Some(look) = material.refraction.as_ref().filter(|_| is_glass(material)) else {
            return Ok(None);
        };
        let none = vec![[0.0; 2]; mesh.vertices.len()];
        Ok(Some(Self {
            mesh: renderer.create_layered_mesh(mesh, mask_uvs.unwrap_or(&none))?,
            bounds: mesh
                .bounds()
                .unwrap_or_else(|| Aabb::new(Default::default(), Default::default())),
            look: refraction_look(look, mask_uvs.is_some(), textures),
        }))
    }

    /// The part drawn at each of `instances`.
    pub(crate) fn batch(&self, instances: Vec<Mat4>) -> RefractionBatch {
        RefractionBatch {
            mesh: self.mesh,
            bounds: self.bounds,
            look: self.look.clone(),
            instances,
        }
    }
}

/// The look a skinned draw of `material` refracts with (T04-080: what a mover carries, what is animated), on a mesh
/// made with the mask coordinates or not; `None` draws it as any other material. A water material's refraction is
/// only what is under its surface, so it is not taken here.
pub(crate) fn skinned_refraction(
    material: &MaterialData,
    mask_uvs: bool,
    textures: &[TextureHandle],
) -> Option<RefractionLook> {
    let look = material
        .refraction
        .as_ref()
        .filter(|_| is_glass(material))?;
    Some(refraction_look(look, mask_uvs, textures))
}

/// A material's later configs for the renderer (RFC 0013 amendment 26, T04-071), its textures looked up by `texture`:
/// each drawn over the one before with its own blend type, as the original draws a preset. A texture that is missing
/// is drawn as the program's stand-in (a shade pass without its base texture is left out). A pass's textures on
/// the part's second and third coordinates are kept when the mesh is made with them (`uvs`, as [`shade_look`]'s; T04-084,
/// T04-086, T04-154). A lightmapped specular or reflection pass on a mesh with third coordinates loses its texture on
/// the second ones: the renderer has no room for the lightmap's beside them.
pub(crate) fn pass_looks(
    material: &MaterialData,
    uvs: impl Into<MeshUvs>,
    texture: impl Fn(u32) -> Option<TextureHandle>,
) -> Vec<PassLook> {
    use ss2_render_api::scene_data::{PassProgram, TiledTexture};
    let uvs = uvs.into();
    let tiled = |t: Option<TiledTexture>, lightmapped: bool| {
        let t = t.filter(|t| !t.second_uv || (uvs.second && !(lightmapped && uvs.third)))?;
        Some(TiledTexture {
            texture: texture(t.texture)?,
            uv: t.uv,
            second_uv: t.second_uv,
        })
    };
    material
        .passes
        .iter()
        .filter_map(|p| {
            let program = match &p.program {
                PassProgram::Shade(s) => {
                    let shade = MaterialData {
                        shade: Some(s.clone()),
                        double_sided: p.double_sided,
                        passes: Vec::new(),
                        ..MaterialData::FALLBACK
                    };
                    let mut look = shade_look(&shade, uvs, &texture)?;
                    // A pass lands on its first config's pixels, so its blending does not depend on the order.
                    look.blend = s.blend;
                    PassLookProgram::Shade(look)
                }
                PassProgram::Specular(s) => {
                    PassLookProgram::Specular(ss2_render_api::scene_data::SpecularMaterial {
                        colour: s.colour,
                        specular_colour: s.specular_colour,
                        power: s.power,
                        gloss: s.gloss,
                        full_bright: s.full_bright,
                        blend: s.blend,
                        base_uv: s.base_uv,
                        detail: tiled(s.detail, p.lightmapped),
                        shade: tiled(s.shade, p.lightmapped),
                        animation: s.animation.clone(),
                    })
                }
                PassProgram::Reflection(r) => {
                    PassLookProgram::Reflection(ss2_render_api::scene_data::ReflectionMaterial {
                        colour: r.colour,
                        cube: r.cube.and_then(&texture),
                        fresnel: r.fresnel,
                        bump: tiled(r.bump, p.lightmapped),
                        bump_power: r.bump_power,
                        shade: tiled(r.shade, p.lightmapped),
                        shade_strength: r.shade_strength,
                        height: r.height.and_then(|h| {
                            Some(ss2_render_api::scene_data::HeightMap {
                                texture: texture(h.texture)?,
                                scale: h.scale,
                                bias: h.bias,
                            })
                        }),
                        full_bright: r.full_bright,
                        blend: r.blend,
                        animation: r.animation.clone(),
                    })
                }
                PassProgram::NormalMapped(n) => PassLookProgram::NormalMapped(
                    ss2_render_api::scene_data::NormalMappedMaterial {
                        colour: n.colour,
                        base_uv: n.base_uv,
                        normal: tiled(n.normal, p.lightmapped),
                        bump_strength: n.bump_strength,
                        specular_colour: n.specular_colour,
                        power: n.power,
                        height: n.height.and_then(|h| {
                            Some(ss2_render_api::scene_data::HeightMap {
                                texture: texture(h.texture)?,
                                scale: h.scale,
                                bias: h.bias,
                            })
                        }),
                        blend: n.blend,
                        animation: n.animation.clone(),
                    },
                ),
            };
            let texture = p.texture.and_then(&texture);
            if matches!(program, PassLookProgram::Shade(_)) && texture.is_none() {
                return None;
            }
            let mut alpha_cutoff = match p.alpha {
                AlphaMode::Mask { cutoff } => Some(cutoff),
                _ => None,
            };
            // T04-082: a first config drawn in place of the draw is blended as a draw is (sorted back to front when its
            // blending depends on the order, T04-072).
            let mut program = program;
            if p.replaces_base && !drawn_blended(program.blend()) {
                if program.blend() != ParticleBlend::Opaque {
                    alpha_cutoff = alpha_cutoff.or(Some(0.5));
                }
                program.set_blend(ParticleBlend::Opaque);
            }
            Some(PassLook {
                texture,
                alpha_cutoff,
                program,
                replaces_base: p.replaces_base,
                one_sided: !p.double_sided,
                lightmapped: p.lightmapped,
            })
        })
        .collect()
}

/// The later configs of `material` as a surface of their own, for a first config drawn by another renderer pass (T04-133:
/// a layered ground), whose depth they land on; `None` without any.
fn passes_alone(material: &MaterialData) -> Option<MaterialData> {
    let mut passes = material.passes.clone();
    passes.first_mut()?.replaces_base = true;
    Some(MaterialData {
        passes,
        ..MaterialData::FALLBACK
    })
}

/// Where the original keeps its options (the install's own `Sam2.ini`).
pub(crate) const OPTIONS_FILE: &str = "Content/SeriousSam2/Sam2.ini";

/// Where the original keeps the players' profiles (a folder per profile, each with a `Profile.txt` and a `Profile.dat`).
const PROFILES_DIR: &str = "Content/SeriousSam2/PlayerProfiles";

/// The most profiles the original keeps (`plp_iMaxPlayerProfiles`).
const MAX_PROFILES: usize = 64;

/// The settings `own` of a mod, with the language of the base game's settings `base` where they name none (T13-045). The original
/// takes the mod's file alone; an edition in another language names it in the base game's, and would lose it with a mod on.
fn with_language_of(own: Vec<u8>, base: Option<&[u8]>) -> Vec<u8> {
    const KEY: &str = "str_strCurrentLocale";
    let language = |text: &[u8]| {
        let text = ss2_vfs::decode_text(text);
        let value = crate::controls::ini_value(&text, KEY)?
            .trim_matches('"')
            .trim();
        (!value.is_empty()).then(|| value.to_owned())
    };
    let utf16 = own.starts_with(&[0xFF, 0xFE]) || own.starts_with(&[0xFE, 0xFF]);
    match base.and_then(language) {
        Some(named) if !utf16 && language(&own).is_none() => {
            // The first line with a name counts.
            let mut all = format!("{KEY} = \"{named}\";\r\n").into_bytes();
            all.extend_from_slice(own.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&own));
            all
        }
        _ => own,
    }
}

/// The profile files in the folder `from` of the install in `dir` as one memory layer at [`PROFILES_DIR`] (T10-040): the keys and the crosshair of the active
/// profile are read from them. They lie loose beside the archives, so without this the profile was never seen.
/// `None` when the install has no profiles. Found whatever the case of the names, as the options file is (T10-221).
fn loose_profiles(dir: &Path, from: &str) -> Option<ss2_vfs::MemoryVfs> {
    let mut layer = ss2_vfs::MemoryVfs::new();
    let mut any = false;
    let folders = from.split('/').fold(vec![dir.to_path_buf()], |at, name| {
        at.iter()
            .flat_map(|dir| ss2_vfs::folders_ignoring_case(dir, name))
            .collect()
    });
    let folders = (folders.iter()).filter_map(|dir| std::fs::read_dir(dir).ok());
    for folder in folders.flatten().flatten().take(MAX_PROFILES) {
        let Some(name) = folder.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        for file in ["Profile.txt", "Profile.dat"] {
            let found = ss2_vfs::find_ignoring_case(&folder.path(), file);
            if let Some(bytes) = found.and_then(|file| std::fs::read(file).ok()) {
                any |= layer
                    .insert(&format!("{PROFILES_DIR}/{name}/{file}"), bytes)
                    .is_ok();
            }
        }
    }
    any.then_some(layer)
}

/// The bloom bias the original runs with: `efx_fBloomBias` in the install's options file (RFC 0013 amendment 18; the
/// menu writes 0, 0.8, 1, 1.1 or 1.2 there), or the engine's default 1 when it is missing or unreadable.
pub(crate) fn bloom_bias(vfs: &dyn Vfs) -> f32 {
    ss2_vfs::VfsPath::new(OPTIONS_FILE)
        .ok()
        .and_then(|path| vfs.read(&path).ok())
        .and_then(|bytes| ini_number(&String::from_utf8_lossy(&bytes), "efx_fBloomBias"))
        .filter(|v| v.is_finite())
        .unwrap_or(ss2_render::DEFAULT_BLOOM_BIAS)
}

/// The particle amount the original runs with: `efx_fParticleBias` in the install's options file (its video options write
/// 0.75, 1, 1.25, 1.5 or 2 there), or the engine's default 1 ([`ss2_particles::ParticleSystem::set_bias`] keeps it in range).
/// A phone does not follow it, as with the model detail ([`install_lod_bias`]).
pub(crate) fn particle_bias(vfs: &dyn Vfs) -> f32 {
    particle_bias_on(cfg!(target_os = "android"), vfs)
}

fn particle_bias_on(phone: bool, vfs: &dyn Vfs) -> f32 {
    if phone {
        return 1.0;
    }
    ss2_vfs::VfsPath::new(OPTIONS_FILE)
        .ok()
        .and_then(|path| vfs.read(&path).ok())
        .and_then(|bytes| ini_number(&String::from_utf8_lossy(&bytes), "efx_fParticleBias"))
        .unwrap_or(1.0)
}

/// The model detail the original runs with, as a `lod_bias` to add to the quality's: `ren_fLODBias` in the install's options
/// file multiplies every switch distance's judged number (its video options write 1.5, 1, 0.75, 0.5 or 0.25 there; the
/// engine keeps it within 0 to 4), so it is the base-2 logarithm of that; 0 when the file or the line is missing. A
/// phone does not follow it: the install's value is a PC's choice.
pub(crate) fn install_lod_bias(vfs: &dyn Vfs) -> f32 {
    if cfg!(target_os = "android") {
        return 0.0;
    }
    ss2_vfs::VfsPath::new(OPTIONS_FILE)
        .ok()
        .and_then(|path| vfs.read(&path).ok())
        .and_then(|bytes| ini_number(&String::from_utf8_lossy(&bytes), "ren_fLODBias"))
        .filter(|v| v.is_finite())
        .map_or(0.0, |v| v.clamp(1.0 / 16.0, 4.0).log2())
}

/// The anti-aliasing level the original runs with: `gfx_iAntiAliasing` in the install's options file, clamped to 0 to
/// 4 as the original clamps it, or its shipped 2 when the file or the line is missing.
pub(crate) fn anti_aliasing_level(vfs: &dyn Vfs) -> u32 {
    /// What the install's `Sam2.ini` holds (the video options' middle step).
    const DEFAULT_LEVEL: i64 = 2;
    let from_file = || {
        ss2_vfs::VfsPath::new(OPTIONS_FILE)
            .ok()
            .and_then(|path| vfs.read(&path).ok())
            .and_then(|bytes| ini_number(&String::from_utf8_lossy(&bytes), "gfx_iAntiAliasing"))
            .filter(|v| v.is_finite())
            .map(|v| v as i64)
    };
    // A phone's GPU draws a 2712 by 1220 picture: 4x multisampling at that size is what the first run on one felt (T03-091), so there the
    // install's value is not followed (it is a PC's choice); the player's own choice on the options screen still is.
    let default = if cfg!(target_os = "android") {
        ANDROID_DEFAULT_LEVEL
    } else {
        from_file().unwrap_or(DEFAULT_LEVEL)
    };
    default.clamp(0, 4) as u32
}

/// The anti-aliasing level of a player who has not chosen one (T04-150): the install's ([`anti_aliasing_level`]), but where
/// multisampling costs too much or is not to be had, FXAA in its place, and nothing on the weakest devices. The install's level
/// was chosen for a card of its own memory: on an integrated GPU 4x adds 30 to 80 % to the world's time (30 ms for 17
/// at 1920x1080 on an Intel UHD), and dynamic resolution would pay for it with a blurred picture. `tier` is what the adapter
/// suggests, `counts` the sample counts it offers. `SS2_ANTI_ALIASING` (0 to 5, 5 for FXAA) overrides it, a diagnostic to
/// compare pictures.
pub(crate) fn unchosen_anti_aliasing(tier: QualityTier, counts: &[u32], vfs: &dyn Vfs) -> u8 {
    let from_env = std::env::var("SS2_ANTI_ALIASING")
        .ok()
        .and_then(|v| v.trim().parse::<u8>().ok());
    from_env.map_or_else(
        || affordable_anti_aliasing(tier, counts, anti_aliasing_level(vfs) as u8),
        |level| level.min(AA_FXAA_LEVEL),
    )
}

/// `level` (of the install) as a device of `tier` with these sample `counts` takes it ([`unchosen_anti_aliasing`]).
pub(crate) fn affordable_anti_aliasing(tier: QualityTier, counts: &[u32], level: u8) -> u8 {
    let multisamples = counts.iter().any(|&n| n > 1);
    match tier {
        _ if level == 0 => 0,
        QualityTier::Low => 0,
        QualityTier::Medium => AA_FXAA_LEVEL,
        QualityTier::High | QualityTier::Ultra if multisamples => level,
        QualityTier::High | QualityTier::Ultra => AA_FXAA_LEVEL,
    }
}

/// The anti-aliasing level a phone starts with: none (the player can raise it on the options screen).
const ANDROID_DEFAULT_LEVEL: i64 = 0;

/// Make the renderer draw with the anti-aliasing level: the player's choice on the options screen when they have made
/// one (`chosen`), else what suits the device (see [`unchosen_anti_aliasing`]). A level `n` means `1 << n` samples, which
/// the renderer lowers to what the device supports; the FXAA level draws without multisampling and smooths the picture. Call before the level is uploaded (a change drops the world).
pub(crate) fn apply_anti_aliasing(renderer: &mut Renderer, vfs: &dyn Vfs, chosen: Option<u8>) {
    let level = chosen.unwrap_or_else(|| {
        let tier = renderer.report().default_quality_tier();
        unchosen_anti_aliasing(tier, &renderer.msaa_counts(), vfs)
    });
    // The options screen's FXAA word: no multisampling, a smoothing pass over the finished world instead (T04-029b).
    if level == AA_FXAA_LEVEL {
        renderer.set_msaa(1);
        renderer.set_fxaa(true);
        return;
    }
    renderer.set_fxaa(false);
    let wanted = 1u32 << level.min(4);
    let used = renderer.set_msaa(wanted);
    if used != renderer.msaa() || used != wanted {
        tracing::info!(wanted, used, "anti-aliasing samples");
    }
}

/// A diagnostic for a still (T04-151): `SS2_SHOT_QUALITY` draws it with the graphics settings of a tier, as the game does when
/// the player has chosen none, to see what each setting costs on a chip. The value is `tier` (`auto` for the one this adapter
/// gets at the start), then any `name=value` of the settings, comma between: `medium,render_scale=0.7,bloom=off`. Without the
/// variable a still is drawn with the renderer's own values, as it always was.
fn shot_quality(renderer: &Renderer) -> Option<ss2_render_api::quality::QualitySettings> {
    asked_quality("SS2_SHOT_QUALITY", renderer)
}

/// The quality the environment variable `variable` names, written as [`shot_quality`] says.
pub(crate) fn asked_quality(
    variable: &str,
    renderer: &Renderer,
) -> Option<ss2_render_api::quality::QualitySettings> {
    use ss2_render_api::quality::QualitySettings;
    let text = std::env::var(variable).ok()?;
    let mut parts = text.split(',').map(str::trim).filter(|p| !p.is_empty());
    let first = parts.next()?;
    let tier = if first.eq_ignore_ascii_case("auto") {
        renderer.report().default_quality_tier()
    } else {
        QualityTier::from_name(first)?
    };
    let mut quality = QualitySettings::preset(tier);
    for part in parts {
        let Some((name, value)) = part.split_once('=') else {
            eprintln!("{variable}: {part:?} is not name=value");
            continue;
        };
        if let Err(e) = quality.set(name.trim(), value) {
            eprintln!("{variable}: {e}");
        }
    }
    eprintln!("{variable}: {quality:?}");
    Some(quality)
}

/// What of a quality the renderer holds (the rest, shadows and bloom, is the still's own): as `App` puts it to work.
pub(crate) fn apply_shot_quality(
    renderer: &mut Renderer,
    quality: &ss2_render_api::quality::QualitySettings,
    vfs: &dyn Vfs,
) {
    renderer.set_world_sampling(
        ss2_render_api::texture_sampling::WorldSampling::from_quality(quality, 16),
    );
    renderer.set_view_distance(quality.view_distance);
    renderer.set_lod_bias(crate::app::model_lod_bias(quality, Some(vfs)));
    renderer.set_render_scale(quality.render_scale);
}

/// Put `scene` on the GPU as the renderer's world, replacing what was there: one mesh and one batch per model part,
/// with every placement of its model.
///
/// # Errors
/// When a mesh cannot be uploaded or the batches are refused (the scene was validated by the loader, so this means a
/// GPU problem).
pub(crate) fn upload(renderer: &mut Renderer, scene: &LevelScene) -> Result<WorldUpload, String> {
    upload_with(renderer, scene, &scene.textures)
}

/// [`upload`] with the scene's textures given apart (T02-021): the app takes them out of the scene
/// ([`LevelScene::take_textures`]) and drops them once they are on the GPU. `textures[i]` stands for the scene's
/// texture `i`; one `textures` does not reach is drawn with the scene's own (its stand-in).
///
/// # Errors
/// As [`upload`].
pub(crate) fn upload_with(
    renderer: &mut Renderer,
    scene: &LevelScene,
    textures: &[TextureData],
) -> Result<WorldUpload, String> {
    let mut upload = TextureUpload::begin(renderer, scene)?;
    while upload.step(renderer, scene, textures) {}
    upload_world(renderer, scene, upload)
}

/// A level's textures on their way to the GPU, one at a time (T03-095); then [`upload_world`] sends the rest.
pub(crate) struct TextureUpload {
    white: TextureHandle,
    handles: Vec<TextureHandle>,
    /// How many there are.
    total: usize,
    /// Which textures keep all their levels at any texture size (T04-157): the lens flares' and glows', which the texture size
    /// option never cut (it was a clamp in the world's own sampler).
    whole: Vec<bool>,
    report: UploadReport,
}

/// The textures of `scene` that are not drawn by the world's own passes but as lens flares and glows (a cube map is known by what it
/// is).
fn whole_textures(scene: &LevelScene) -> Vec<bool> {
    let mut whole = vec![false; scene.textures.len()];
    let mut mark = |texture: u32| {
        if let Some(slot) = whole.get_mut(texture as usize) {
            *slot = true;
        }
    };
    for part in scene.flares.iter().flat_map(|f| &f.parts) {
        mark(part.texture);
    }
    whole
}

impl TextureUpload {
    /// Empty the renderer's world for `scene`.
    ///
    /// # Errors
    /// As [`upload`].
    pub(crate) fn begin(renderer: &mut Renderer, scene: &LevelScene) -> Result<Self, String> {
        renderer.clear_world();
        // Before the static batches, which take their light when they are set (RFC 0013 amendment 19, T04-073).
        renderer
            .set_lights(Some(scene.lights.clone()))
            .map_err(|e| e.to_string())?;
        let white = renderer
            .create_texture(&TextureData::solid([255, 255, 255, 255]))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            white,
            handles: Vec::with_capacity(scene.textures.len()),
            total: scene.textures.len(),
            whole: whole_textures(scene),
            report: UploadReport::default(),
        })
    }

    /// Upload the next texture (`given` as in [`upload_with`]); `false` when there is none left.
    pub(crate) fn step(
        &mut self,
        renderer: &mut Renderer,
        scene: &LevelScene,
        given: &[TextureData],
    ) -> bool {
        let i = self.handles.len();
        let Some(own) = scene.textures.get(i) else {
            return false;
        };
        let t = given.get(i).unwrap_or(own);
        let handle = if !renderer.supports(t.format) {
            None
        } else if self.whole.get(i).copied().unwrap_or(false) {
            renderer.create_texture_whole(t).ok()
        } else {
            renderer.create_texture(t).ok()
        };
        match handle {
            Some(_) => self.report.textures += 1,
            None => self.report.textures_replaced += 1,
        }
        self.handles.push(handle.unwrap_or(self.white));
        true
    }

    /// The share uploaded, 0 to 1.
    pub(crate) fn share(&self) -> f32 {
        self.handles.len() as f32 / self.total.max(1) as f32
    }
}

/// T04-145: the vis groups, which are gone past their box's cull distance. In play the items and doors are added to
/// them (`Renderer::add_vis_placements`).
fn set_vis_groups(renderer: &mut Renderer, scene: &LevelScene) {
    let group = |entity: Option<u32>| entity.and_then(|e| scene.vis_members.get(&e).copied());
    let placed: Vec<(Mat4, Option<usize>)> = scene
        .instances
        .iter()
        .chain(&scene.movable.instances)
        .map(|i| (i.transform.matrix(), group(i.entity)))
        .chain(
            scene
                .skinned_instances
                .iter()
                .chain(&scene.movable.skinned_instances)
                .map(|i| (i.transform.matrix(), group(i.entity))),
        )
        .collect();
    let flares: Vec<_> = scene
        .vis_flares
        .iter()
        .map(|&(p, g)| (p, Some(g)))
        .collect();
    renderer.set_vis_boxes(&scene.vis_boxes, &placed, &flares);
}

impl WorldUpload {
    /// What the renderer was sent of the level, in words.
    #[cfg(test)]
    pub(crate) fn fingerprint(&self, out: &mut dyn std::fmt::Write) -> std::fmt::Result {
        write!(out, "{:?}", self.static_batches)?;
        write!(out, "{:?}", self.base_skinned)?;
        write!(out, "{:?} {:?}", self.flares, self.flares_shown)?;
        self.scenery.fingerprint(out)
    }

    /// The renderer's world as [`upload`] left it, after a game was played in it (T02-049): what broke is whole, what
    /// moved stands where the level has it, and nothing the game drew over the level is left. The meshes, the textures,
    /// the lights, the sky, the crumbs and the cull distances of the level are set by the upload alone and stay.
    ///
    /// # Errors
    /// The renderer refused some of it: its world is not this one any more. Upload the level then.
    pub(crate) fn begin_again(
        &mut self,
        renderer: &mut Renderer,
        scene: &LevelScene,
    ) -> Result<(), String> {
        let said = |e: ss2_render::RenderError| e.to_string();
        renderer.set_viewmodel(None).map_err(said)?;
        renderer
            .set_viewmodel_particles(&Default::default())
            .map_err(said)?;
        renderer.set_particles(&Default::default()).map_err(said)?;
        renderer.set_moving_refraction(&[]).map_err(said)?;
        set_vis_groups(renderer, scene);
        crate::scenery_render::mend(renderer, self)?;
        self.sent = None;
        pose_attachments(renderer, scene, self, &Arc::default(), Vec::new(), 0.0)?;
        renderer
            .set_skinned(self.base_skinned.clone())
            .map_err(said)?;
        // The water and the ground a mover carries are where the last game took them, whatever was sent above.
        self.movers.resent();
        self.flares_shown = self.flares.clone();
        renderer.set_flares(&self.flares).map_err(said)
    }
}

/// The rest of [`upload_with`], once every texture is up.
///
/// # Errors
/// As [`upload`].
pub(crate) fn upload_world(
    renderer: &mut Renderer,
    scene: &LevelScene,
    upload: TextureUpload,
) -> Result<WorldUpload, String> {
    let TextureUpload {
        handles: textures,
        mut report,
        ..
    } = upload;
    // Placements without a lightmap share one batch per model part; each lightmapped placement gets its own, with its
    // lightmap (RFC 0013 amendment 2).
    // The instances of a placement that breaks, and of the models it turns into, are tagged (T09-163).
    // T04-077: placements whose own values change their model's materials share a batch only with those handing down
    // the same values (keyed by their material list).
    type Placed = (Mat4, Tag);
    // A lightmapped placement: where, its lightmap, its tag and its material list.
    type Lit = (Mat4, TextureHandle, Tag, Option<u32>);
    let mut shared: Vec<std::collections::BTreeMap<Option<u32>, Vec<Placed>>> =
        vec![std::collections::BTreeMap::new(); scene.models.len()];
    let mut lit: Vec<Vec<Lit>> = vec![Vec::new(); scene.models.len()];
    let first_phase: std::collections::BTreeMap<usize, usize> = scene
        .breakables
        .iter()
        .enumerate()
        .filter_map(|(b, breakable)| match breakable.placement {
            PlacementRef::Static(i) => Some((i, b)),
            PlacementRef::Animated(_) => None,
        })
        .collect();
    for (i, inst) in scene.instances.iter().enumerate() {
        let m = inst.model as usize;
        if m >= scene.models.len() {
            continue;
        }
        let tag = first_phase.get(&i).map(|&b| (b, 0));
        match inst.lightmap {
            Some(l) => lit[m].push((
                inst.transform.matrix(),
                textures[l as usize],
                tag,
                inst.materials,
            )),
            None => shared[m]
                .entry(inst.materials)
                .or_default()
                .push((inst.transform.matrix(), tag)),
        }
    }
    report.lightmapped = lit.iter().map(Vec::len).sum();
    // T04-024c: the placements that carry a cull distance of their own, before any batch is set.
    let own_culls: Vec<(Mat4, ss2_render_api::model_cull::PlacementCull)> = scene
        .instances
        .iter()
        .map(|i| (i.transform.matrix(), i.cull))
        .filter(|(_, c)| c.is_set())
        .collect();
    renderer.set_placement_culls(&own_culls);
    // T04-187: what stands by the sky entity is part of the sky.
    if let Some(viewer) = scene.sky_viewer {
        let in_sky: Vec<Mat4> = (scene.instances.iter())
            .filter(|i| viewer.sees(i.transform.translation))
            .map(|i| i.transform.matrix())
            .collect();
        renderer.set_sky_placements(viewer.position, &in_sky);
    }
    set_vis_groups(renderer, scene);
    renderer.set_vis_effects(scene.vis_effects.iter().map(|(&e, &g)| (e, g)));
    for (b, breakable) in scene.breakables.iter().enumerate() {
        let Some((transform, _, _)) = scene.placement(breakable.placement) else {
            continue;
        };
        for (k, &m) in breakable.phases.iter().enumerate() {
            if let Some(instances) = shared.get_mut(m as usize) {
                instances
                    .entry(None)
                    .or_default()
                    .push((transform.matrix(), Some((b, k + 1))));
            }
        }
    }
    // How many of `instances` the unbroken level shows.
    let unbroken = |instances: &[(Mat4, Tag)]| {
        let later = |tag: &Tag| tag.is_some_and(|(_, phase)| phase > 0);
        instances.iter().filter(|(_, tag)| !later(tag)).count()
    };
    let mut batches = Vec::new();
    let mut layered = Vec::new();
    let mut water = Vec::new();
    let mut batch_tags: Vec<Vec<Tag>> = Vec::new();
    let mut layered_tags: Vec<Vec<Tag>> = Vec::new();
    let mut water_tags: Vec<Vec<Tag>> = Vec::new();
    let mut refraction = Vec::new();
    let mut refraction_tags: Vec<Vec<Tag>> = Vec::new();
    for ((model, shared), lit) in scene.models.iter().zip(&shared).zip(&lit) {
        ss2_platform::system_ui::answer_input();
        if shared.is_empty() && lit.is_empty() {
            continue;
        }
        // T04-024b: the parts of the model's levels of detail, the finest level first; a coarser level is drawn in place of
        // the finest where the model's switch distances say so (the renderer chooses, per placement and frame).
        let levels = std::iter::once((0usize, model.parts.as_slice())).chain(
            model
                .lods
                .coarser
                .iter()
                .enumerate()
                .map(|(k, parts)| (k + 1, parts.as_slice())),
        );
        let distances = model.lods.distances();
        let cull = model.mesh_cull();
        for (level, p, part) in levels.flat_map(|(level, parts)| {
            parts
                .iter()
                .enumerate()
                .map(move |(p, part)| (level, p, part))
        }) {
            // The part's index in the material lists of the placements (T04-077): the finest level's parts first, then
            // each coarser level's (T04-158), so a placement's own values reach every level of detail alike.
            let list_part = model.list_index(level, p);
            // What this part is drawn with: one group per material list of the placements without a lightmap, one per
            // lightmapped placement (RFC 0013 amendment 2), each with the part's material for that list (T04-077).
            let mut groups: Vec<(u32, Vec<Placed>, Option<TextureHandle>)> = shared
                .iter()
                .map(|(set, placed)| {
                    (
                        scene.part_material(*set, list_part, part.material),
                        placed.clone(),
                        None,
                    )
                })
                .collect();
            groups.extend(lit.iter().map(|&(matrix, lightmap, tag, set)| {
                let material = scene.part_material(set, list_part, part.material);
                (
                    material,
                    vec![(matrix, tag)],
                    part_lightmap(
                        Some(lightmap),
                        part.mesh.lightmap_uvs.is_some(),
                        &scene.materials[material as usize],
                    ),
                )
            }));
            // The part's meshes, made once for every group that needs one: plain, with the mask coordinates.
            let mut plain: Option<MeshHandle> = None;
            let mut masked: Option<MeshHandle> = None;
            let mut shaded: Option<MeshHandle> = None;
            // Water is drawn without the lightmap: its placements go in one batch per material.
            let mut water_groups: std::collections::BTreeMap<u32, Vec<Placed>> =
                std::collections::BTreeMap::new();
            for (material_id, placed, lightmap) in groups {
                let material = &scene.materials[material_id as usize];
                let count = unbroken(&placed);
                // T04-065: a layered ground goes to its own pass, with its mask coordinates.
                if let (Some(look), Some(mask_uvs)) = (&material.layered, &part.mask_uvs) {
                    let mesh = match masked {
                        Some(m) => m,
                        None => {
                            let m = renderer
                                .create_layered_mesh(&part.mesh, mask_uvs)
                                .map_err(|e| e.to_string())?;
                            if let Some(cull) = &cull {
                                renderer
                                    .set_mesh_cull(m, cull.clone())
                                    .map_err(|e| e.to_string())?;
                            }
                            report.meshes += 1;
                            report.layered += 1;
                            *masked.insert(m)
                        }
                    };
                    report.instances += count;
                    layered.push(layered_batch(
                        mesh,
                        look,
                        &textures,
                        placed.iter().map(|s| s.0).collect(),
                        lightmap,
                    ));
                    layered_tags.push(placed.iter().map(|s| s.1).collect());
                    // T04-133: the configs after the ground's (the `1_x` caves' rock and stones, blended over it) are
                    // a surface of their own.
                    let Some(over) = passes_alone(material) else {
                        continue;
                    };
                    let uvs = model_part_uvs(&over, part);
                    let mesh = match shaded {
                        Some(m) => m,
                        None => {
                            let m = renderer
                                .create_shade_mesh(&part.mesh, mask_uvs, part.third_uvs.as_deref())
                                .map_err(|e| e.to_string())?;
                            report.meshes += 1;
                            *shaded.insert(m)
                        }
                    };
                    batch_tags.push(placed.iter().map(|s| s.1).collect());
                    batches.push(WorldBatch {
                        mesh,
                        texture: None,
                        tint: [1.0; 4],
                        alpha_cutoff: None,
                        instances: placed.iter().map(|s| s.0).collect(),
                        lightmap,
                        shade: None,
                        passes: pass_looks(&over, uvs, |t| textures.get(t as usize).copied()),
                    });
                    continue;
                }
                // T04-066: a water surface goes to its own pass, after the opaque world; T04-078: glass to its own,
                // over a copy of the opaque world. Neither is drawn with the lightmap.
                if material.water.is_some() || material.refraction.is_some() {
                    water_groups.entry(material_id).or_default().extend(placed);
                    continue;
                }
                // T04-072: a shade texture on another UV map is read on the part's second coordinates.
                let second = model_part_uvs(material, part);
                let mesh = match (second.second, &part.mask_uvs) {
                    (true, Some(uvs)) => match shaded {
                        Some(m) => m,
                        None => {
                            // T04-086: with the third coordinates when the part has them (any material of its groups
                            // may read them).
                            let m = renderer
                                .create_shade_mesh(&part.mesh, uvs, part.third_uvs.as_deref())
                                .map_err(|e| e.to_string())?;
                            report.meshes += 1;
                            *shaded.insert(m)
                        }
                    },
                    _ => match plain {
                        Some(m) => m,
                        None => {
                            let m = renderer
                                .create_mesh(&part.mesh)
                                .map_err(|e| e.to_string())?;
                            report.meshes += 1;
                            *plain.insert(m)
                        }
                    },
                };
                if level == 0 {
                    report.instances += count;
                }
                batches.push(WorldBatch {
                    mesh,
                    texture: material.base_texture.map(|t| textures[t as usize]),
                    tint: material.base_color,
                    alpha_cutoff: alpha_cutoff(material),
                    instances: placed.iter().map(|s| s.0).collect(),
                    lightmap,
                    shade: shade_look(material, second, |t| textures.get(t as usize).copied()),
                    passes: pass_looks(material, second, |t| textures.get(t as usize).copied()),
                });
                batch_tags.push(placed.iter().map(|s| s.1).collect());
            }
            // The level's meshes are drawn only at the distances of their level, and only within the model's cull
            // distance (T04-024c).
            for mesh in [plain, shaded].into_iter().flatten() {
                if let Some(distances) = &distances {
                    let lod =
                        MeshLod::new(distances.clone(), level as u8).map_err(|e| e.to_string())?;
                    renderer
                        .set_mesh_lod(mesh, lod)
                        .map_err(|e| e.to_string())?;
                }
                if let Some(cull) = &cull {
                    renderer
                        .set_mesh_cull(mesh, cull.clone())
                        .map_err(|e| e.to_string())?;
                }
                renderer
                    .set_mesh_fade_distance(mesh, model.fade_distance)
                    .map_err(|e| e.to_string())?;
            }
            for (material_id, all) in water_groups {
                let material = &scene.materials[material_id as usize];
                let mesh = match masked {
                    Some(m) => m,
                    None => {
                        let mask_uvs = part
                            .mask_uvs
                            .clone()
                            .unwrap_or_else(|| vec![[0.0; 2]; part.mesh.vertices.len()]);
                        let m = renderer
                            .create_layered_mesh(&part.mesh, &mask_uvs)
                            .map_err(|e| e.to_string())?;
                        report.meshes += 1;
                        if let Some(cull) = &cull {
                            renderer
                                .set_mesh_cull(m, cull.clone())
                                .map_err(|e| e.to_string())?;
                        }
                        *masked.insert(m)
                    }
                };
                if material.water.is_none() {
                    report.instances += unbroken(&all);
                }
                if let Some(look) = &material.refraction {
                    refraction_tags.push(all.iter().map(|s| s.1).collect());
                    refraction.push(RefractionBatch {
                        mesh,
                        bounds: part
                            .mesh
                            .bounds()
                            .unwrap_or_else(|| Aabb::new(Default::default(), Default::default())),
                        look: refraction_look(look, part.mask_uvs.is_some(), &textures),
                        instances: all.iter().map(|s| s.0).collect(),
                    });
                }
                // A river's refraction is drawn under its surface.
                let Some(look) = &material.water else {
                    continue;
                };
                report.water += 1;
                report.instances += unbroken(&all);
                water_tags.push(all.iter().map(|s| s.1).collect());
                water.push(water_batch(
                    mesh,
                    look,
                    part.mask_uvs.is_some(),
                    &textures,
                    all.iter().map(|s| s.0).collect(),
                ));
            }
        }
    }
    // T04-088: the water of the placements a mover carries follows them (in the list after the level's own).
    let (carried_water, carried_water_numbers) =
        crate::mover_render::build_water(renderer, scene, &textures, water.len())?;
    water_tags.extend(carried_water.iter().map(|_| vec![None]));
    report.water += carried_water.len();
    water.extend(carried_water);
    // T04-154: so does their layered ground.
    let (carried_layered, carried_layered_numbers) =
        crate::mover_render::build_layered(renderer, scene, &textures, layered.len())?;
    layered_tags.extend(carried_layered.iter().map(|_| vec![None]));
    report.layered += carried_layered.len();
    layered.extend(carried_layered);
    let mut scenery = SceneryDraws::new(
        scene,
        (&mut batches, &batch_tags),
        (&mut layered, &layered_tags),
        (&mut water, &water_tags),
        (&mut refraction, &refraction_tags),
    );
    // T09-906: what broken trees turn into shakes and sways.
    scenery.sway = crate::scenery_sway::Sway::new(renderer, scene, &textures);
    let attachments = prepare_attachments(renderer, scene, &textures, &mut report)?;
    let mut all = batches.clone();
    push_attachments(scene, &attachments, &BTreeSet::new(), 0.0, &mut all);
    renderer.set_world(all).map_err(|e| e.to_string())?;
    let mut base_skinned = upload_skinned(renderer, scene, &textures, &mut report)?;
    // T07-059: the placements a mover carries ride in the same pool, right after the level's own animated ones.
    let movers = crate::mover_render::build(
        renderer,
        scene,
        &textures,
        &mut base_skinned,
        (&carried_water_numbers, &carried_layered_numbers),
    )?;
    report.mover_parts = scene.movable.len();
    renderer
        .set_skinned(base_skinned.clone())
        .map_err(|e| e.to_string())?;
    // The sky's faces are textures of the scene like any other (stand-ins included).
    let sky = scene.sky.map(|sky| SkyBatch {
        faces: sky.faces.map(|f| f.map(|t| textures[t as usize])),
        tint: sky.tint,
        rotation: sky.rotation,
        size: sky.size,
        viewer_height: sky.viewer_height,
        wall_depth: sky.wall_depth,
        wall_v: sky.wall_v,
    });
    report.sky = sky.is_some();
    renderer.set_sky(sky).map_err(|e| e.to_string())?;
    // T04-089: the lens flares and lamp glows.
    let flares: Vec<_> = scene
        .flares
        .iter()
        .map(|f| f.map(|&t| textures[t as usize]))
        .collect();
    renderer.set_flares(&flares).map_err(|e| e.to_string())?;
    renderer.set_layered(layered).map_err(|e| e.to_string())?;
    renderer.set_water(water).map_err(|e| e.to_string())?;
    renderer
        .set_refraction(refraction)
        .map_err(|e| e.to_string())?;
    report.crumbs = upload_crumbs(renderer, scene, &textures)?;
    tracing::info!(
        native_block_compression = renderer.native_block_compression(),
        "world textures: {}",
        renderer.texture_memory().summary()
    );
    Ok(WorldUpload {
        flares_shown: flares.clone(),
        flares,
        report,
        static_batches: batches,
        sent: None,
        changed: None,
        attachments,
        base_skinned,
        movers,
        scenery,
    })
}

/// Hand the scene's ground crumbs to the renderer (RFC 0013 amendment 14, T04-064): each field's crumbs, already
/// sorted by tile and model, become runs of instances; a model's parts are uploaded once for all fields. Returns how
/// many crumbs there are.
fn upload_crumbs(
    renderer: &mut Renderer,
    scene: &LevelScene,
    textures: &[TextureHandle],
) -> Result<usize, String> {
    let mut parts: Vec<Option<Vec<CrumbPart>>> = vec![None; scene.models.len()];
    let mut fields = Vec::with_capacity(scene.crumbs.len());
    let mut total = 0;
    for field in &scene.crumbs {
        // The field's own model list: scene model -> index in it.
        let mut local: Vec<u32> = Vec::new();
        let mut models: Vec<Vec<CrumbPart>> = Vec::new();
        let mut tiles: Vec<CrumbTile> = (0..field.tiles.len())
            .map(|t| CrumbTile {
                bounds: field.tiles[t],
                runs: Vec::new(),
            })
            .collect();
        let mut instances = Vec::with_capacity(field.crumbs.len());
        for (i, c) in (0u32..).zip(&field.crumbs) {
            let m = c.model as usize;
            if parts[m].is_none() {
                let mut built = Vec::with_capacity(scene.models[m].parts.len());
                for part in &scene.models[m].parts {
                    let material = &scene.materials[part.material as usize];
                    built.push(CrumbPart {
                        mesh: renderer
                            .create_mesh(&part.mesh)
                            .map_err(|e| e.to_string())?,
                        texture: material.base_texture.map(|t| textures[t as usize]),
                        tint: material.base_color,
                        alpha_cutoff: alpha_cutoff(material),
                        full_bright: material.shade.as_ref().is_some_and(|s| s.full_bright),
                    });
                }
                parts[m] = Some(built);
            }
            let model = match local.iter().position(|x| *x == c.model) {
                Some(k) => k as u32,
                None => {
                    local.push(c.model);
                    models.push(parts[m].clone().unwrap_or_default());
                    (local.len() - 1) as u32
                }
            };
            let runs = &mut tiles[c.tile as usize].runs;
            match runs.last_mut() {
                Some(r) if r.model == model && r.instances.end == i => r.instances.end = i + 1,
                _ => runs.push(CrumbRun {
                    model,
                    instances: i..i + 1,
                }),
            }
            instances.push(CrumbInstance {
                transform: c.matrix(),
                colour: c.colour,
            });
        }
        total += instances.len();
        fields.push(CrumbField {
            vis_box: field.vis_box,
            max_distance: field.max_distance,
            fade_length: field.fade_length,
            light: field.light.map(|l| CrumbLighting {
                colour: l.colour,
                ambient: l.ambient,
                direction: l.direction,
            }),
            models,
            tiles,
            instances,
        });
    }
    renderer.set_crumbs(fields).map_err(|e| e.to_string())?;
    Ok(total)
}

/// Create the GPU meshes for every animated model's attachments (once per model, T04-046: placements of the same
/// model share the same slots), then one [`AttachmentDraw`] per placement's visible, filled attachment.
fn prepare_attachments(
    renderer: &mut Renderer,
    scene: &LevelScene,
    textures: &[TextureHandle],
    report: &mut UploadReport,
) -> Result<Vec<AttachmentDraw>, String> {
    // One entry per skinned model, one per attachment slot, the held model's parts (empty: no model, or it is
    // hidden and never drawn).
    let mut templates: Vec<Vec<Vec<AttachmentPart>>> =
        Vec::with_capacity(scene.skinned_models.len());
    for model in &scene.skinned_models {
        report.attachments += model.attachments.len();
        let mut per_attachment = Vec::with_capacity(model.attachments.len());
        for attachment in &model.attachments {
            let mut parts = Vec::new();
            if !attachment.hidden
                && let Some(held) = &attachment.model
            {
                for part in &held.parts {
                    let material = &scene.materials[part.material as usize];
                    let (mesh, second) =
                        create_part_mesh(renderer, part, material).map_err(|e| e.to_string())?;
                    report.meshes += 1;
                    parts.push(AttachmentPart {
                        mesh,
                        texture: material.base_texture.map(|t| textures[t as usize]),
                        tint: material.base_color,
                        alpha_cutoff: alpha_cutoff(material),
                        shade: shade_look(material, second, |t| textures.get(t as usize).copied()),
                        passes: pass_looks(material, second, |t| textures.get(t as usize).copied()),
                    });
                }
            }
            per_attachment.push(parts);
        }
        templates.push(per_attachment);
    }
    let mut draws = Vec::new();
    for (i, inst) in scene.skinned_instances.iter().enumerate() {
        let m = inst.model as usize;
        for (a, attachment) in scene.skinned_models[m].attachments.iter().enumerate() {
            let parts = &templates[m][a];
            if parts.is_empty() {
                continue; // hidden, an empty slot, or its model could not be uploaded
            }
            report.attachments_drawn += parts.len();
            draws.push(AttachmentDraw {
                skinned_instance: i,
                bone: attachment.bone,
                offset: attachment.local_matrix(),
                parts: parts.clone(),
            });
        }
    }
    Ok(draws)
}

/// Add one batch per attached model part to `batches`, each at its place at `time` seconds
/// ([`ss2_render_api::skinning::attachment_transform`] on the placement's own palette). Model meshes are not recreated,
/// only the matrices. Returns how many attachment parts were posed.
fn push_attachments(
    scene: &LevelScene,
    attachments: &[AttachmentDraw],
    hidden: &BTreeSet<usize>,
    time: f32,
    batches: &mut Vec<WorldBatch>,
) -> usize {
    let mut posed = 0;
    // The attachments of one placement follow each other, and hang on one pose.
    let mut last: Option<(usize, Vec<Mat4>)> = None;
    // What hangs on a placement that is broken (T09-163) goes with it.
    for a in attachments
        .iter()
        .filter(|a| !hidden.contains(&a.skinned_instance))
    {
        let inst = &scene.skinned_instances[a.skinned_instance];
        let palette = match &last {
            Some((instance, palette)) if *instance == a.skinned_instance => palette,
            _ => {
                let model = &scene.skinned_models[inst.model as usize];
                let palette = model.palette_of(&inst.animation, time);
                &last.insert((a.skinned_instance, palette)).1
            }
        };
        let Some(world) = attachment_transform(inst.transform.matrix(), palette, a.bone, a.offset)
        else {
            continue;
        };
        for part in &a.parts {
            batches.push(WorldBatch {
                mesh: part.mesh,
                texture: part.texture,
                tint: part.tint,
                alpha_cutoff: part.alpha_cutoff,
                instances: vec![world],
                lightmap: None,
                shade: part.shade.clone(),
                passes: part.passes.clone(),
            });
            posed += 1;
        }
    }
    posed
}

/// Make the renderer's world draw list the level's static batches, those of the `items` that lie still (T09-061,
/// `crate::item_render::rebuild`), what `moves` this frame, and every attachment of `scene`'s animated placements at
/// its place at `time` seconds; called every frame alongside [`pose_skinned`]. The static batches and the items stay in
/// the renderer as they are while they are the same ones (T03-104). Returns how many attachment parts were drawn.
///
/// # Errors
/// When the renderer refuses the batches (the scene was validated, so this means a GPU-side problem).
pub(crate) fn pose_attachments(
    renderer: &mut Renderer,
    scene: &LevelScene,
    upload: &mut WorldUpload,
    items: &Arc<[WorldBatch]>,
    mut moves: Vec<WorldBatch>,
    time: f32,
) -> Result<usize, String> {
    let posed = push_attachments(
        scene,
        &upload.attachments,
        &upload.scenery.hidden,
        time,
        &mut moves,
    );
    let level = upload.static_batches.len();
    let sent = upload.sent.take();
    let changed = upload.changed.take();
    let result = match sent.filter(|s| s.serial == renderer.world_serial()) {
        Some(_) if let Some(first) = changed => {
            let own = upload.static_batches[first..].iter().chain(items.iter());
            renderer.set_world_after(first, own.cloned().chain(moves).collect())
        }
        Some(s) if Arc::ptr_eq(&s.items, items) => {
            renderer.set_world_after(level + items.len(), moves)
        }
        Some(_) => renderer.set_world_after(level, items.iter().cloned().chain(moves).collect()),
        None => {
            let own = upload.static_batches.iter().chain(items.iter()).cloned();
            renderer.set_world(own.chain(moves).collect())
        }
    };
    result.map_err(|e| e.to_string())?;
    upload.sent = Some(SentWorld {
        serial: renderer.world_serial(),
        items: Arc::clone(items),
    });
    Ok(posed)
}

/// The box [`SkinnedDraw::bounds`] culls a model's draws with, in its own space (T04-048):
/// [`ss2_world::scene::SkinnedModelData::culling_bounds`], or a point at the origin for a model with no vertices
/// (nothing to draw, so nothing to wrongly cull either).
fn culling_bounds(model: &ss2_world::scene::SkinnedModelData) -> Aabb {
    model
        .culling_bounds()
        .unwrap_or_else(|| Aabb::new(Vec3::ZERO, Vec3::ZERO))
}

/// Build (and upload the meshes of) the level's own animated placements (RFC 0013 amendment 8): one skinned mesh
/// per part of each animated model, and one skinned draw per part of each placement, in placement order, then part
/// order (the order [`pose_skinned`] relies on), each posed by its own placement's player
/// ([`ss2_world::scene::SkinnedInstance::animation`]) at time 0 (RFC 0013 amendment 9, T04-048). A lit placement's
/// own lightmap goes on every one of its draws whose part has lightmap UVs, drawn full bright like a lightmapped
/// static batch (RFC 0013 amendment 10, T04-047); a part without them (its model has none at all) is drawn by the
/// flat light, as before. Returns the draws without putting them on the GPU: [`upload`] does that (T09-040: so a
/// caller can append more skinned draws — a level's puppets — to the same list before the one [`Renderer::set_skinned`]
/// call the renderer allows).
fn upload_skinned(
    renderer: &mut Renderer,
    scene: &LevelScene,
    textures: &[TextureHandle],
    report: &mut UploadReport,
) -> Result<Vec<SkinnedDraw>, String> {
    let placed: BTreeSet<u32> = scene.skinned_instances.iter().map(|i| i.model).collect();
    let mut meshes = Vec::with_capacity(scene.skinned_models.len());
    for (m, model) in (0..).zip(&scene.skinned_models) {
        // One that no placement here uses is somebody else's to draw (`mover_render`, `scenery_sway`).
        if !placed.contains(&m) {
            meshes.push(Vec::new());
            continue;
        }
        let handles = model
            .parts
            .iter()
            // T04-072: with the coordinates its shade textures on a second UV map are read at (the palms').
            .map(|p| create_skinned_part_mesh(renderer, p))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("animated model {}: {e}", model.name))?;
        for &mesh in &handles {
            renderer
                .set_skinned_mesh_fade_distance(mesh, model.fade_distance)
                .map_err(|e| e.to_string())?;
        }
        meshes.push(handles);
    }
    let bounds: Vec<Aabb> = scene.skinned_models.iter().map(culling_bounds).collect();
    let mut draws = Vec::new();
    for inst in &scene.skinned_instances {
        let m = inst.model as usize;
        let model = &scene.skinned_models[m];
        let palette: Arc<[Mat4]> = model.palette_of(&inst.animation, 0.0).into();
        let lightmap = inst.lightmap.map(|t| textures[t as usize]);
        for (p, (part, mesh)) in model.parts.iter().zip(&meshes[m]).enumerate() {
            // T04-077: with the materials this placement's own values make.
            let material =
                &scene.materials[scene.part_material(inst.materials, p, part.material) as usize];
            let lightmap = part_lightmap(lightmap, part.mesh.lightmap_uvs.is_some(), material);
            draws.push(SkinnedDraw {
                mesh: *mesh,
                texture: material.base_texture.map(|t| textures[t as usize]),
                tint: material.base_color,
                alpha_cutoff: alpha_cutoff(material),
                transform: inst.transform.matrix(),
                palette: palette.clone(),
                bounds: bounds[m],
                lightmap,
                shade: shade_look(material, skinned_part_uvs(part), |t| {
                    textures.get(t as usize).copied()
                }),
                passes: pass_looks(material, skinned_part_uvs(part), |t| {
                    textures.get(t as usize).copied()
                }),
                refraction: skinned_refraction(material, part.mask_uvs.is_some(), textures),
            });
        }
    }
    report.skinned_instances = scene.skinned_instances.len();
    report.skinned_draws = draws.len();
    Ok(draws)
}

/// The animation time a pose is sampled at (T09-281): `time` seconds into `player`'s animation, as
/// [`SkinnedModelData::palette_of`] wraps it (a loop) or clamps it (played once), so that two moments with the same
/// result have the same bits. `0.0` for an animation that does not exist (the rest pose).
fn sample_time(model: &SkinnedModelData, player: &AnimationPlayer, time: f32) -> f32 {
    let Some(anim) = model.animations.get(player.animation as usize) else {
        return 0.0;
    };
    let elapsed = time - player.start;
    match player.mode {
        PlayMode::Loop if elapsed.is_finite() && anim.duration > 0.0 => {
            elapsed.rem_euclid(anim.duration)
        }
        PlayMode::Once if elapsed.is_finite() => elapsed.clamp(0.0, anim.duration.max(0.0)),
        _ => 0.0,
    }
}

/// What a placement's palette was made from: its model, its animation and the time into it ([`sample_time`]).
/// The palette is a function of nothing else.
type PoseKey = (u32, u32, u32);

/// A moment of one of a model's animations: the animation (and whether it loops) and the time into it ([`sample_time`], as bits).
/// [`SkinnedModelData::palette_of`] gives one palette for all that is the same moment.
pub(crate) type Moment = (u32, u32);

/// The moment `player` shows of `model` at `time` seconds.
pub(crate) fn moment_of(model: &SkinnedModelData, player: &AnimationPlayer, time: f32) -> Moment {
    // A loop goes from its last key to its first and a clip played once holds its last: one time is two poses (T09-881).
    let loops = if player.mode == PlayMode::Loop {
        LOOPING_MOMENT
    } else {
        0
    };
    (
        player.animation | loops,
        sample_time(model, player, time).to_bits(),
    )
}

/// The bit of a [`Moment`]'s animation that says the clip loops (animation numbers never come near it).
const LOOPING_MOMENT: u32 = 1 << 31;

/// What [`pose_skinned_memo`] has put into the renderer's palettes, so that a placement whose pose has not changed
/// since (one held at its first frame, one whose animation has ended) is not computed and sent again (T09-281).
///
/// It is only right while the palettes are the ones it wrote: [`Self::clear`] after the renderer's skinned pool is
/// replaced (`Renderer::set_skinned` makes every palette new), and [`Self::forget`] for a placement something
/// else posed (a script's clip, `crate::script_anim`).
#[derive(Debug, Default)]
pub(crate) struct PoseMemo {
    /// By the placement's first draw: the pose last written to it.
    written: Vec<Option<PoseKey>>,
    /// The palettes made in this frame, by their key: placements of one model in the same pose share one.
    frame: BTreeMap<PoseKey, Arc<[Mat4]>>,
}

impl PoseMemo {
    /// Forget everything written: the next pose sends every palette.
    pub(crate) fn clear(&mut self) {
        self.written.clear();
    }

    /// Forget what was written to the placement whose first draw is `first`: something else changed its palette.
    pub(crate) fn forget(&mut self, first: usize) {
        if let Some(slot) = self.written.get_mut(first) {
            *slot = None;
        }
    }
}

/// Pose every animated placement `time` seconds into its own player ([`ss2_world::scene::SkinnedInstance::animation`],
/// RFC 0013 amendment 9, T04-048): each placement's palette is computed from its own player and given to its draws
/// with `Renderer::set_bone_palette`, so two placements of the same model started at different times (or one held
/// at its first frame, [`ss2_world::scene::AnimationPlayer::held`]) show different moments — unlike before T04-048,
/// when every placement of a model shared the model's one default-animation clock. Returns how many draws were
/// posed; none if the renderer's skinned draws are not (at least) the ones [`upload`] made for `scene`.
///
/// Every palette is made and sent anew; the app keeps a [`PoseMemo`] and calls [`pose_skinned_memo`].
///
/// # Errors
/// When the renderer refuses a palette (the scene was validated, so this means a GPU-side mismatch).
pub(crate) fn pose_skinned(
    renderer: &mut Renderer,
    scene: &LevelScene,
    time: f32,
) -> Result<usize, String> {
    pose_skinned_memo(renderer, scene, time, &mut PoseMemo::default())
}

/// [`pose_skinned`], leaving out the placements whose pose is the one `memo` says is already in the renderer
/// (T09-281): the picture is the same, but a level's palettes (hundreds of placements, most of them out of
/// view, many of them held or in the same pose of one model) are not made and sent in every frame: placements of
/// one model in one pose share a palette, and a placement that is not drawn in the frame gets its palette to the
/// GPU only when it is (`Renderer::set_bone_palette_shared`). The count returned is the same too: the draws of the
/// placements left out count as posed.
///
/// # Errors
/// When the renderer refuses a palette.
pub(crate) fn pose_skinned_memo(
    renderer: &mut Renderer,
    scene: &LevelScene,
    time: f32,
    memo: &mut PoseMemo,
) -> Result<usize, String> {
    let expected: usize = scene
        .skinned_instances
        .iter()
        .map(|i| scene.skinned_models[i.model as usize].parts.len())
        .sum();
    // `<`, not `!=`: T09-040 may have appended more skinned draws after this scene's own (a
    // level's puppets, in the same one-pool `Renderer::set_skinned`), which this function never
    // touches — it only poses indices `0..expected`, this scene's own, exactly as before.
    if expected == 0 || renderer.skinned_count() < expected {
        return Ok(0);
    }
    if memo.written.len() != expected {
        memo.written.clear();
        memo.written.resize(expected, None);
    }
    memo.frame.clear();
    let mut draw = 0;
    for inst in &scene.skinned_instances {
        let model = &scene.skinned_models[inst.model as usize];
        let parts = model.parts.len();
        if parts == 0 {
            continue;
        }
        let (animation, at) = moment_of(model, &inst.animation, time);
        let key = (inst.model, animation, at);
        if memo.written[draw] != Some(key) {
            let palette = memo
                .frame
                .entry(key)
                .or_insert_with(|| model.palette_of(&inst.animation, time).into());
            for part in 0..parts {
                renderer
                    .set_bone_palette_shared(draw + part, palette)
                    .map_err(|e| e.to_string())?;
            }
            memo.written[draw] = Some(key);
        }
        draw += parts;
    }
    Ok(draw)
}

/// The longest a level shot runs the level's effects before it is taken (T04-069), in seconds.
const SHOT_SETTLE_MAX: f32 = 30.0;

/// The turn of a camera that looks along the unit vector `forward`: a heading, then a pitch, and no roll, so the
/// horizon stays level as it does in play (`--look`, T04-069).
fn look_rotation(forward: Vec3) -> Quat {
    let heading = (-forward.x).atan2(-forward.z);
    let pitch = forward.y.clamp(-1.0, 1.0).asin();
    Quat::from_rotation_y(heading) * Quat::from_rotation_x(pitch)
}

/// The camera at the level's start: at eye height above the start point, facing its heading.
pub(crate) fn start_camera(scene: &LevelScene) -> Camera {
    let start = scene.start();
    Camera {
        position: start.position + Vec3::Y * WalkConfig::PROVISIONAL.eye_height,
        rotation: Quat::from_rotation_y(start.yaw),
        ..Camera::default()
    }
}

/// The HUD of a level screenshot (`--hud`): the values of `shot`, the ammunition icon of its weapon, a hit and the
/// lines the level's scripts queued, aged `shot.age` seconds, laid out for `size`.
fn shot_hud(
    renderer: &mut Renderer,
    game: &GameData,
    gameplay: &mut ss2_game::entities::GameplayWorld,
    size: (u32, u32),
    shot: crate::cli::HudShot,
    level_id: &str,
    camera: &Camera,
) -> (ss2_render::UiFrame, ss2_ui::DrawList) {
    use ss2_ui::hud::{
        AmmoShown, CounterShown, CrosshairShown, HudState, TimerShown, VehicleAmmoShown,
        VehicleShown,
    };
    let weapon = shot.weapon.unwrap_or(crate::viewmodel::DEFAULT_WEAPON);
    let crosshair = crate::crosshair::CrosshairChoice::from_imported(
        &crate::controls::import_profile(game.vfs()),
    );
    let kind_of = |weapon| {
        ss2_game::weapon_data::WeaponDataCache::new(false)
            .get(game.vfs(), weapon)
            .and_then(|d| d.ammo_kind)
    };
    let kind = kind_of(weapon);
    let left = crate::hud_view::left_ammo_kind(kind, shot.left_weapon.and_then(kind_of));
    let state = HudState {
        health: shot.health.unwrap_or(100.0),
        armor: shot.armor.unwrap_or(0.0),
        max_health: ss2_game::player::MAX_HEALTH,
        max_armor: ss2_game::player::MAX_ARMOR,
        ammo: kind.map(|kind| AmmoShown {
            icon: crate::hud_view::ammo_icon(kind),
            count: Some(shot.ammo.unwrap_or(40)),
        }),
        left_ammo: left.map(|kind| AmmoShown {
            icon: crate::hud_view::ammo_icon(kind),
            count: Some(25),
        }),
        grenades: shot.grenades,
        lives: shot.lives,
        freezing: shot.freezing.unwrap_or(0.0),
        air: shot.air,
        timer: shot.timer.map(|(left, total)| TimerShown { left, total }),
        counter: shot
            .counter
            .map(|(count, target)| CounterShown { count, target }),
        score: Some(shot.score.unwrap_or(0)),
        // T10-040: the crosshair of the player's own options.
        crosshair: crosshair.show.then_some(CrosshairShown {
            index: crosshair.index,
            size: crosshair.size_share(),
            color: crosshair.color,
        }),
        // T09-246: `--ride-ammo N` sits the player in the helicopter.
        vehicle: shot.ride_ammo.map(|_| VehicleShown {
            health: 80.0,
            max_health: 100.0,
            icon: 5,
        }),
        vehicle_ammo: shot.ride_ammo.map(|count| VehicleAmmoShown {
            count,
            icon: Some(0),
        }),
        ..HudState::default()
    };
    let mut hud = crate::hud_view::HudView::new();
    // A diagnostic: `SS2_SHOT_UI_SCALE=0.7` draws the HUD at that size too (T10-080).
    if let Some(scale) = std::env::var("SS2_SHOT_UI_SCALE")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
    {
        hud.set_user_scale(scale);
    }
    for line in gameplay.take_script_messages() {
        hud.say(
            crate::hud_view::talker_of(line.speaker),
            &line.text,
            line.stay,
        );
    }
    if let Some(zoom) = shot.sniper_scope {
        // T09-015m: sample readouts, to see the scope's layout.
        hud.set_scope(Some(ss2_ui::hud::ScopeShown {
            zoom,
            distance: Some(87.5),
            ready: true,
            aimed_color: None,
            wheel_angle: 0.6,
        }));
    }
    if let Some(age) = shot.glare {
        hud.set_glare(
            ss2_game::bomb_glare::SeriousBombGlare::read_or_retail(game.vfs()).color_at(age),
        );
    }
    if let Some([x, y, z, amount]) = shot.hit {
        hud.hit(amount, Some([x, y, z]));
    }
    if shot.pickup {
        hud.show_pickup("Shells", 12);
    }
    if let Some(ratio) = shot.boss {
        // T10-039: Kwongo's element, his picture read from his own parameter file.
        hud.set_boss(
            Some(("Kwongo".to_string(), ratio)),
            Some("content/serioussam2/databases/puppets/bosses/kwongo.ep"),
            Some(game.vfs()),
        );
    }
    if shot.netricsa {
        let mut lines = crate::app::netricsa::objective_lines(gameplay, hud.strings());
        eprintln!(
            "--netricsa: the level has listed {} objectives",
            lines.len()
        );
        if lines.is_empty() {
            lines = crate::app::netricsa::sample_lines();
        }
        hud.open_netricsa(
            lines,
            crate::app::netricsa::sample_level(
                game.find(level_id).map_or(level_id, |l| l.name.as_str()),
                game.description_of(level_id),
            ),
        );
        // A moment into the page, so the ring is not at its start.
        hud.tick_netricsa(shot.age.unwrap_or(0.6));
        if shot.netricsa_description {
            hud.toggle_netricsa_left();
        }
        // Diagnostics (T10-204, T10-054): the button bar as fingers and as a pad in use have it.
        hud.set_netricsa_finger(std::env::var_os("SS2_SHOT_FINGER").is_some());
        if std::env::var_os("SS2_SHOT_PAD").is_some() {
            let keys = crate::controls::KeyMap::standard();
            hud.set_netricsa_pad(Some(crate::app::netricsa::pad_prompts(&keys)));
        }
    }
    // The first frame starts the first line; then the HUD runs for `age` seconds.
    // A diagnostic (T08-120): `SS2_SHOT_TEAM` draws what the players of a team see over the shot.
    let team = crate::coop_shot::TeamShot::from_env();
    if let Some(team) = &team {
        team.hud(&mut hud);
    }
    hud.update(0.0, &state);
    hud.update(shot.age.unwrap_or(0.6), &state);
    hud.build(Some(renderer), Some(game.vfs()), size, &state);
    let over = team.map_or_else(ss2_ui::DrawList::default, |team| {
        team.overlay(camera, size, hud.strings())
    });
    (hud.frame().clone(), over)
}

/// `--shoot` of a level screenshot (T09-145): a player's bullet from `eye` towards `at`, which the prop it
/// meets takes, as a shot of the game's would.
fn shoot_a_prop(
    scene: &LevelScene,
    gameplay: &mut ss2_game::entities::GameplayWorld,
    eye: Vec3,
    at: Vec3,
) {
    use ss2_physics::query::{QueryFilter, SpatialQuery};
    let Ok(mut physics) = ss2_world::collision::build_static(scene) else {
        return;
    };
    gameplay.place_colliders(&mut physics);
    let hit = ss2_physics::geometry::Ray::new(eye, at - eye)
        .and_then(|ray| physics.raycast(&ray, 1_000.0, &QueryFilter::default()));
    let Some(hit) = hit else {
        eprintln!("--shoot met nothing");
        return;
    };
    let direction = (at - eye).normalize_or_zero();
    for target in gameplay.damage_targets_mut() {
        if ss2_game::projectile::met(&*target, &hit) {
            target.receive_damage(ss2_game::projectile::DamageHit {
                impulse: None,
                amount: 40.0,
                damage_type: ss2_game::projectile::DamageType::Piercing,
                dealer: ss2_game::play::PLAYER_TARGET,
                direction,
                point: hit.point,
            });
        }
    }
    gameplay.sync_deaths();
    eprintln!("--shoot hit {:?} at {:.2}", hit.collider, hit.point);
}

/// The camera of a shot, from the level's start or where `--eye` and `--look` put it (a cutscene's own is not
/// counted).
fn shot_camera(scene: &LevelScene, size: (u32, u32), view: &crate::cli::LevelView) -> Camera {
    let mut camera = start_camera(scene);
    // The field of view the game's main view has at the shot's aspect (`player_view::main_view_fov_y`), so a shot
    // frames what the player sees.
    if let ss2_render_api::Projection::Perspective { fov_y, .. } = &mut camera.projection {
        *fov_y = ss2_game::player_view::main_view_fov_y(size.0 as f32 / size.1 as f32);
    }
    if let Some(eye) = view.eye {
        let eye = Vec3::from_array(eye);
        camera.position = eye;
        if let Some(look) = view.look {
            let forward = (Vec3::from_array(look) - eye).normalize_or_zero();
            if forward != Vec3::ZERO {
                camera.rotation = look_rotation(forward);
            }
        }
    }
    camera
}

/// `--level NAME --screenshot OUT`: load the level and render it offscreen from its start to a PNG.
///
/// # Errors
/// When the data, the level, the GPU or the file fails; the message says which.
pub(crate) fn take_level_screenshot(
    level: &str,
    out: &Path,
    size: (u32, u32),
    data: Option<&Path>,
    mods: Option<&[String]>,
    view: crate::cli::LevelView,
) -> Result<(), String> {
    let dir = data_dir(data)?;
    // T13-001b: only what `--mod` names; the saved choice and the install's own are not read.
    let choice = crate::mod_choice::ModChoiceInput {
        command_line: Some(mods.unwrap_or_default().to_vec()),
        saved: Vec::new(),
        notices: Vec::new(),
    };
    let game = GameData::open_with_mods(&dir, &choice)?;
    for notice in &game.mods().notices {
        eprintln!("ss2-app: {notice}");
    }
    let info = game.find(level).ok_or_else(|| {
        let names: Vec<&str> = game.levels().iter().map(|l| l.id.as_str()).collect();
        format!(
            "no level named '{level}'; the install has: {}",
            names.join(", ")
        )
    })?;
    let started = std::time::Instant::now();
    // T02-021: when each stage of the load began, to see where its time goes.
    let mut stages: Vec<(ss2_world::scene::LoadStage, u128)> = Vec::new();
    let (mut scene, wld_bytes) = game.load_scene(info, &mut |p| {
        if stages.last().is_none_or(|(s, _)| *s != p.stage) {
            stages.push((p.stage, started.elapsed().as_millis()));
        }
    })?;
    let loaded = started.elapsed();
    tracing::info!(level = %info.id, ?stages, "load stages began at (ms)");
    let mut renderer = Renderer::new_offscreen(size).map_err(|e| e.to_string())?;
    apply_anti_aliasing(&mut renderer, game.vfs(), None);
    let shot_quality = shot_quality(&renderer);
    if let Some(quality) = &shot_quality {
        apply_shot_quality(&mut renderer, quality, game.vfs());
    }
    let upload_started = std::time::Instant::now();
    // As the app does (T02-021): the texels go to the GPU and are dropped there.
    let textures = scene.take_textures();
    let mut uploaded = upload_with(&mut renderer, &scene, &textures)?;
    drop(textures);
    let upload_time = upload_started.elapsed();
    log_memory(&info.id, &scene, "scene memory once on the GPU");
    let scene = Arc::new(scene);
    let report = uploaded.report;
    // T09-040: spawn the level's gameplay entities (puppets among them, T09-001) and bind each
    // puppet's own model, the same as the interactive app's `enter_play`/`App::redraw`, so a
    // screenshot actually shows the level's enemies instead of only its static geometry.
    let mut gameplay = ss2_game::entities::GameplayWorld::new();
    let mut puppets_total = 0;
    let mut puppets_resolved = 0;
    let mut items_total = 0;
    let mut items_resolved = 0;
    let mut doors_total = 0;
    let mut doors_resolved = 0;
    // T04-013: the level's particle effects, stepped with the scripts (`--script`) so the effects the scripts start
    // (spawn effects among them) play from the moment they start.
    let mut particles: Option<crate::particles_view::LevelParticles> = None;
    let mut particles_ran = 0.0;
    // T05-100: the puppets that cast a blob shadow in the shot.
    let mut shadow_casters = Vec::new();
    // T04-011: and how each is posed, for its shadow's outline.
    let mut shadow_poses = std::collections::BTreeMap::new();
    // T04-145: the vis box of each item that is in a group, for the glows.
    let mut item_groups = std::collections::BTreeMap::new();
    if !wld_bytes.is_empty() {
        match gameplay.spawn_level(&wld_bytes) {
            Ok(spawn_report) => {
                // T07-059: the placements the scene set apart for the movers follow them from here on; `--at`
                // lets the movers play first (a diagnostic), then they are moved to where they stand.
                gameplay.register_mover_parts(&scene);
                // T04-160: a wall that can break is drawn whole, not with the pieces it breaks into in the same place.
                ss2_game::play::register_destruction(&mut gameplay, game.vfs(), &scene);
                if view.at > 0.0 {
                    gameplay.play_all_movers(view.at);
                }
                // T09-106: `--script S` runs the level's scripts that long (the player stands at the
                // start), so the clips they start on static models and characters can be photographed.
                // T09-147: what the files say of the puppets, their size among it, as the
                // interactive app has it before it draws a level.
                gameplay.resolve_enemy_attacks(game.vfs(), &ss2_game::ai::AiProfile::default());
                if view.script > 0.0 {
                    gameplay.resolve_macro_files(game.vfs());
                    let feet = scene.start().position;
                    gameplay.sync_player(0, feet, true, 100.0);
                    let steps = (view.script * 60.0).round() as u32;
                    if !view.no_particles {
                        let mut made =
                            crate::particles_view::LevelParticles::load(&gameplay, game.vfs());
                        made.see_sky(&scene, &gameplay);
                        particles = Some(made);
                    }
                    let seen_from = view.eye.map_or(feet, Vec3::from_array);
                    if let (Some(eye), Some(at)) = (view.eye, view.shoot) {
                        shoot_a_prop(&scene, &mut gameplay, Vec3::from_array(eye), at.into());
                    }
                    for _ in 0..steps {
                        gameplay.think_triggers(1.0 / 60.0, feet);
                        gameplay.think_mechanisms(1.0 / 60.0);
                        if let Some(p) = particles.as_mut() {
                            p.update(&mut gameplay, 1.0 / 60.0, seen_from);
                        }
                    }
                    particles_ran = view.script;
                }
                let mut puppet_cache = crate::puppet_render::PuppetModelCache::new();
                let (mut draws, mut puppet_draws, puppet_report) = crate::puppet_render::rebuild(
                    &mut renderer,
                    game.vfs(),
                    &gameplay,
                    &mut puppet_cache,
                    uploaded.base_skinned.len(),
                    0.0,
                );
                // T07-055: the same per-door model resolution the interactive app runs, appended
                // right after the puppets into the one skinned pool (`door_render` module docs),
                // so a screenshot actually shows the level's doors too, not only its enemies and
                // items — and turns their collision on, matching `App::redraw`'s own order.
                // T04-145: and what stands in a vis group is judged as the app judges it.
                let mut vis_things = crate::vis_things::VisThings::new(scene.vis_things.clone());
                let (door_batches, _door_draws, door_report) = crate::door_render::rebuild(
                    &mut renderer,
                    game.vfs(),
                    &mut gameplay,
                    &mut crate::door_render::DoorModelCache::new(),
                    &mut draws,
                    &mut vis_things,
                );
                gameplay.set_door_collision(true);
                // A diagnostic (T09-906): `SS2_SHOT_BROKEN=1` draws all that breaks at its next phase, standing still, and
                // `SS2_SHOT_BROKEN=1,0.3` as it is that many seconds after it broke.
                let broken = std::env::var("SS2_SHOT_BROKEN").ok();
                let broken = broken.and_then(|v| {
                    let (phase, after) = v.split_once(',').unwrap_or((&v, ""));
                    Some((phase.parse::<usize>().ok()?, after.parse::<f32>().ok()))
                });
                if let Some((phase, after)) = broken {
                    let (now, near) = (view.script, view.eye.map(Vec3::from_array));
                    let near = near.unwrap_or(scene.start().position);
                    let phases = vec![phase; scene.breakables.len()];
                    let scenery = &mut uploaded.scenery;
                    scenery.sway.break_all(&phases, after.map(|a| now - a));
                    crate::scenery_render::show_phases(
                        &mut renderer,
                        &scene,
                        &mut uploaded,
                        Some(phases),
                        near,
                        now,
                    )?;
                    uploaded.scenery.sway.add(&scene, &mut draws);
                }
                // T09-902: the items whose model plays a clip are in the pool, from the first moment (`--at` seconds on).
                let mut item_cache = crate::item_render::ItemModelCache::new();
                let item_models: std::collections::BTreeSet<String> = gameplay
                    .alive_items()
                    .filter_map(|i| i.model_path.clone())
                    .collect();
                for model in &item_models {
                    item_cache.load(&mut renderer, game.vfs(), model);
                }
                item_cache.add_alive(&gameplay, &mut draws, 0.0);
                draws.send(&mut renderer).map_err(|e| e.to_string())?;
                uploaded
                    .scenery
                    .sway
                    .pose(&mut renderer, &scene, view.script)?;
                // The animation clock of a shot is the script time (0 without `--script`), the materials' too.
                let mut memo = PoseMemo::default();
                pose_skinned_memo(&mut renderer, &scene, view.script, &mut memo)?;
                renderer.set_animation_time(f64::from(view.script));
                crate::mover_render::pose(
                    &mut renderer,
                    &mut uploaded.movers,
                    &scene,
                    &gameplay,
                    view.script,
                )?;
                let mut script_draw = crate::script_anim::ScriptDraw::default();
                script_draw.anims.disabled = view.no_clips;
                script_draw.pose_static(
                    &mut renderer,
                    &scene,
                    &gameplay,
                    &uploaded.movers,
                    view.script,
                    &mut memo,
                )?;
                if view.script > 0.0 {
                    for id in gameplay.script_animated() {
                        let at = script_draw
                            .placement(id)
                            .map(|m| m.w_axis.truncate())
                            .or_else(|| {
                                gameplay
                                    .puppet(id)
                                    .map(|p| p.model_transform.w_axis.truncate())
                            });
                        let clips: Vec<String> = gameplay
                            .macro_animations(id)
                            .iter()
                            .map(|a| format!("{} {:?} {:?}", a.clip, a.mode, a.seconds))
                            .collect();
                        eprintln!("script clip: {id:?} at {at:?}: {clips:?}");
                    }
                    if let Some(p) = particles.as_mut() {
                        let seen_from = view.eye.map_or(scene.start().position, Vec3::from_array);
                        p.settle_static_clips(
                            &mut gameplay,
                            &scene,
                            &script_draw,
                            view.script,
                            seen_from,
                            game.vfs(),
                        );
                    }
                }
                crate::puppet_render::pose(
                    &mut renderer,
                    &mut puppet_draws,
                    &puppet_cache,
                    &gameplay,
                    &mut script_draw.anims,
                    view.script,
                )?;
                shadow_casters = puppet_draws.shadow_casters(&puppet_cache, &gameplay);
                shadow_poses.extend(shadow_casters.iter().filter_map(|c| {
                    let Some(crate::blob_shadow::Character::Puppet(id)) = c.character else {
                        return None;
                    };
                    Some((id, puppet_draws.pose_of(&puppet_cache, id, view.script)?))
                }));
                for (id, (_, bones)) in shadow_poses.iter().take(40) {
                    eprintln!("puppet with a shadow: {id} at {:.1}", bones[0]);
                }
                puppets_total = puppet_report.total;
                puppets_resolved = puppet_report.resolved;
                doors_total = door_report.total;
                doors_resolved = door_report.resolved;
                // T09-061: the same per-item model resolution the interactive app runs, so a
                // screenshot actually shows the level's item pickups too, not only its enemies.
                // T09-115: where they have come to rest a few seconds into the level.
                if let Ok(mut physics) = ss2_world::collision::build_static(&scene) {
                    gameplay.place_colliders(&mut physics);
                    gameplay.settle_items(&physics, 20.0);
                }
                // T09-154: the models a level stores itself for its props.
                item_cache.load_in_world(
                    &mut renderer,
                    game.vfs(),
                    &info.wld,
                    &gameplay.in_world_prop_models(),
                );
                let (item_batches, item_draws, item_report) = crate::item_render::rebuild(
                    &mut renderer,
                    game.vfs(),
                    &gameplay,
                    &mut item_cache,
                    &mut vis_things,
                );
                // As seen from the shot's camera (a cutscene's own is not asked: they all draw).
                let mut vis_drawn = Vec::new();
                if view.script == 0.0 || view.eye.is_some() {
                    renderer.vis_groups_drawn(&shot_camera(&scene, size, &view), &mut vis_drawn);
                }
                item_groups.clone_from(&item_draws.groups);
                item_cache.pose_alive(
                    &mut renderer,
                    &gameplay,
                    f64::from(view.at),
                    &item_draws.groups,
                    &vis_drawn,
                )?;
                let mut world_batches = uploaded.static_batches.clone();
                world_batches.extend(door_batches);
                world_batches.extend(item_batches);
                // T09-273: the turning items as they are `--at` seconds after they were made.
                item_cache.turning(&item_draws, 0.0, &mut Vec::new(), &[]);
                let mut glass = item_draws.glass.clone();
                world_batches.extend(item_cache.turning(
                    &item_draws,
                    f64::from(view.at),
                    &mut glass,
                    &vis_drawn,
                ));
                renderer
                    .set_moving_refraction(&glass)
                    .map_err(|e| e.to_string())?;
                renderer
                    .set_world(world_batches)
                    .map_err(|e| e.to_string())?;
                items_total = item_report.total;
                items_resolved = item_report.resolved;
                // T05-101: and the weapon pickups and the props that cast one.
                shadow_casters.extend(crate::item_render::shadow_casters(&gameplay, &item_cache));
                // T05-102: and the level's static models whose setting is the dynamic shadow.
                shadow_casters.extend(crate::blob_shadow::static_casters(&scene));
                tracing::info!(
                    entities = spawn_report.entities.len(),
                    puppets = puppets_total,
                    puppet_models = puppets_resolved,
                    items = items_total,
                    item_models = items_resolved,
                    doors = doors_total,
                    door_models = doors_resolved,
                    "gameplay entities spawned"
                );
            }
            Err(e) => tracing::warn!(error = %e, "gameplay entities not spawned"),
        }
    }
    let mut camera = shot_camera(&scene, size, &view);
    // T09-107: with `--script S`, a cutscene camera that plays at that moment is the view (the letterbox
    // and fade drawn over it) unless `--eye` places the camera.
    let mut overlay = None;
    if view.script > 0.0 && view.eye.is_none() {
        let near = match camera.projection {
            ss2_render_api::Projection::Perspective { near, .. } => near,
            ss2_render_api::Projection::Orthographic { .. } => 0.1,
        };
        let window = (size.0 as f32, size.1 as f32);
        if let Some(shot) = crate::cutscene_view::CutsceneView::default().frame(
            &gameplay,
            view.script,
            window,
            near,
        ) {
            camera = shot.camera;
            if let Some(canvas) = crate::window_canvas(size.0, size.1) {
                let mut list = ss2_ui::DrawList::default();
                shot.draw_into(&canvas, &mut list);
                overlay = Some(list);
            }
            eprintln!("cutscene camera {:?} is the view", shot.entity);
        }
    }
    // T04-013: without `--script` the level's effect entities run as seen from the shot's camera, T04-069: as long as
    // their particles take to reach their full count (at least two seconds, at most [`SHOT_SETTLE_MAX`]), so a shot
    // shows the level as the player finds it a few seconds in; `--no-particles` leaves them out to compare.
    if !view.no_particles {
        let particles = particles.get_or_insert_with(|| {
            let mut made = crate::particles_view::LevelParticles::load(&gameplay, game.vfs());
            made.see_sky(&scene, &gameplay);
            made
        });
        if let Some(quality) = &shot_quality {
            particles.set_density(quality.particle_density);
        }
        let started = std::time::Instant::now();
        let settle = particles.settle_time().clamp(2.0, SHOT_SETTLE_MAX);
        let steps = if particles_ran > 0.0 {
            0
        } else {
            (settle * 60.0).ceil() as u32
        };
        for _ in 0..steps {
            particles.update(&mut gameplay, 1.0 / 60.0, camera.position);
        }
        if steps > 0 {
            eprintln!(
                "particles: {:.3} ms a step",
                started.elapsed().as_secs_f64() * 1e3 / f64::from(steps)
            );
        }
        // T09-318: `--freezing` shows the breath too, a second after it began (the puff itself comes late).
        if let Some(cold) = view.hud.as_ref().and_then(|h| h.freezing) {
            for _ in 0..66 {
                let _ = particles.cold_breath(cold, &camera, 1.0 / 60.0, game.vfs());
                particles.update(&mut gameplay, 1.0 / 60.0, camera.position);
            }
        }
        // T05-100: the blob shadows under the puppets (`SS2_NO_SHADOWS` leaves them out to compare,
        // `SS2_BLOB_SHADOWS` gives the puppets the low setting's disc).
        let shadows_off = shot_quality
            .as_ref()
            .is_some_and(|q| q.shadows == ss2_render_api::quality::ShadowQuality::Off);
        if std::env::var_os("SS2_NO_SHADOWS").is_none()
            && !shadows_off
            && let Ok(physics) = ss2_world::collision::build_static(&scene)
        {
            let ground = crate::blob_shadow::ground_in(&physics);
            let aspect = size.0 as f32 / size.1 as f32;
            let pose = |who| match who {
                crate::blob_shadow::Character::Puppet(id) => shadow_poses.get(&id).cloned(),
                crate::blob_shadow::Character::Player(_) => None,
            };
            let outlines = std::env::var_os("SS2_BLOB_SHADOWS")
                .is_none()
                .then(|| {
                    crate::outline_shadow::style(
                        shot_quality
                            .as_ref()
                            .map_or(ss2_render_api::quality::ShadowQuality::Medium, |q| {
                                q.shadows
                            }),
                    )
                })
                .flatten()
                .map(|style| crate::blob_shadow::Outlines {
                    style,
                    world: &physics,
                    pose: &pose,
                });
            let runs = crate::blob_shadow::BlobShadows::default().runs(
                &mut renderer,
                &shadow_casters,
                (&ground, 0),
                &camera,
                aspect,
                outlines.as_ref(),
            );
            particles.set_shadows(runs);
        }
        particles.draw(&mut renderer, Some(game.vfs()), &camera, &item_groups);
        eprintln!("particles: {} live", particles.live_particles());
    }
    let fog = scene.fog_at(camera.position);
    renderer.set_fog(fog).map_err(|e| e.to_string())?;
    let mut blooms = scene.blooms_at(camera.position);
    if shot_quality.as_ref().is_some_and(|q| !q.bloom) {
        blooms.clear();
    }
    renderer.set_blooms(&blooms).map_err(|e| e.to_string())?;
    renderer.set_bloom_bias(bloom_bias(game.vfs()));
    // T04-107: the install's display gamma ramp (`SS2_GAMMA`, `SS2_BRIGHTNESS` and `SS2_CONTRAST` replace one value for a comparison).
    // A diagnostic: `SS2_SHOT_COLORBLIND=deuteranopia` corrects the picture as the option does (T10-010b).
    let mut vision = ss2_ui::accessibility::AccessibilitySettings::default();
    if let Ok(mode) = std::env::var("SS2_SHOT_COLORBLIND") {
        vision.set("colorblind", &mode).map_err(|e| e.to_string())?;
    }
    renderer.set_color_correction(ss2_ui::accessibility::correction(vision.colorblind));
    renderer.set_gamma_ramp(crate::display_ramp::with_env_override(
        crate::display_ramp::from_install(game.vfs()),
    ));
    // T04-158: `SS2_SHOT_FLICKER=<folder>` walks the camera through the level instead of taking the picture.
    if let Some(folder) = std::env::var_os("SS2_SHOT_FLICKER") {
        while renderer.prepare_pipelines() {}
        let mut rig = crate::flicker::Rig {
            renderer: &mut renderer,
            scene: &scene,
            gameplay: &mut gameplay,
            particles: particles.as_mut(),
            vfs: game.vfs(),
            item_groups: &item_groups,
            casters: &shadow_casters,
            poses: &shadow_poses,
            size,
        };
        return crate::flicker::run(&mut rig, &camera, Path::new(&folder), &info.id);
    }
    // T04-049: the player's view-model weapon, the same fixed default the interactive app starts a level with.
    let weapon = view
        .hud
        .and_then(|h| h.weapon)
        .unwrap_or(crate::viewmodel::DEFAULT_WEAPON);
    let mut right = crate::viewmodel::load_weapon_viewmodel(&mut renderer, game.vfs(), weapon);
    // T09-037: the Uzi and the Colt are held in both hands.
    let mut left = ss2_game::weapon_switch::is_doubled(weapon)
        .then(|| crate::viewmodel::load_left_viewmodel(&mut renderer, game.vfs(), weapon))
        .flatten();
    let two = left.is_some();
    // A diagnostic: `SS2_SHOT_FIRED=0.4` draws the weapon as it is that many seconds after a shot (T09-890).
    let fired = std::env::var("SS2_SHOT_FIRED").ok();
    let fired = fired.and_then(|v| v.parse::<f32>().ok());
    for upload in [&mut right, &mut left].into_iter().flatten() {
        upload.set_hands(two, None);
        if fired.is_some() {
            upload.note_fired(0.0, 0.0);
        }
        // T09-803: the plasma rifle shows the rounds of `--ammo`.
        if let Some(rounds) = view.hud.and_then(|h| h.ammo) {
            upload.set_rounds(rounds, 10.0);
        }
    }
    let vm = crate::viewmodel::pose_hands(
        right.as_ref(),
        left.as_ref(),
        fired.unwrap_or(0.0),
        &ss2_game::player_view::PlayerView::new(),
    );
    // No weapon in hand while a cutscene camera is the view.
    let mut vm = vm.filter(|_| overlay.is_none());
    // A diagnostic (T04-164): `SS2_SHOT_POWER_UPS=3,5` shows them as a player with these power-ups sees them.
    if let (Some(vm), Ok(numbers)) = (&mut vm, std::env::var("SS2_SHOT_POWER_UPS")) {
        let active = ss2_game::power_up_looks::numbered(&numbers);
        let looks = crate::power_up_look::PowerUpLooks::load(&mut renderer, game.vfs());
        looks.dress_draws(&looks.worn(&active), &mut vm.draws);
    }
    renderer.set_viewmodel(vm).map_err(|e| e.to_string())?;
    // T10-003: `--hud` draws the HUD over the shot, with the values the flags give and the level's own script
    // lines queued on it (none while a cutscene camera is the view).
    let hud_frame = match view.hud {
        Some(shot) if overlay.is_none() => Some(shot_hud(
            &mut renderer,
            &game,
            &mut gameplay,
            size,
            shot,
            &info.id,
            &camera,
        )),
        _ => None,
    };
    // As behind the game's loading screen.
    while renderer.prepare_pipelines() {}
    let image = match &hud_frame {
        Some((frame, over)) => renderer.render_world_with_frame_to_image(&camera, over, frame, SKY),
        None => renderer.render_world_to_image(&camera, overlay.as_ref(), SKY),
    }
    .map_err(|e| e.to_string())?;
    crate::screenshot::save_png(out, &image)?;
    // A diagnostic: `SS2_SHOT_TIMING=N` draws the same shot N more times and prints the mean and worst time of one
    // frame with its read-back (T04-064's before/after cost of a feature), and the time of each pass on the
    // GPU (its fastest tenth: a card that idles between frames keeps changing its clock).
    if let Some(n) = std::env::var("SS2_SHOT_TIMING")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|n| *n > 0)
    {
        let mut total = 0.0f64;
        let mut worst = 0.0f64;
        let mut passes: Vec<(String, Vec<f64>)> = Vec::new();
        let mut frames: Vec<f64> = Vec::new();
        renderer.set_gpu_timing(true);
        for _ in 0..n {
            let started = std::time::Instant::now();
            renderer
                .render_world_to_image(&camera, overlay.as_ref(), SKY)
                .map_err(|e| e.to_string())?;
            let ms = started.elapsed().as_secs_f64() * 1e3;
            total += ms;
            worst = worst.max(ms);
            for pass in renderer.gpu_pass_times().unwrap_or_default() {
                let Some(ms) = pass.ms else { continue };
                match passes.iter_mut().find(|(name, _)| *name == pass.name) {
                    Some((_, times)) => times.push(ms),
                    None => passes.push((pass.name.clone(), vec![ms])),
                }
            }
            frames.extend(renderer.gpu_frame_ms());
        }
        for (name, times) in &mut passes {
            times.sort_by(f64::total_cmp);
            eprintln!("gpu {name}: {:.3} ms", times[times.len() / 10]);
        }
        frames.sort_by(f64::total_cmp);
        if !frames.is_empty() {
            eprintln!(
                "gpu frame from first to last command: {:.3} ms",
                frames[frames.len() / 10]
            );
        }
        eprintln!(
            "shot timing: {n} frames at {}x{}, {:.3} ms mean, {worst:.3} ms worst (with read-back)",
            size.0,
            size.1,
            total / f64::from(n)
        );
    }
    tracing::info!(
        level = %info.id,
        load_ms = loaded.as_millis(),
        upload_ms = upload_time.as_millis(),
        instances = report.instances,
        meshes = report.meshes,
        textures = report.textures,
        textures_replaced = report.textures_replaced,
        animated = report.skinned_instances,
        attachments = report.attachments,
        attachments_drawn = report.attachments_drawn,
        skipped = scene.skipped.len(),
        hazes = scene.hazes.len(),
        fog = ?fog,
        blooms = ?blooms,
        puppets = puppets_total,
        puppet_models = puppets_resolved,
        items = items_total,
        item_models = items_resolved,
        doors = doors_total,
        door_models = doors_resolved,
        out = %out.display(),
        "level screenshot saved"
    );
    Ok(())
}

#[cfg(test)]
#[path = "weapon_frames_tests.rs"]
mod weapon_frames;

#[cfg(test)]
#[path = "fight_frames_tests.rs"]
mod fight_frames;

#[cfg(test)]
#[path = "pose_scan_tests.rs"]
pub(crate) mod pose_scan;

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_render::RenderError;
    use ss2_vfs::MemoryVfs;

    #[test]
    fn the_model_detail_is_the_install_s_ren_f_lod_bias_as_a_logarithm() {
        let mut vfs = MemoryVfs::new();
        assert_eq!(install_lod_bias(&vfs), 0.0);
        for (text, bias) in [("0.25", -2.0), ("1", 0.0), ("0", -4.0), ("100", 2.0)] {
            vfs.insert(
                OPTIONS_FILE,
                format!("ren_fLODBias = {text};\r\n").into_bytes(),
            )
            .unwrap();
            assert_eq!(install_lod_bias(&vfs), bias, "{text}");
        }
    }

    /// The bloom bias comes from the original's own options file, else the engine's default.
    #[test]
    fn the_anti_aliasing_level_is_the_original_s_option_clamped() {
        let mut vfs = MemoryVfs::new();
        assert_eq!(anti_aliasing_level(&vfs), 2);
        vfs.insert(OPTIONS_FILE, b"gfx_iAntiAliasing = 3;\r\n".to_vec())
            .unwrap();
        assert_eq!(anti_aliasing_level(&vfs), 3);
        vfs.insert(OPTIONS_FILE, b"gfx_iAntiAliasing = 9;\r\n".to_vec())
            .unwrap();
        assert_eq!(anti_aliasing_level(&vfs), 4);
        vfs.insert(OPTIONS_FILE, b"gfx_iAntiAliasing = 0;\r\n".to_vec())
            .unwrap();
        assert_eq!(anti_aliasing_level(&vfs), 0);
    }

    #[test]
    fn anti_aliasing_nobody_chose_is_what_the_device_can_afford() {
        let all = [2, 4, 8];
        let of = affordable_anti_aliasing;
        assert_eq!(of(QualityTier::High, &all, 2), 2, "a card of its own");
        assert_eq!(of(QualityTier::Medium, &all, 2), AA_FXAA_LEVEL);
        assert_eq!(of(QualityTier::Low, &all, 2), 0);
        assert_eq!(
            of(QualityTier::High, &[], 2),
            AA_FXAA_LEVEL,
            "OpenGL multisamples nothing"
        );
        for tier in QualityTier::ALL {
            assert_eq!(of(tier, &all, 0), 0, "{tier:?}: off in the install is off");
        }
    }

    #[test]
    fn the_bloom_bias_is_the_original_s_option() {
        let mut vfs = MemoryVfs::new();
        assert_eq!(bloom_bias(&vfs), ss2_render::DEFAULT_BLOOM_BIAS);
        let ini = "[ProcRender]\r\nefx_fBloomBias = 1.2;\r\nefx_fParticleBias = 2;\r\n";
        vfs.insert(OPTIONS_FILE, ini.as_bytes().to_vec()).unwrap();
        assert_eq!(bloom_bias(&vfs), 1.2);
        assert_eq!(particle_bias(&vfs), 2.0);
        assert_eq!(particle_bias(&ss2_vfs::MemoryVfs::new()), 1.0);
        // T04-194: a phone that plays in place reads the folder of a PC.
        assert_eq!(particle_bias_on(true, &vfs), 1.0);
        assert_eq!(ini_number("a = 1;\nb=x;\n", "b"), None);
        assert_eq!(ini_number("efx_fBloomBias=0;", "efx_fBloomBias"), Some(0.0));
    }

    /// The options file lies loose in the install, not in an archive: an opened install serves it.
    #[test]
    fn an_opened_install_serves_its_loose_options_file() {
        let dir = tempfile::tempdir().unwrap();
        let gro = ss2_testkit::fixtures::ZipBuilder::new()
            .add("Content/a.txt", b"a".to_vec())
            .finish()
            .unwrap();
        std::fs::write(dir.path().join("All_PC_01.gro"), gro).unwrap();
        let without = GameData::open(dir.path()).unwrap();
        assert!(
            !without
                .vfs()
                .exists(&ss2_vfs::VfsPath::new(OPTIONS_FILE).unwrap())
        );
        let ini = dir.path().join(OPTIONS_FILE);
        std::fs::create_dir_all(ini.parent().unwrap()).unwrap();
        std::fs::write(ini, "efx_fBloomBias = 1.2;\n").unwrap();
        let game = GameData::open(dir.path()).unwrap();
        assert_eq!(bloom_bias(game.vfs()), 1.2);
    }

    /// T10-221: the profiles of a copy whose names came out in small letters are served too, as its options file is. Only a file
    /// system that tells the cases apart (Linux) can fail this.
    #[test]
    fn an_opened_install_serves_its_profiles_whatever_the_case_of_their_names() {
        let dir = tempfile::tempdir().unwrap();
        let gro = ss2_testkit::fixtures::ZipBuilder::new()
            .add("Content/a.txt", b"a".to_vec())
            .finish()
            .unwrap();
        std::fs::write(dir.path().join("All_PC_01.gro"), gro).unwrap();
        for (folder, file) in [
            ("content/serioussam2/playerprofiles/one", "profile.txt"),
            ("Content/SeriousSam2/PlayerProfiles/Two", "Profile.txt"),
        ] {
            let folder = dir.path().join(folder);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(file), file).unwrap();
        }
        let game = GameData::open(dir.path()).unwrap();
        for name in ["one", "Two"] {
            let path = format!("{PROFILES_DIR}/{name}/Profile.txt");
            let path = ss2_vfs::VfsPath::new(&path).unwrap();
            assert!(game.vfs().exists(&path), "{name}");
        }
    }

    /// The glass stand-in is see-through, not a cutout that drops it altogether.
    #[test]
    fn a_material_that_renames_the_lightmap_away_is_drawn_without_it() {
        let plain = MaterialData::FALLBACK;
        let dropping = MaterialData {
            drops_lightmap: true,
            ..MaterialData::FALLBACK
        };
        assert_eq!(part_lightmap(Some(7), true, &plain), Some(7));
        assert_eq!(part_lightmap(Some(7), false, &plain), None);
        assert_eq!(part_lightmap(Some(7), true, &dropping), None);
        assert_eq!(part_lightmap(None::<u32>, true, &plain), None);
    }

    #[test]
    fn a_faint_pane_is_dithered_and_other_blending_cut_out() {
        let pane = MaterialData {
            base_color: [0.75, 0.85, 0.9, 0.25],
            base_texture: None,
            alpha: AlphaMode::Blend,
            double_sided: true,
            layered: None,
            water: None,
            shade: None,
            refraction: None,
            passes: Vec::new(),
            drops_lightmap: false,
        };
        assert_eq!(alpha_cutoff(&pane), Some(-1.0));
        let textured = MaterialData {
            base_texture: Some(0),
            ..pane
        };
        assert_eq!(alpha_cutoff(&textured), Some(0.5));
    }

    /// T04-072: an alpha-blended shade surface is drawn blended (the renderer sorts it), keeping all its texels; a shade
    /// texture on the part's second coordinates is kept only for a mesh made with them.
    #[test]
    fn shade_looks_blend_with_alpha_and_read_second_coordinates() {
        use ss2_render_api::scene_data::{MaterialLayer, ShadeMaterial};
        let layer = |texture: u32| MaterialLayer {
            texture,
            colour: [0.5; 4],
            uv: [1.0, 1.0, 0.0, 0.0],
        };
        let material = MaterialData {
            base_color: [1.0; 4],
            base_texture: Some(0),
            alpha: AlphaMode::Blend,
            double_sided: true,
            layered: None,
            water: None,
            shade: Some(ShadeMaterial {
                colour: [0.5; 4],
                full_bright: false,
                blend: ParticleBlend::Alpha,
                base_uv: ShadeMaterial::IDENTITY_UV,
                shades: [Some(layer(1)), Some(layer(2)), None],
                add: None,
                second_uv: [true, false, false, false],
                third_uv: [false; 4],
                layers: None,
                animation: None,
            }),
            refraction: None,
            passes: Vec::new(),
            drops_lightmap: false,
        };
        assert_eq!(alpha_cutoff(&material), None);
        assert!(reads_second_uvs(&material, true));
        assert!(!reads_second_uvs(&material, false));
        // (Texture handles come from a renderer only: the layers' textures are not found here.)
        let look = shade_look(&material, true, |_| None).unwrap();
        assert_eq!(look.blend, ParticleBlend::Alpha, "drawn blended, sorted");
        assert_eq!(look.second_uv, [true, false, false, false]);
        let look = shade_look(&material, false, |_| None).unwrap();
        assert_eq!(
            look.second_uv, [false; 4],
            "a mesh without second coordinates"
        );
        // T04-086: the layers on the third coordinates are flagged only for a mesh made with them.
        let mut third = material.clone();
        let mut shade = third.shade.take().unwrap();
        shade.second_uv = [false; 4];
        shade.third_uv = [false, true, false, false];
        third.shade = Some(shade);
        assert!(!reads_third_uvs(&third, false));
        assert!(reads_third_uvs(&third, true));
        let both = MeshUvs {
            second: true,
            third: true,
        };
        let look = shade_look(&third, both, |_| None).unwrap();
        assert_eq!(look.third_uv, [false, true, false, false]);
        let look = shade_look(&third, true, |_| None).unwrap();
        assert_eq!(
            look.third_uv, [false; 4],
            "a mesh without third coordinates"
        );
        // T04-084: a material whose shade pass alone reads the second coordinates still has its mesh made with them.
        use ss2_render_api::scene_data::{MaterialPass, PassProgram};
        let mut pass_only = material.clone();
        let mut shade = pass_only.shade.take().unwrap();
        pass_only.shade = Some(ShadeMaterial {
            second_uv: [false; 4],
            third_uv: [false; 4],
            layers: None,
            ..shade.clone()
        });
        assert!(!reads_second_uvs(&pass_only, true));
        shade.blend = ParticleBlend::Multiply;
        pass_only.passes.push(MaterialPass {
            texture: Some(0),
            alpha: AlphaMode::Opaque,
            replaces_base: false,
            double_sided: true,
            lightmapped: false,
            program: PassProgram::Shade(shade),
        });
        assert!(reads_second_uvs(&pass_only, true));
        assert!(!reads_second_uvs(&pass_only, false));
    }

    fn game() -> GameData {
        let nfo =
            |name: &str| format!("LEVEL\nNAME = \"{name}\"\nMAP_TYPE = \"SINGLE\"\n").into_bytes();
        let mut v = MemoryVfs::new();
        let l = "content/serioussam2/levels";
        v.insert(&format!("{l}/01_mdigbo/1_1_jungle/1_1_jungle.wld"), vec![])
            .unwrap();
        v.insert(
            &format!("{l}/01_mdigbo/1_1_jungle/1_1_jungle.nfo"),
            nfo("Jungle"),
        )
        .unwrap();
        v.insert(&format!("{l}/multiplayer/dm_yard/yard.wld"), vec![])
            .unwrap();
        v.insert(&format!("{l}/multiplayer/dm_yard/yard.nfo"), nfo("Yard"))
            .unwrap();
        GameData::from_vfs(Arc::new(v)).unwrap()
    }

    #[test]
    fn levels_are_found_by_id_or_world_name_without_case() {
        let g = game();
        assert_eq!(g.levels().len(), 2);
        assert_eq!(
            g.find("1_1_JUNGLE").map(|l| l.id.as_str()),
            Some("1_1_jungle")
        );
        assert_eq!(g.find("dm_yard").map(|l| l.id.as_str()), Some("dm_yard"));
        assert_eq!(
            g.find("Yard.wld").map(|l| l.id.as_str()),
            Some("dm_yard"),
            "the world file name"
        );
        assert!(g.find("nope").is_none());
    }

    #[test]
    fn an_explicit_data_folder_wins() {
        let dir = Path::new("C:/somewhere/ss2");
        assert_eq!(data_dir(Some(dir)).unwrap(), dir);
    }

    #[test]
    fn a_look_direction_turns_the_camera_without_roll() {
        for forward in [
            Vec3::new(-0.968, 0.3, 0.25),
            Vec3::new(0.2, -0.5, -1.0),
            Vec3::NEG_Z,
            Vec3::X,
        ] {
            let forward = forward.normalize();
            let r = look_rotation(forward);
            assert!((r * Vec3::NEG_Z - forward).length() < 1e-5, "{forward:?}");
            assert!(
                (r * Vec3::X).y.abs() < 1e-5,
                "the right stays level: {forward:?}"
            );
        }
    }

    #[test]
    fn the_start_camera_stands_at_eye_height_facing_the_start() {
        let room = LevelScene::test_room();
        let cam = start_camera(&room);
        let start = room.start();
        assert_eq!(
            cam.position,
            start.position + Vec3::Y * WalkConfig::PROVISIONAL.eye_height
        );
        assert!(
            (cam.forward() - Vec3::NEG_Z).length() < 1e-5,
            "yaw 0 looks down -Z"
        );
    }

    /// T04-154: a specular pass's map on the second coordinates is kept where the mesh has them, and its modifiers go
    /// with it.
    #[test]
    fn a_pass_keeps_its_map_on_the_second_coordinates_and_its_modifiers() {
        use ss2_render_api::material_animation::ShadeAnimation;
        use ss2_render_api::scene_data::{
            MaterialPass, PassProgram, ShadeMaterial, SpecularMaterial, TiledTexture,
        };
        let _gpu = crate::test_frames::gpu_guard();
        let mut renderer = match Renderer::new_offscreen((16, 16)) {
            Ok(r) => r,
            Err(RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let white = renderer
            .create_texture(&ss2_render_api::scene_data::TextureData::solid([255; 4]))
            .unwrap();
        let mut material = MaterialData::FALLBACK;
        material.passes = vec![MaterialPass {
            texture: Some(0),
            alpha: AlphaMode::Opaque,
            program: PassProgram::Specular(SpecularMaterial {
                colour: [0.5; 4],
                specular_colour: [0.5; 3],
                power: 8.0,
                gloss: 1.0,
                full_bright: false,
                blend: ParticleBlend::Opaque,
                base_uv: ShadeMaterial::IDENTITY_UV,
                detail: None,
                shade: Some(TiledTexture {
                    texture: 0,
                    uv: [1.0, 1.0, 0.0, 0.0],
                    second_uv: true,
                }),
                animation: Some(Arc::new(ShadeAnimation {
                    tracks: Vec::new(),
                    base: ([1.0, 1.0], [0.0, 0.0], 0.0),
                })),
            }),
            replaces_base: false,
            double_sided: false,
            lightmapped: true,
        }];
        assert!(reads_second_uvs(&material, true));
        assert!(!reads_second_uvs(&material, false));
        assert!(!reads_third_uvs(&material, true));
        let shade_kept = |second, third| {
            let looks = pass_looks(&material, MeshUvs { second, third }, |_| Some(white));
            let PassLookProgram::Specular(s) = &looks[0].program else {
                panic!("a specular pass");
            };
            assert!(s.animation.is_some());
            s.shade.is_some_and(|t| t.second_uv)
        };
        assert!(shade_kept(true, false));
        assert!(!shade_kept(false, false), "no such coordinates");
        assert!(!shade_kept(true, true), "no room beside the lightmap's");
    }

    #[test]
    fn the_test_room_uploads_one_batch_per_part_and_draws() {
        let _gpu = crate::test_frames::gpu_guard();
        let mut renderer = match Renderer::new_offscreen((160, 90)) {
            Ok(r) => r,
            Err(RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let room = LevelScene::test_room();
        let uploaded = upload(&mut renderer, &room).unwrap();
        let report = uploaded.report;
        assert_eq!(report.meshes, 1);
        assert_eq!(
            report.textures,
            room.textures.len(),
            "every texture, sky faces included"
        );
        assert_eq!(report.instances, room.instances.len());
        let image = renderer
            .render_world_to_image(&start_camera(&room), None, SKY)
            .unwrap();
        let sky = [0, 0, 0, 255];
        let not_sky = image.pixels.chunks(4).filter(|p| *p != sky).count();
        assert!(not_sky > 160 * 90 / 2, "the room fills the view: {not_sky}");
        // Uploading again replaces the world.
        let again = upload(&mut renderer, &room).unwrap();
        assert_eq!(again.report, report);
        // Straight up from the start there is no roof: the sky's top face shows, unlit.
        assert!(report.sky);
        let up = Camera {
            rotation: Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
            ..start_camera(&room)
        };
        let image = renderer.render_world_to_image(&up, None, SKY).unwrap();
        let centre = &image.pixels[((45 * 160 + 80) * 4)..][..4];
        let top = ss2_world::scene::test_sky_colour(ss2_world::scene::CubeFace::PosY);
        assert!(
            centre.iter().zip(top).all(|(a, b)| a.abs_diff(b) <= 3),
            "{centre:?} is the sky's top face {top:?}"
        );
        // The floor is the room's one lightmapped placement: from above, its middle is in the lightmap's shadow.
        assert_eq!(report.lightmapped, 1);
        let above = Camera {
            position: Vec3::new(0.0, 12.0, 0.0),
            rotation: Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
            ..start_camera(&room)
        };
        let image = renderer.render_world_to_image(&above, None, SKY).unwrap();
        let at = |x: usize, y: usize| f32::from(image.pixels[(y * 160 + x) * 4]);
        let ratio = at(80, 45) / at(80, 3);
        assert!(
            (ratio - 0.3).abs() < 0.05,
            "shadow/light ratio on the floor: {ratio}"
        );
        // Inside the room's haze (its far half) the far wall takes on the fog colour; at the start there is none.
        assert_eq!(room.fog_at(start_camera(&room).position), None);
        let inside = Camera {
            position: Vec3::new(0.0, 1.6, -4.0),
            ..start_camera(&room)
        };
        let fog = room.fog_at(inside.position).expect("in the haze");
        renderer.set_fog(None).unwrap();
        let clear_view = renderer.render_world_to_image(&inside, None, SKY).unwrap();
        renderer.set_fog(Some(fog)).unwrap();
        let fogged_view = renderer.render_world_to_image(&inside, None, SKY).unwrap();
        renderer.set_fog(None).unwrap();
        let fog_px = fog.colour.map(|c| c.powf(1.0 / 2.2) * 255.0);
        let distance = |p: &[u8]| -> f32 {
            (0..3)
                .map(|i| (f32::from(p[i]) - fog_px[i]).abs())
                .sum::<f32>()
        };
        let centre = ((45 * 160 + 80) * 4)..((45 * 160 + 80) * 4 + 4);
        assert!(
            distance(&fogged_view.pixels[centre.clone()])
                < distance(&clear_view.pixels[centre.clone()]),
            "the fog pulls the far wall towards {fog_px:?}: {:?} -> {:?}",
            &clear_view.pixels[centre.clone()],
            &fogged_view.pixels[centre]
        );
        // A level without a sky is black behind.
        let mut bare = LevelScene::test_room();
        bare.sky = None;
        assert!(!upload(&mut renderer, &bare).unwrap().report.sky);
        let image = renderer.render_world_to_image(&up, None, SKY).unwrap();
        assert_eq!(&image.pixels[((45 * 160 + 80) * 4)..][..4], &[0, 0, 0, 255]);
    }

    #[test]
    fn an_animated_placement_is_posed_by_its_animation() {
        let _gpu = crate::test_frames::gpu_guard();
        let mut renderer = match Renderer::new_offscreen((160, 90)) {
            Ok(r) => r,
            Err(RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let room = LevelScene::test_room_animated();
        let report = upload(&mut renderer, &room).unwrap().report;
        assert_eq!((report.skinned_instances, report.skinned_draws), (1, 1));
        assert_eq!(renderer.skinned_count(), 1);
        let camera = start_camera(&room);
        let changed = |a: &ss2_render::ImageRgba8, b: &ss2_render::ImageRgba8| {
            a.pixels
                .chunks(4)
                .zip(b.pixels.chunks(4))
                .filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 8))
                .count()
        };
        let rest = renderer.render_world_to_image(&camera, None, SKY).unwrap();
        // A whole pass later the bar is back at rest; at 1 s its upper half is bent over to the left.
        assert_eq!(pose_skinned(&mut renderer, &room, 2.0).unwrap(), 1);
        let again = renderer.render_world_to_image(&camera, None, SKY).unwrap();
        assert!(changed(&rest, &again) < 20, "{}", changed(&rest, &again));
        pose_skinned(&mut renderer, &room, 1.0).unwrap();
        let bent = renderer.render_world_to_image(&camera, None, SKY).unwrap();
        assert!(changed(&rest, &bent) > 100, "{}", changed(&rest, &bent));
        // Without animated placements nothing is posed; nor is a scene other than the uploaded one.
        let plain = LevelScene::test_room();
        assert_eq!(pose_skinned(&mut renderer, &plain, 1.0).unwrap(), 0);
        upload(&mut renderer, &plain).unwrap();
        assert_eq!(pose_skinned(&mut renderer, &room, 1.0).unwrap(), 0);
    }

    /// T09-281: the key a pose is left out by is exactly what the palette is made from, so that two moments with
    /// the same key have the same palette (and a loop, a clip played once and a held placement are all told apart).
    #[test]
    fn placements_with_the_same_pose_key_have_the_same_palette() {
        let room = LevelScene::test_room_animated();
        let model = &room.skinned_models[0];
        let duration = model.animations[0].duration;
        assert!(duration > 0.0);
        let players = [
            AnimationPlayer::looping(0, 0.0),
            AnimationPlayer::looping(0, 0.7),
            AnimationPlayer::once(0, 0.3),
            AnimationPlayer::held(0),
            // An animation the model does not have: the rest pose.
            AnimationPlayer::looping(9, 0.0),
        ];
        let times = [
            0.0,
            0.4,
            1.0,
            duration,
            duration + 0.25,
            2.0 * duration + 0.1,
            17.3,
        ];
        for a in &players {
            for b in &players {
                for &ta in &times {
                    for &tb in &times {
                        let same = moment_of(model, a, ta) == moment_of(model, b, tb);
                        if same {
                            assert_eq!(
                                model.palette_of(a, ta),
                                model.palette_of(b, tb),
                                "{a:?} at {ta} and {b:?} at {tb}"
                            );
                        }
                    }
                }
            }
        }
        // What it is for: a held placement keeps one key for ever, a clip played once keeps its last, a loop moves.
        let held = AnimationPlayer::held(0);
        let key = |p: &AnimationPlayer, t| sample_time(model, p, t).to_bits();
        assert_eq!(key(&held, 0.0), key(&held, 100.0));
        let once = AnimationPlayer::once(0, 1.0);
        assert_eq!(key(&once, 1.0 + duration), key(&once, 50.0));
        let looping = AnimationPlayer::looping(0, 0.0);
        assert_ne!(key(&looping, 0.5), key(&looping, 1.0));
        assert_eq!(key(&looping, 0.5), key(&looping, 0.5 + duration));
    }

    /// T03-104: the level's batches and the items that lie still are sent once; a frame sends what moves alone, and
    /// draws what a list sent whole draws. An item picked up, or broken scenery, sends the rest again.
    #[test]
    fn a_frame_sends_what_moves_and_the_level_stays() {
        let _gpu = crate::test_frames::gpu_guard();
        let room = LevelScene::test_room();
        let camera = start_camera(&room);
        let mut worlds = Vec::new();
        for _ in 0..2 {
            let mut renderer = match Renderer::new_offscreen((160, 90)) {
                Ok(r) => r,
                Err(RenderError::NoAdapter(reason)) => {
                    eprintln!("SKIPPED (no GPU adapter): {reason}");
                    return;
                }
                Err(e) => panic!("{e}"),
            };
            let uploaded = upload(&mut renderer, &room).unwrap();
            worlds.push((renderer, uploaded));
        }
        let ahead = camera.position + camera.rotation * Vec3::new(0.0, 0.0, -4.0);
        let one = |upload: &WorldUpload, x: f32| WorldBatch {
            instances: vec![Mat4::from_scale_rotation_translation(
                Vec3::splat(0.3),
                Quat::from_rotation_y(x),
                ahead + camera.rotation * Vec3::new(x, 0.0, 0.0),
            )],
            ..upload.static_batches[0].clone()
        };
        let lying: Arc<[WorldBatch]> = [one(&worlds[0].1, -1.0), one(&worlds[0].1, 1.0)].into();
        let fewer: Arc<[WorldBatch]> = lying[..1].into();
        let (mut sent_whole, mut serial) = (0, None);
        let mut last = Vec::new();
        for (items, x) in [(&lying, 0.0), (&lying, 0.4), (&fewer, 0.4), (&fewer, 0.8)] {
            let mut pictures = Vec::new();
            for (n, (renderer, uploaded)) in worlds.iter_mut().enumerate() {
                if n == 1 {
                    uploaded.sent = None;
                }
                let moves = vec![one(uploaded, x)];
                pose_attachments(renderer, &room, uploaded, items, moves, 0.0).unwrap();
                if n == 0 && serial.replace(renderer.world_serial()) != serial {
                    sent_whole += 1;
                }
                let image = renderer.render_world_to_image(&camera, None, SKY).unwrap();
                pictures.push(image.pixels);
            }
            assert!(pictures[0] == pictures[1], "with the thing at {x}");
            assert!(pictures[0] != last, "it moved, or an item went");
            last = pictures.swap_remove(0);
        }
        assert_eq!(sent_whole, 1, "the level is sent once");
    }

    /// T09-281: posing through a memo shows what posing without one shows, whatever the order of the moments, after
    /// the memo was cleared (the pool replaced) or told of a palette something else wrote.
    #[test]
    fn a_pose_left_out_by_the_memo_is_the_pose_that_was_there() {
        let _gpu = crate::test_frames::gpu_guard();
        let mut renderer = match Renderer::new_offscreen((160, 90)) {
            Ok(r) => r,
            Err(RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let room = LevelScene::test_room_animated();
        upload(&mut renderer, &room).unwrap();
        let camera = start_camera(&room);
        let mut memo = PoseMemo::default();
        let mut plain = Renderer::new_offscreen((160, 90)).unwrap();
        upload(&mut plain, &room).unwrap();
        for time in [1.0, 1.0, 0.5, 1.0, 2.5, 2.5] {
            assert_eq!(
                pose_skinned_memo(&mut renderer, &room, time, &mut memo).unwrap(),
                1
            );
            pose_skinned(&mut plain, &room, time).unwrap();
            let a = renderer.render_world_to_image(&camera, None, SKY).unwrap();
            let b = plain.render_world_to_image(&camera, None, SKY).unwrap();
            assert_eq!(a.pixels, b.pixels, "at {time} s");
        }
        // Something else posed it (a script's clip): the memo is told, and the next pose puts it back.
        let model = &room.skinned_models[0];
        let bent = model.palette_of(&AnimationPlayer::looping(0, 0.0), 1.0);
        renderer.set_bone_palette(0, &bent).unwrap();
        memo.forget(0);
        pose_skinned_memo(&mut renderer, &room, 2.0, &mut memo).unwrap();
        pose_skinned(&mut plain, &room, 2.0).unwrap();
        assert_eq!(
            renderer
                .render_world_to_image(&camera, None, SKY)
                .unwrap()
                .pixels,
            plain
                .render_world_to_image(&camera, None, SKY)
                .unwrap()
                .pixels
        );
        // The pool replaced: every palette is new, so the memo is cleared and sends them all again.
        upload(&mut renderer, &room).unwrap();
        memo.clear();
        pose_skinned_memo(&mut renderer, &room, 1.0, &mut memo).unwrap();
        pose_skinned(&mut plain, &room, 1.0).unwrap();
        assert_eq!(
            renderer
                .render_world_to_image(&camera, None, SKY)
                .unwrap()
                .pixels,
            plain
                .render_world_to_image(&camera, None, SKY)
                .unwrap()
                .pixels
        );
    }

    /// Data-gated, headless (an offscreen renderer, no window): the real `2_3_branchester`'s own
    /// enemies draw with a real model (T09-040), appended after the level's own skinned draws.
    /// Killing one whose model was resolved **no longer removes its draw at once** (roadmap
    /// T09-004: "that replaces the instant removal") — its corpse keeps drawing, in the very same
    /// part count, until `GameplayWorld::tick_corpses` spends its own cleanup budget, and only
    /// *that* rebuild drops it. Skips without `SS2_DATA_DIR` or a GPU adapter.
    #[test]
    fn enemies_are_drawn_and_a_dead_one_s_corpse_outlives_it_then_is_cleaned_up() {
        let _gpu = crate::test_frames::gpu_guard();
        use ss2_game::entities::GameplayWorld;
        use ss2_game::projectile::{DamageHit, DamageTarget, DamageType, TargetId};

        let dir = ss2_testkit::require_game_data!();
        let game = GameData::open(&dir).unwrap();
        let info = game.find("2_3_branchester").unwrap();
        let scene = game.load(info, &mut |_| {}).unwrap();
        let mut renderer = match Renderer::new_offscreen((160, 90)) {
            Ok(r) => r,
            Err(RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let uploaded = upload(&mut renderer, &scene).unwrap();
        let wld_bytes = game.vfs().read(&info.wld).unwrap();
        let mut world = GameplayWorld::new();
        world.spawn_level(&wld_bytes).unwrap();
        assert!(world.puppet_count() > 0, "the level has puppets");

        let mut cache = crate::puppet_render::PuppetModelCache::new();
        let (draws, puppet_draws, report) = crate::puppet_render::rebuild(
            &mut renderer,
            game.vfs(),
            &world,
            &mut cache,
            uploaded.base_skinned.len(),
            0.0,
        );
        assert!(
            report.resolved > 0,
            "at least one of Branchester's enemies should draw with a real model"
        );
        assert!(
            draws.next() > uploaded.base_skinned.len(),
            "the puppets' own draws are appended after the level's own"
        );
        draws.send(&mut renderer).unwrap();
        assert_eq!(renderer.skinned_count(), draws.next());

        // Kill one puppet whose model was resolved.
        let drawn = world
            .alive_puppets()
            .find(|p| puppet_draws.has_model(p.entity))
            .expect("at least one resolved puppet to kill");
        let (drawn_id, drawn_target_id) = (drawn.entity, drawn.target_id());
        {
            let mut targets = world.damage_targets_mut();
            let target = targets
                .iter_mut()
                .find(|t| t.target_id() == drawn_target_id)
                .expect("the puppet's own damage target");
            target.receive_damage(DamageHit {
                impulse: None,
                amount: 2_147_483_647.0,
                damage_type: DamageType::from_raw(11),
                dealer: TargetId(0),
                direction: Vec3::ZERO,
                point: Vec3::ZERO,
            });
        }
        world.sync_deaths();
        assert!(world.puppet(drawn_id).is_none(), "the puppet is now dead");
        assert_eq!(world.corpses().count(), 1, "a corpse took its place");

        // Right away: no longer a living puppet, but its corpse draws the very same part count.
        let (draws2, puppet_draws2, report2) = crate::puppet_render::rebuild(
            &mut renderer,
            game.vfs(),
            &world,
            &mut cache,
            uploaded.base_skinned.len(),
            0.0,
        );
        assert!(
            !puppet_draws2.has_model(drawn_id),
            "no longer a *living* puppet draw"
        );
        assert_eq!(report2.total, report.total - 1);
        assert_eq!(
            draws2.next(),
            draws.next(),
            "the corpse's own draws replace the living puppet's, part for part"
        );
        draws2.send(&mut renderer).unwrap();

        // Past the corpse's own cleanup budget: the next rebuild finally drops its draw too.
        let cleaned = world.tick_corpses(ss2_game::entities::CORPSE_CLEANUP_SECONDS + 0.1);
        assert_eq!(cleaned, 1);
        assert_eq!(world.corpses().count(), 0);
        let (draws3, _puppet_draws3, _report3) = crate::puppet_render::rebuild(
            &mut renderer,
            game.vfs(),
            &world,
            &mut cache,
            uploaded.base_skinned.len(),
            ss2_game::entities::CORPSE_CLEANUP_SECONDS + 0.1,
        );
        assert!(
            draws3.next() < draws2.next(),
            "fewer draws once the corpse's own cleanup budget is spent"
        );
        draws3.send(&mut renderer).unwrap();
    }

    /// Data-gated, headless (an offscreen renderer, no window): the real `2_3_branchester`'s own
    /// item pickups draw with a real model (T09-061), appended after the level's own and every
    /// resolved puppet's own skinned draws, and picking one whose model was resolved removes its
    /// draw the next time `item_render::rebuild` runs. Skips without `SS2_DATA_DIR` or a GPU
    /// adapter.
    #[test]
    fn items_are_drawn_and_a_picked_up_one_s_model_is_removed() {
        let _gpu = crate::test_frames::gpu_guard();
        use ss2_game::entities::GameplayWorld;
        use ss2_game::items::PlayerPickups;
        use ss2_game::player::PlayerVitals;

        let dir = ss2_testkit::require_game_data!();
        let game = GameData::open(&dir).unwrap();
        let info = game.find("2_3_branchester").unwrap();
        let scene = game.load(info, &mut |_| {}).unwrap();
        let mut renderer = match Renderer::new_offscreen((160, 90)) {
            Ok(r) => r,
            Err(RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let uploaded = upload(&mut renderer, &scene).unwrap();
        let wld_bytes = game.vfs().read(&info.wld).unwrap();
        let mut world = GameplayWorld::new();
        world.spawn_level(&wld_bytes).unwrap();
        assert!(world.item_count() > 0, "the level has recognised items");

        let mut cache = crate::item_render::ItemModelCache::new();
        let (batches, item_draws, report) = crate::item_render::rebuild(
            &mut renderer,
            game.vfs(),
            &world,
            &mut cache,
            &mut Default::default(),
        );
        assert!(
            report.resolved > 0,
            "at least one of Branchester's items should draw with a real model"
        );
        // T09-273: the items that turn are in their own batches, which move with time.
        let placed = |batches: &[ss2_render::WorldBatch]| -> Vec<_> {
            batches.iter().flat_map(|b| b.instances.clone()).collect()
        };
        let turning = cache.turning(&item_draws, 0.0, &mut Vec::new(), &[]);
        assert_ne!(
            placed(&turning),
            placed(&cache.turning(&item_draws, 0.6, &mut Vec::new(), &[])),
            "the items turn"
        );
        let mut batches = batches;
        batches.extend(turning);
        assert!(!batches.is_empty(), "at least one item batch was built");
        let mut world_batches = uploaded.static_batches.clone();
        world_batches.extend(batches.clone());
        renderer.set_world(world_batches).unwrap();

        // Pick up one item whose model was resolved; its draw must be gone the next rebuild.
        let drawn_id = world
            .alive_items()
            .find(|i| item_draws.has_model(i.entity))
            .expect("at least one resolved item to pick up")
            .entity;
        let drawn_position = world
            .alive_items()
            .find(|i| i.entity == drawn_id)
            .unwrap()
            .position;
        let mut vitals = PlayerVitals::spawn(1.0, 0.0);
        let mut pickups = PlayerPickups::new();
        let standing = ss2_game::player_hull::PlayerHull::standing(drawn_position);
        world.collect_pickups(&standing, &mut vitals, &mut pickups, None);
        assert!(
            world.alive_items().all(|i| i.entity != drawn_id),
            "the picked-up item is no longer in the world"
        );

        let (batches2, item_draws2, report2) = crate::item_render::rebuild(
            &mut renderer,
            game.vfs(),
            &world,
            &mut cache,
            &mut Default::default(),
        );
        assert!(
            !item_draws2.has_model(drawn_id),
            "the picked-up item's draw is removed"
        );
        assert_eq!(report2.total, report.total - 1);
        let mut batches2 = batches2;
        batches2.extend(cache.turning(&item_draws2, 0.0, &mut Vec::new(), &[]));
        let total_instances: usize = batches.iter().map(|b| b.instances.len()).sum();
        let total_instances2: usize = batches2.iter().map(|b| b.instances.len()).sum();
        assert!(
            total_instances2 < total_instances,
            "fewer item instances once the picked-up item's own model draws are gone"
        );
        let mut world_batches2 = uploaded.static_batches.clone();
        world_batches2.extend(batches2);
        renderer.set_world(world_batches2).unwrap();
    }

    #[test]
    fn a_real_level_renders_from_its_start() {
        let _gpu = crate::test_frames::gpu_guard();
        let dir = ss2_testkit::require_game_data!();
        let out = tempfile::tempdir().unwrap();
        let path = out.path().join("dock.png");
        match take_level_screenshot(
            "dm_dockingbay",
            &path,
            (320, 180),
            Some(&dir),
            None,
            crate::cli::LevelView::default(),
        ) {
            Ok(()) => {}
            Err(e) if e.contains("no suitable GPU adapter") => {
                eprintln!("SKIPPED (no GPU adapter): {e}");
                return;
            }
            Err(e) => panic!("{e}"),
        }
        let png = std::fs::read(&path).unwrap();
        let image = ss2_render::golden::decode_png(&png).unwrap();
        assert_eq!((image.width, image.height), (320, 180));
        let sky = [0, 0, 0, 255];
        let not_sky = image.pixels.chunks(4).filter(|p| *p != sky).count();
        assert!(
            not_sky * 10 > 320 * 180 * 3,
            "more than 30 % of the picture is the level: {not_sky}"
        );
        // The picture itself is game content: it stays in the temporary folder.
    }
}

#[cfg(test)]
#[path = "ride_frames_tests.rs"]
mod ride_frames;

#[cfg(test)]
#[path = "third_person_frames_tests.rs"]
mod third_person_frames;
