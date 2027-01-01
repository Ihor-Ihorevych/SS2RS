//! Loading a level: a `.wld` and every model, material and texture it uses, turned into a
//! format-neutral [`LevelScene`] (RFC 0013, roadmap T07-028).
//!
//! [`load_level`] reads the world (`ss2-format-wld`), then each distinct model once (`.mdl`, and
//! the external `.bmf` mesh of the few models that have one), the materials their surfaces name
//! (embedded presets or external `.mtr` files) and finally each distinct texture once (`.tex`).
//! A model **embedded in the world** (`wld-geometry.md`: a static model may name a
//! `CModelConfiguration` stored in the world instead of an external `.mdl`, 109 placements of 82
//! models in 24 retail worlds; the object has the shape of `mdl.md`) is read by the world reader
//! ([`ss2_format_wld::EmbeddedModel`]) and built exactly like an external one, collision and
//! lightmap included; its [`ModelData::name`] is the world's path and the object id
//! (`<world>#<id>`).
//! Only the world itself can fail the load: anything else that cannot be read is left out or
//! replaced and recorded as one line in [`LevelScene::skipped`]:
//!
//! - a model that is missing, broken, has no mesh or no level of detail for the PC: its
//!   placements are dropped (of the embedded models, the 9 whose `CMesh` has neither a render
//!   nor a collision mesh are refused by `ss2-format-bmf` and get such a line);
//! - a material that cannot be read: a plain light grey lit shade material, what the original's default shader draws (a surface
//!   without material gets it too, without a line);
//! - a texture that cannot be read or converted (a cube map that is not square, a block texture
//!   whose largest kept level is not a multiple of 4): a white [`TextureData::solid`], the material
//!   is kept.
//!
//! ## What is drawn
//!
//! - **Meshes** (`bmf.md`): the first level of detail whose platform mask includes the PC
//!   ([`ss2_format_bmf::Lod::is_for_pc`]) is the model's parts; the later PC levels are its [`ModelData::lods`] (and
//!   [`SkinnedModelData::lods`]) with their switch distances, which the renderer draws farther away (T04-024b; a model
//!   with a material drawn by a pass of its own, or a second mesh instance, keeps one level). Models that some placement gives a hull
//!   collide with their own **collision mesh** ([`ss2_format_bmf::CollisionMesh`], `bmf.md`;
//!   `wld-geometry.md`: a `CModelHull` uses the model's collision mesh), in model space like the
//!   render meshes; a model without one (or with an empty one) collides with its last PC level of
//!   detail (the coarsest) instead ([`CollisionData::from_collision_mesh`] tells which). Only a
//!   model's first mesh instance is used (`mdl.md`: how the engine uses the second instance of 7
//!   models is not specified). Surfaces sharing a material are merged into
//!   one [`ModelPart`].
//! - **UVs**: the stream whose UV map id is the one the material's base colour slot names
//!   (`mtr.md`, reader rule 4), else the first stream. Coordinates are kept as authored: `bmf.md`
//!   leaves the orientation of `v` untested, and `tex.md` stores rows top to bottom, which is the
//!   convention of the renderer too, so no flip is applied.
//! - **Which material**: a surface's own (`bmf.md`, `.16`), else the model's mesh modifier for the
//!   surface's name and LOD (`mdl.md`, "Mesh modifiers": how an external `.bmf`'s surfaces, which
//!   carry none, get theirs), else its master surface's ([`ss2_format_mdl::Model::surface_material`]).
//!   A surface with none of these is drawn with the grey material. Static and animated models
//!   use the same rule.
//! - **Materials** (`mtr.md`): the base colour texture ([`ss2_format_mtr::Material::base_color_texture`]);
//!   the alpha mode from the common parameters of the config that supplies it: blend type above
//!   `0x1F4` blends, `0x1F4` with the alpha test switch (`.5`) set masks at `.6` (0.5 by
//!   default), otherwise opaque. Both readings are "medium" in the spec. The colours of a
//!   shade config tint its passes; a material without a texture is mid grey. Without the switch
//!   `.7` ("double sided") a surface has no back; mirrored placements flip the winding.
//! - **Textures** (`tex.md`): DXT1/3/5 become BC1/2/3 with their mip chain, the 24- and 32-bit
//!   layouts become RGBA8 (from BGR/BGRA). Top levels are dropped (block formats) or the image
//!   is halved (RGBA8) until both sides fit [`LoadOptions::max_texture_size`]. Wrap code `0x51`
//!   clamps, every other code repeats. A cube map keeps its six faces in every level
//!   ([`TextureData::cube`], T04-071).
//!
//! ## Lightmaps
//!
//! A static model whose model instance carries an oven modifier (`wld-lighting.md`, "Baked
//! lightmaps", read by [`ss2_format_wld::Lightmap`]) is lit by its own baked texture
//! (T07-035). Its UVs are the mesh's stream of the **name** the modifier gives its UV map: the world's identifier
//! table names it, the mesh file's table names the streams, and the two ids cannot be compared (T01-419). A mesh
//! without that name has its stream guessed from the layout, and one with no stream to guess has its lightmap read at the
//! vertices' positions, as the original reads a UV map a mesh lacks, with one skipped line (the `lightmap` module;
//! T04-181). There is one stream per model: every part gets [`MeshData::lightmap_uvs`]
//! from it, and only the models that some lit placement uses get any. The name is that of the model's first lit
//! placement (in every retail level all placements of a model agree on the stream).
//! A placement then gets [`Instance::lightmap`]: its texture,
//! converted by the same texture path as the others (the size limit, BC kept, RGBA8 from
//! BGR/BGRA, appended after the file textures); a lightmap that cannot be read or converted
//! leaves the placement unlit with a skipped line. Of several oven modifiers only the first is
//! used (the spec does not say how they combine). The UVs are kept as authored, like the base UVs.
//! [`load_level_with_report`] also returns how often each case happened ([`LightmapReport`]).
//!
//! An **animated** model takes the same stream as the static build (T04-047, RFC 0013 amendment 10): every
//! [`crate::scene::SkinnedPart`]'s mesh gets lightmap UVs from it, so a lit placement of an animated model gets
//! [`crate::scene::SkinnedInstance::lightmap`] exactly when a lit static placement of the same model would get
//! [`Instance::lightmap`], and both count in the same [`LightmapReport`] fields.
//!
//! ## Layered ground
//!
//! A terrain material (`CTerrainShaderArgs`, `mtr.md`) is not one texture: `.1` is a **blend mask** over its own UV
//! map (`.2`; tiling `.3`, `.4` stretch and `.5`, `.6` offset), the groups `.10` to `.50` are up to five layers
//! (texture, UV map, stretch, offset and the colour in the group's seventh member) and `.60`, `.70` two shade
//! textures (T04-065); a layer from the third on counts only while each before it has a texture (T04-144). Drawing only the first layer, untiled, is what made the ground a blur. Such a material
//! keeps the first layer as its base texture and gets a [`LayeredMaterial`]; the parts drawn with it carry the
//! mask's coordinates in [`ModelPart::mask_uvs`]. The layers use the mesh's coordinates (the first layer's UV
//! map; in the retail terrains every layer names the same one). How the layers combine is the renderer's matter
//! (RFC 0013 amendment 15). Its float graph modifiers on `N layer stretch/offset U/V` (layers 1 to 5)
//! and `N shade ...` (shades 1 and 2) of a drawn texture become the look's [`LayeredAnimation`] (T04-076, RFC 0013
//! amendment 23): the `04_Kleer` lava scrolls.
//!
//! ## Water
//!
//! A water material (`CWaterShaderArgs`, `mtr.md`) has no base colour texture (T04-066): `.1` is its colour, `.2` a
//! reflection image, `.3` how much less opaque it is seen straight on, `.10` a shade mask over its own UV map (`.11`)
//! and `.20` a bump map (UV map `.21`, tiling `.22` to `.25`, turn `.27`, scattering `.28`). `.6` is the distance at
//! which the waves fade out, `.7` their strength, `.8` the ripple bias, and the groups `.30` to `.60` the four waves'
//! height, length, direction and offset (T04-076). Such a material gets a [`WaterMaterial`] and its parts carry the
//! mask's coordinates in [`ModelPart::mask_uvs`]; the mesh's own coordinates are the bump map's. Its modifiers on
//! `constant color`, `N wave height/length/direction/offset` and `bump stretch/offset U/V`, `bump rotation` become
//! the look's [`WaterAnimation`] (RFC 0013 amendment 23): the rivers' waves travel and their bump maps scroll. When a
//! material also has a refraction config (the rivers, `water_01`), the water config is the look and the refraction
//! config is read too, into [`MaterialData::refraction`]: what is under the surface, bent, drawn before it. How it is
//! drawn is the renderer's matter (RFC 0013 amendments 16, 23 and 25).
//!
//! An empty reflection image is mid grey, and a config whose blend type is "none" is drawn opaque
//! ([`WaterMaterial::opaque`]): the class is also the cloth of flags, flesh and painted windows (T04-136).
//!
//! ## Glass and refraction
//!
//! A refraction config (`CRefractionShaderArgs`, `mtr.md` "Refraction", T04-078) bends the picture already drawn
//! behind its surface: `.1` its colour (mid grey leaves the picture as it is), `.3` how far the surface's normal moves
//! it, `.10` how far a bump map does (`.11`, UV map `.12`, tiling `.13` to `.16`), `.20` a shade mask (UV map `.21`)
//! and `.30` a surface bent alike from both sides. A glass part (the bottles, glasses, windows, the teleporter) gets
//! the faint `GLASS` pane with that [`RefractionMaterial`] over it, read in its modifier frame like any material; its
//! modifiers on `refraction color` and `bump stretch/offset U/V` become the look's animation (the teleporter's bump map
//! scrolls). A part with a refraction material carries the mask's coordinates in [`ModelPart::mask_uvs`] when it has a
//! mask.
//!
//! ## Shade materials
//!
//! A shade material may have no base texture at all: the slot is then a mid-grey texel, as in the game, and the
//! surface shows its constant colour, lit (lamps, light panels, bouncers; T04-136).
//!
//! The game's standard material (`CShadeShaderArgs`, `mtr.md`) is more than its base texture (T04-067). Its
//! constant colour `.1` multiplies the texture (doubled: mid grey leaves it as it is) and, when a gradient modifier
//! drives `constant color`, the gradient's first colour is the one given (its look before the clock runs); `.6` is an add colour
//! whose alpha is its strength; the base texture is mapped by `.12`, `.13` (stretch), `.14`, `.15` (offset) and
//! `.17` (a turn in degrees about the texture's centre); the groups `.20`, `.30`, `.40` are shade textures that
//! multiply it, except that with an add colour the last of them is added instead. The common members say how it
//! is drawn: `.1` the blend type, `.8` full bright (not lit). Such a material gets a [`ShadeMaterial`]. Each
//! texture names its own UV map: the shade and add textures on the first other UV map than the base texture's
//! (the palms' gradients, the branches' and rocks' stains) are flagged in [`ShadeMaterial::second_uv`] and the parts
//! drawn with the material carry that map's coordinates in [`ModelPart::mask_uvs`] (T04-072, RFC 0013 amendment 29);
//! a later shade config drawn as a pass reads its own on the same second coordinates, and names that map when the
//! config drawn first needs none (T04-084). One on a third UV map is flagged in [`ShadeMaterial::third_uv`] and read
//! on the part's [`ModelPart::third_uvs`] (T04-086, RFC 0013 amendment 35); one on a fourth is left out of the config
//! drawn first. A texture on a map the mesh does not have, or on none (id 0), is read at the vertices' positions as in
//! the original (T04-138, T04-154): a plain white one there makes the surface twice as bright. How it is drawn is the
//! renderer's matter (RFC 0013 amendment 17).
//!
//! The config's modifiers (`mtr.md`, "Modifiers") become the look's [`ShadeAnimation`] (T04-070, RFC 0013
//! amendment 22): a gradient or float graph whose target names `constant color`, `illumination`, a group's
//! `N offset U/V` or `N stretch U/V`, or `0 rotation` drives that number from the animation clock; a target
//! the look does not draw (a left-out group, a name the class has not) is dropped. Before that, the config is read
//! in its frame of modifiers (T04-077, RFC 0013 amendment 24, `frame.rs`): a constant modifier sets its argument (a
//! leaves material's `LeavesColor` → `constant color`), and a value a placement hands down (its model instance's
//! list) wins over the material's own, under the name the material renames it to; the first value pushed for a
//! name wins. Each placement whose list changes a part's material gets its own [`LevelScene::material_sets`] list, which
//! covers the parts of every level of detail of its model (T04-158).
//! A material that renames its placement's lightmap away (`3 texture` to `Ignore Texture` or `Null`; T04-079,
//! `frame::drops_lightmap`) gets [`MaterialData::drops_lightmap`]: the original's argument then finds no lightmap, so
//! the part is drawn without it. A normal-mapped config
//! (`CPixelightShaderArgs`) moves its diffuse and normal maps this way in its own program (the jungle's waterfalls).
//!
//! ## Passes
//!
//! The original draws every PC config of a preset in turn, each as its own pass with its own blend type, depth tested
//! "less or equal" (`mtr.md`, "Several configs"; T04-071). The config the fields of [`MaterialData`] draw is the
//! first one; each PC config after it becomes a [`MaterialPass`] in [`MaterialData::passes`], read in the same modifier
//! frame: a shade config as above, a **specular** config (`CSpecularShaderArgs`: colour `.20`, diffuse map `.21` with
//! UV map `.22`, stretch `.23`/`.24`, offset `.25`/`.26` and turn `.28`, gloss attenuation `.1`, highlight colour `.9`,
//! exponent `.8`, detail map `.10` tiled by `.12` to `.15`, shade map `.30` tiled by `.32` to `.35`) or a
//! **reflection** config (`CReflectionShaderArgs`: colour `.1`, cube map `.2`, fresnel `.5` and angle `.6`, bump map
//! `.20` tiled by `.23` to `.26` with power `.27`, shade map `.10` tiled by `.13` to `.16` at strength `.12`, and, for
//! its parallax variant, the height map `.30` with coefficient `.31`: [`ReflectionMaterial::height`], T04-083), clamped
//! as the original clamps them. Their modifiers on the colour and on the maps' tilings become the pass's animation as a
//! shade config's do (T04-154: belts, ripples, the glow of a switch), and the detail, shade or normal map may be on the
//! part's second coordinates ([`TiledTexture::second_uv`], RFC 0013 amendment 62). A config of another class is left
//! out; so is the water's refraction config (drawn as the water's, above). A shade pass whose base is on other
//! coordinates than the first config's, with a shade texture on those, has its base and that texture change places, the
//! base becoming a shade texture on the part's second coordinates (T04-119).
//! Configs before the first one drawn (a preset whose first config has no base texture
//! while a later one has) are still not drawn, except a first config of the specular or reflection class (T04-082):
//! that one becomes the first pass, [`MaterialPass::replaces_base`], drawn in place of the fields of
//! [`MaterialData`] (which stay as above, a stand-in), and every PC config after it a pass over it, all on the
//! coordinates of its first texture (diffuse, bump, detail or shade map). How a pass is drawn is the renderer's matter
//! (RFC 0013 amendments 26 and 27).
//!
//! A mesh part has one set of coordinates of its own and at most two more. From the first later config on that needs
//! others (the flames along a lava shore, the lights in a tower's windows), the configs become further
//! **parts laid over** the surface (T04-154): the same triangles again on that config's coordinates, in a material of
//! nothing but passes, the first of which [`MaterialPass::replaces_base`], in the order of the preset. The surfaces of
//! an animated model get them too.
//!
//! ## Sky
//!
//! The world's sky entity (`environment.md`, "Sky", read by [`ss2_format_wld::Sky`]) becomes
//! [`LevelScene::sky`] (T07-033). Each face texture goes through the same texture path as the
//! materials' textures (read once, the size limit, BC kept or RGBA8, a white stand-in and a skipped
//! line when it cannot be read) and lands on its cube face: North `.10` on -Z, West `.11` on -X,
//! South `.12` on +Z, East `.13` on +X, Floor `.14` on -Y, Ceiling `.15` on +Y. The spec's seams
//! put every game face image already in the RFC 0013 orientation convention
//! ([`CubeFace::basis`]), so none is turned; the derivation and the machinery that would turn one
//! are in the private `sky` module. A face the world does not name is `None` and shows the tint.
//! The tint is the stored colour read as `0xAARRGGBB` with the alpha byte ignored (it is 0 in
//! most skies), the red, green and blue bytes taken as sRGB and made linear.
//!
//! The cube's placement (T07-039; `environment.md`, "Placement: the cube is rotated, never
//! translated", T01-409, and reader invariant 7) is the sky entity's `en_qvPlacement` **rotation**,
//! applied in full and normalised (44 of the 58 retail skies are turned, all about +Y); its
//! position is never used, the cube stays centred on the viewer. The size is half the record's `.2`
//! (`en_fSize`, the cube's edge, 64 in 56 skies; T04-069) and the viewer height the record's `.3`
//! (`en_fViewerY`, -6.66 to 4.52) as stored: the spec reads `en_fViewerY` as the viewer's vertical
//! offset in the cube,
//! which is what [`SkyData::viewer_height`] holds (positive: the viewer above the centre; the spec
//! leaves the exact combination with the camera open). A rotation that cannot be normalised, a
//! size that is not positive or a height that is not finite is replaced (no turn, 64, 0) with a
//! skipped line.
//!
//! ## Haze
//!
//! Each haze entity of the world (`environment.md`, "Haze", read by [`ss2_format_wld::Haze`])
//! becomes one [`HazeVolume`] of [`LevelScene::hazes`], in the world's entity-list order
//! (T07-042; RFC 0013 amendment 4). The numbers come from the property record (reader invariant
//! 1): the box is the record's size (`.2`, `.3`, `.4`) centred on the haze renderable's world
//! placement, which is how the renderable stores it (its `Box3f` is the size centred on its
//! origin in all 65 retail hazes). The spec measures the camera "in the box's own local, rotated
//! frame" (T01-070), so the volume keeps the renderable's world **rotation** (13 retail hazes are
//! turned, 11 of them without a parent; the world placement of an attached haze already includes
//! its parent's, `wld-geometry.md`), normalised, with the box's corners expressed in that turned
//! frame: `min = RÃ¢ÂÂ»Ã‚Â¹Ã‚Â·t Ã¢Ë†â€™ size/2`, `max = RÃ¢ÂÂ»Ã‚Â¹Ã‚Â·t + size/2`. A rotation that cannot be normalised is
//! replaced by none with a skipped line. The colour is the stored `0xAARRGGBB`: red, green and blue
//! taken as sRGB and made linear like the sky's tint, the alpha byte carried as it is (`/ 255`; the
//! engine reads it, what for is open). `fade_margin` is `.5` raised to
//! [`HazeVolume::MIN_FADE_MARGIN`], `near` is `.6` as stored (it may be negative) and `far` is the
//! engine's clamp `max(.6, 0.01, .7)` (reader invariant 8). `.10` is `clip`, the far clip distance
//! the haze asks for (`environment.md`, T01-415; below 0 counts as none; RFC 0013 amendment 73). A haze whose size is not positive or whose numbers are not finite is left out
//! with a skipped line. A haze attached to a moving parent is placed where the world file has it;
//! following the parent is the game's job.
//!
//! ## Bloom
//!
//! Each bloom entity of the world (`environment.md`, "Bloom", T01-417/T01-423/T01-424, read by
//! [`ss2_format_wld::Bloom`]) becomes one [`BloomVolume`] of [`LevelScene::blooms`], in the
//! world's entity-list order (T07-049; RFC 0013 amendment 6). The box and its turn are made as for
//! a haze: the record's size (`.2`, `.3`, `.4`) centred on the bloom renderable's world placement,
//! in the renderable's normalised world rotation (a rotation that cannot be normalised is replaced
//! by none with a skipped line). The colour is the stored `0xAARRGGBB`, each byte `/ 255` and not
//! made linear (RFC 0013 amendment 18). The numbers are the record's, through
//! the clamps the engine applies when it copies the record into the renderable (T01-417):
//! `fade_margin` is `.5` raised to 0 and then to [`HazeVolume::MIN_FADE_MARGIN`] (the render-time
//! floor), `strength` `.6` in `[0, 2]`, `ramp` the record's **second** `.21` in `[0, 2]`, `blur`
//! `.8` in `[0, 8]`, `balance` `.13` in `[0.1, 10]` and `high_pass` `.16` in `[0, 1]`. No retail
//! bloom is changed by them. The HDR-only threshold (the record's first `.21`) and the mask
//! texture are not carried. A bloom whose size is not positive or whose numbers are not finite is
//! left out with a skipped line.
//!
//! ## Coordinates
//!
//! The game's data is already in the engine's convention (right-handed, Y up, -Z forward), so
//! nothing is converted: `wld-root.md` reads the gravity `(0, -30, 0)` as "y up",
//! `wld-geometry.md` lays the collision grid in the x-z plane "y is up", and the gameplay specs
//! state the forward axis and turning sense outright: "the engine's forward is -z"
//! (`puppet-dummy-foe.md`), "local x to the right, y up, forward is -z" (`spawner-spawn-side.md`),
//! and a heading of 90 degrees turns forward `(0, 0, -1)` into `(-1, 0, 0)`
//! (`puppet-attacks.md`, `puppet-legged-sequences.md`), which is a right-handed rotation about
//! +Y. Units are taken as metres (gravity 30 m/s^2).
//!
//! ## Animated models
//!
//! An external `.mdl` (T04-044, RFC 0013 amendment 8) whose drawn level of detail has a
//! **skinned surface** (bone weights, bone indices and a non-empty palette, `bmf.md`
//! "Skinning"), which has a **skeleton** (embedded, or an external `.skl`; `mdl.md` "Skeleton")
//! and whose animation host has an **animation that binds** to that skeleton becomes a
//! [`SkinnedModelData`] instead of a [`ModelData`], and all its placements become
//! [`SkinnedInstance`]s (not [`Instance`]s); every other model is built exactly as before. In
//! detail:
//!
//! - The skeleton is its first level of detail (`skl.md`; `mdl.md`: palette entries are bone
//!   ids of LOD 0), bones in file order with their rest pose, stored inverse bind and name. A
//!   skeleton that cannot be read or used (more than 256 bones) leaves the model static with a
//!   skipped line. An external one may be a `.skl` or a `.rsc` file, which read alike.
//! - Each part (surfaces merged by material, as for static parts, with the same UV stream rule, lightmap UVs
//!   included when the model is lit: "Lightmaps", below, T04-047) lists the whole skeleton as its bones. A
//!   vertex's bone index addresses its surface's palette,
//!   whose entry is a bone id of the skeleton (`mdl.md`, "Bone palettes in models"); its weight is
//!   the stored byte over 255. A palette entry that is no bone of the skeleton is "no bone"
//!   (`mdl.md` reader invariant 4): that weight is dropped (one skipped line per model says how
//!   many), so the vertex follows its other bones or stays at its bind position. Surfaces without
//!   skinning stay at their bind position.
//! - The animations are those of every set of the host (embedded, or external `.ans` files read
//!   once per load), in host order, bound **by bone name** (`ans.md` reader invariant 3): a
//!   track whose name is no bone is skipped, an animation with no bound track is left out. Key
//!   times are seconds since the first frame and one pass lasts `last - first + 1` frames (the
//!   frame count `ans.md` loops by), so the last key is held for one frame before the loop.
//!   Events are not carried.
//! - The **shapes** of the surfaces (T04-166, RFC 0013 amendment 70; `mdl.md`, "Morph shapes in models") that some
//!   animation of the host moves become channels of the skeleton and shapes of the parts, and the animation's scalar
//!   tracks move them. A model without any is built exactly as before.
//! - A placement plays what the level file says for it (T09-275): the animation its entity is
//!   configured to loop ([`ss2_format_wld::StaticModel::configured_animation`]), else what its
//!   animation queue holds ([`ss2_format_wld::StaticModel::animation`]), looped or played once
//!   from the scene's start; with an empty queue it stands on the first frame of the model's
//!   default animation (the first whose name contains `idle`, else the first named `default`,
//!   else the first). Where no queue can be read, or it names an animation the model does not
//!   have, the default animation is looped if its name reads as a resting loop
//!   ([`crate::scene::is_idle_or_default`]), else held at its first frame
//!   ([`SkinnedModelData::default_player`], T04-048).
//! - The collision is the static build's, in the bind pose; a placement collides as a static
//!   one would. A lit placement of an animated model gets its own lightmap exactly as a lit static placement
//!   would (T04-047, "Lightmaps", below; [`LightmapReport::unlit_animated`] is the residual count of those that
//!   still do not).
//! - Models stored in the world are never animated: their bone and track names would come from
//!   the world's identifier table, which does not hold them at the bones' ids.
//!
//! ## Placements and starts
//!
//! An [`Instance`] takes the world rotation, translation and per-axis scale of its static model
//! (`wld-geometry.md`); a negative scale is kept as it is (the renderer draws both faces). It is
//! collidable when its entity has a hull and the model has collision, or the entity has primitive hulls of its own
//! that stand for the model's ([`LevelScene::own_hulls`]).
//!
//! The spawn points (T07-040; `chapter-restore-players.md` sections 2.8 and 2.9, T01-210) follow
//! the original's start rule:
//!
//! - **deathmatch**: the world's spawn markers (`CSpawnMarkerEntity`), in entity-list order. Only
//!   deathmatch worlds have any (16 worlds, all `dm_`), so a world with spawn markers is taken as
//!   a deathmatch world; which marker a player gets is the game's choice
//!   (`helper-classes-iterators.md` section 2.5), not the loader's.
//! - **single player and co-op** (every other world): the chapters of the chapter chain, in chain
//!   order, starting at the world's first chapter ([`World::chapter_chain`]: the world info's
//!   `CWorldInfoEntity.2`, then each chapter's next chapter). The first spawn, and so
//!   [`LevelScene::start`], is the chain's first chapter: never the first chapter of the entity
//!   list (they differ in 31 of the 51 worlds with a chain) and never a spawn marker. Chapters off
//!   the chain are left out. Co-op slot offsets are the game's, not the loader's.
//! - a world without spawn markers and without a chain (no first chapter) falls back to its
//!   chapters in entity-list order; without those, [`LevelScene::start`] uses the level's bounds.
//!
//! A spawn's position is the marker's or chapter's world translation and its yaw the heading of
//! its rotated -Z.
//!
//! [`load_level`] keeps no state between calls (the caches live in the call) and may run on any
//! thread.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use ss2_core::crew::{KEPT, in_order};
use ss2_core::math::{Quat, Vec3};
use ss2_core::{Error, Result};
use ss2_format_ans::AnimSet;
use ss2_format_bmf::{CollisionMesh, Lod, MaterialRef, Mesh, Surface};
use ss2_format_mdl::{
    AnimSetSource, AttachedModel, AttachmentChild, MeshSource, Model, SkeletonSource, SlotParent,
    SurfaceMaterial,
};
use ss2_format_mtr::{Material, MaterialFile, Param, PhysicalMaterial, ShaderConfig, TextureRef};
use ss2_format_skl::Skeleton;
use ss2_format_tex::{PixelFormat, Texture, WRAP_BORDER, WRAP_REPEAT};
use ss2_format_wld::{Bloom, Haze, Light, LightKind, Marker, ModelRef, Sky, SkyFace, World};
use ss2_render_api::Transform;
use ss2_render_api::material_animation::{
    GraphCurve, GraphKind, LayeredAnimation, LayeredTarget, MaterialCurve, MaterialTrack,
    ShadeAnimation, ShadeLayer, ShadeTarget, WaterAnimation, WaterTarget,
};
use ss2_render_api::particles::ParticleBlend;
use ss2_render_api::scene_data::{
    AlphaMode, BlendLayers, CubeFace, HeightMap, LayeredMaterial, MaterialData, MaterialLayer,
    MaterialPass, MeshData, MeshVertex, NormalMappedMaterial, PassProgram, ReflectionMaterial,
    RefractionMaterial, SceneLight, SceneLightKind, ShadeMaterial, ShadowMap, SpecularMaterial,
    TexelFormat, TextureData, TiledTexture, WaterMaterial,
};
use ss2_render_api::skinning::{BoneTransform, SkeletonData};
use ss2_vfs::{Vfs, VfsPath};

use crate::scene::{
    Attachment, BloomVolume, CollisionData, CollisionSurfaces, HazeVolume, Instance, LevelScene,
    LoadProgress, LoadStage, Lods, ModelCull, ModelData, ModelPart, OwnHulls, SkeletalAnimation,
    SkinnedInstance, SkinnedModelData, SkyData, SpawnPoint,
};
use frame::Frame;
use lightmap::LightStream;

/// How to load a level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadOptions {
    /// The largest texture side kept: larger textures drop their top mip levels (or are halved,
    /// for uncompressed ones) until both sides fit. 0 counts as 1.
    pub max_texture_size: u32,
    /// The crumbs level the player chose, one of the original's five (0 none to 4 maximum, a higher number counts as 4), or
    /// `None` for what the install's `Sam2.ini` says.
    pub crumbs_level: Option<u8>,
}

impl Default for LoadOptions {
    /// 2048 texels, the largest side of most of the game's textures.
    fn default() -> Self {
        Self {
            max_texture_size: 2048,
            crumbs_level: None,
        }
    }
}

/// The number set for `name` in one of the game's settings files of `name = value;` lines (the last one wins).
pub fn ini_number(text: &str, name: &str) -> Option<f32> {
    text.lines().rev().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == name).then(|| value.trim().trim_end_matches(';').trim().parse().ok())?
    })
}

/// Blend type that disables blending (`mtr.md`, "The blend mechanism").
const BLEND_NONE: u32 = 0x1F4;

/// How the lightmaps of one load went: how many placements and models were lit, and why the
/// others were not (module docs, "Lightmaps").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LightmapReport {
    /// Static models of the world with an oven modifier (lit placements).
    pub lit_placements: usize,
    /// Placements that got a lightmap ([`Instance::lightmap`] or [`crate::scene::SkinnedInstance::lightmap`]).
    pub lightmapped: usize,
    /// Lit placements left unlit because their model has no lightmap UVs (no triangle to light): static or animated
    /// alike, since both get lightmap UVs from the same chosen stream (T04-047).
    pub unlit_no_uvs: usize,
    /// Lit placements left unlit because their lightmap could not be read or converted: static or animated alike.
    pub unlit_texture: usize,
    /// Lit placements drawn animated, left unlit for a reason that is neither of the above (module docs, "Animated
    /// models"; RFC 0013 amendment 10). Before T04-047 the skinned pipeline had no lightmap at all, so every lit
    /// animated placement counted here; now its model's parts get lightmap UVs exactly as a static build's would
    /// (`skin::skinned_parts`'s `lightmap_stream`), so a lit animated placement is lightmapped or counted by
    /// `unlit_no_uvs`/`unlit_texture` like a static one, and this field has stayed 0 in every level measured so far.
    pub unlit_animated: usize,
    /// Lit placements that are not in the scene at all (their model is missing or broken, or
    /// the placement is unusable).
    pub dropped: usize,
    /// Distinct loaded models that some lit placement uses.
    pub lit_models: usize,
    /// Of those, models whose lightmap stream has the oven modifier's UV map name.
    pub by_name: usize,
    /// Lit models without that name, by the position of the stream guessed from the layout.
    pub guessed: BTreeMap<usize, usize>,
    /// Lit models without the name or a stream to guess: their lightmap is read at the vertices' positions, as the
    /// original reads a UV map a mesh lacks (T04-181; the bonsai of `3_4` and `3_5`).
    pub at_positions: usize,
    /// Lit models with no drawn triangle: no lightmap UVs.
    pub none_in_range: usize,
}

/// Load the level whose world is `wld`, reporting progress through `progress`.
///
/// # Errors
/// Only when the `.wld` itself cannot be read or parsed; everything else that fails is recorded
/// in [`LevelScene::skipped`]. The result passes [`LevelScene::validate`].
pub fn load_level(
    vfs: &dyn Vfs,
    wld: &VfsPath,
    options: &LoadOptions,
    progress: &mut dyn FnMut(LoadProgress),
) -> Result<LevelScene> {
    load_level_with_report(vfs, wld, options, progress).map(|(scene, _)| scene)
}

/// [`load_level`], also saying how the lightmaps went.
///
/// # Errors
/// As [`load_level`].
pub fn load_level_with_report(
    vfs: &dyn Vfs,
    wld: &VfsPath,
    options: &LoadOptions,
    progress: &mut dyn FnMut(LoadProgress),
) -> Result<(LevelScene, LightmapReport)> {
    let report = |progress: &mut dyn FnMut(LoadProgress), stage, done: usize, total: usize| {
        let n = |x: usize| u32::try_from(x).unwrap_or(u32::MAX);
        progress(LoadProgress {
            stage,
            done: n(done),
            total: n(total),
        });
    };
    report(progress, LoadStage::World, 0, 1);
    let world = World::from_bytes(&vfs.read(wld)?)?;
    report(progress, LoadStage::World, 1, 1);
    Ok(scene_of_world(vfs, wld, &world, options, progress))
}

/// [`load_level`] of a world already read (T02-045), for a caller that reads other things from the same
/// decoded file. `wld` is the path `world` was read from: it names the models stored in the world.
/// [`LoadStage::World`] is the caller's to report.
pub fn load_level_from_world(
    vfs: &dyn Vfs,
    wld: &VfsPath,
    world: &World,
    options: &LoadOptions,
    progress: &mut dyn FnMut(LoadProgress),
) -> LevelScene {
    scene_of_world(vfs, wld, world, options, progress).0
}

/// A model loaded on its own, outside any `.wld` placement (T04-049: the player's view-model weapon loads its
/// `.mdl` straight from its weapon parameters file). Unlike [`LevelScene`], which shares one material and texture
/// table across everything a world places, this is one model's own, so `model.parts`' and `skinned`'s material
/// indices index `materials` here, and `materials`' texture indices index `textures` here.
#[derive(Clone, Debug, PartialEq)]
pub struct StandaloneModel {
    /// The model drawn as plain batches (used when `skinned` is `None`).
    pub model: ModelData,
    /// The model drawn animated (module docs, "Animated models"), when its skeleton, skinned surfaces and
    /// animations allow it; `None` draws `model` static instead.
    pub skinned: Option<SkinnedModelData>,
    /// The materials `model.parts`' and `skinned`'s parts' `material` indices name.
    pub materials: Vec<MaterialData>,
    /// The textures `materials`' `base_texture` indices name.
    pub textures: Vec<TextureData>,
    /// Problems that did not stop the load (a left-out part, a texture or `.mtr` that could not be read, ...).
    pub skipped: Vec<String>,
}

/// Read and build the `.mdl` at `path` on its own (T04-049): the same build a `.wld` placement of it would get
/// (`Loader::model`, animated when the model allows it), but with its own material and texture tables rather
/// than sharing a whole level's. Used for a model that is never placed in a world Ã¢â‚¬â€ a weapon's (or any other
/// object's) first-person view-model.
///
/// # Errors
/// When the file cannot be read or parsed, or its mesh cannot be built; what a `.wld` placement of the same model
/// would instead record in [`LevelScene::skipped`] and carry on from, raised here since there is no level to carry
/// on loading.
pub fn load_standalone_model(
    vfs: &dyn Vfs,
    path: &VfsPath,
    options: &LoadOptions,
) -> Result<StandaloneModel> {
    let mut loader = Loader::new(vfs);
    let built = loader
        .model(path, false, UNLIT)
        .map_err(|e| Error::invalid("standalone model", format!("{}: {e}", path.as_str())))?;
    let textures = loader.textures(options);
    Ok(StandaloneModel {
        model: built.model,
        skinned: built.skinned,
        materials: loader.materials,
        textures,
        skipped: loader.skipped,
    })
}

/// A material file read on its own, for whoever lays it over models that have materials of their own (T04-164: what a
/// power-up does to the player's look). Its passes' texture indices index `textures` here.
#[derive(Clone, Debug, PartialEq)]
pub struct StandaloneMaterial {
    /// The file's configs as passes, in their order, the first of them drawn in place of a surface of the wearer's own
    /// ([`MaterialPass::replaces_base`]).
    pub material: MaterialData,
    /// The textures its passes name.
    pub textures: Vec<TextureData>,
    /// Problems that did not stop the load (a texture that could not be read, ...).
    pub skipped: Vec<String>,
}

/// Read the `.mtr` at `path` on its own. Its configs are drawn on the coordinates of whatever wears it, so those that
/// ask for others are read on the first ones.
///
/// # Errors
/// When the file cannot be read or parsed, or nothing of it is drawn.
pub fn load_standalone_material(
    vfs: &dyn Vfs,
    path: &VfsPath,
    options: &LoadOptions,
) -> Result<StandaloneMaterial> {
    let mut loader = Loader::new(vfs);
    let bad = |why: String| Error::invalid("standalone material", format!("{path}: {why}"));
    let Some(preset) = loader.mtr(path.as_str(), path.as_str()) else {
        return Err(bad(loader.skipped.join("; ")));
    };
    let mut material: Option<MaterialData> = None;
    for part in loader.over(preset.configs) {
        let part = loader.materials[part.material as usize].clone();
        match &mut material {
            None => material = Some(part),
            Some(first) => first
                .passes
                .extend(part.passes.into_iter().map(|pass| MaterialPass {
                    replaces_base: false,
                    ..pass
                })),
        }
    }
    let material = material.ok_or_else(|| bad("nothing of it is drawn".to_owned()))?;
    Ok(StandaloneMaterial {
        textures: loader.textures(options),
        material,
        skipped: loader.skipped,
    })
}

/// The animations of the model file `path`, bound to its skeleton as [`load_standalone_model`] binds them, without
/// building its meshes or reading its materials and textures (T09-859): for who only asks which clips there are and
/// how long they last. Empty when the model has no skeleton or nothing binds to it. What moves the shapes of its meshes
/// is not in them.
///
/// # Errors
/// When the model cannot be read or parsed.
pub fn load_model_animations(vfs: &dyn Vfs, path: &VfsPath) -> Result<Vec<SkeletalAnimation>> {
    let bytes = vfs.read(path)?;
    let model = Model::from_bytes(&bytes)
        .map_err(|e| Error::invalid("model", format!("{}: {e}", path.as_str())))?;
    Ok(Loader::new(vfs)
        .animations(path.as_str(), &model, [])
        .map(|(_, animations, _)| animations)
        .unwrap_or_default())
}

/// The models stored in the world file `wld` itself as the objects `objects`, each built as
/// [`load_standalone_model`] builds a file's (T09-154: the models of props, which the level's
/// own placements do not include), static and without collision. One that cannot be read or
/// built is left out.
///
/// # Errors
/// When the world file cannot be read or decoded.
pub fn load_world_models(
    vfs: &dyn Vfs,
    wld: &VfsPath,
    objects: &[u32],
    options: &LoadOptions,
) -> Result<Vec<(u32, StandaloneModel)>> {
    let bytes = vfs.read(wld)?;
    let bad = |e: ss2_meta::Error| Error::invalid("world model", e.to_string());
    let container = ss2_meta::Container::parse(&bytes).map_err(bad)?;
    let decoded = container.decode_objects().map_err(bad)?;
    let mut out = Vec::new();
    for &object in objects {
        let mut loader = Loader::new(vfs);
        let name = format!("{}#{object}", wld.as_str());
        let Ok(model) = ss2_format_mdl::Model::from_object(&container, &decoded, object) else {
            continue;
        };
        let Ok(built) = loader.model_parts(&name, &model, &[], false, UNLIT, false) else {
            continue;
        };
        let textures = loader.textures(options);
        out.push((
            object,
            StandaloneModel {
                model: built.model,
                skinned: None,
                materials: loader.materials,
                textures,
                skipped: loader.skipped,
            },
        ));
    }
    Ok(out)
}

impl LevelScene {
    /// Add the `.mdl` at `path`, with its collision, as one more movable static placement of
    /// entity `entity` (its serial) at `transform`: what stands there once the model the level
    /// places has broken (RFC 0013, amendment 13). It is drawn without a lightmap.
    ///
    /// # Errors
    /// As [`load_standalone_model`].
    pub fn add_movable_model(
        &mut self,
        vfs: &dyn Vfs,
        path: &VfsPath,
        options: &LoadOptions,
        transform: Transform,
        entity: u32,
    ) -> Result<()> {
        let mut read = SubstituteModels::read(vfs, std::slice::from_ref(path), options);
        self.add_movable_substitute(&mut read, path, transform, entity)
    }

    /// [`Self::add_movable_model`] of a model that was read already for this scene: the first placement of it brings it
    /// into the scene, and those after it stand on the same one (T02-049).
    ///
    /// # Errors
    /// When the model could not be read, or was not asked for.
    pub fn add_movable_substitute(
        &mut self,
        models: &mut SubstituteModels,
        path: &VfsPath,
        transform: Transform,
        entity: u32,
    ) -> Result<()> {
        let unread = |why: &str| Error::invalid("substitute model", why.to_owned());
        let substitute = models.0.get_mut(path).ok_or_else(|| unread("not read"))?;
        let model = match substitute {
            Substitute::InScene(model) => *model,
            Substitute::Read(alone) => {
                let added = self.append(alone.clone()).pop();
                let model = added.unwrap_or_else(|| Err(unread("not read")))?;
                *substitute = Substitute::InScene(model);
                model
            }
        };
        let collidable = self
            .models
            .get(model as usize)
            .is_some_and(|m| m.collision.is_some());
        self.movable.instances.push(Instance {
            model,
            transform,
            collidable,
            lightmap: None,
            entity: Some(entity),
            materials: None,
            casts_shadow: false,
            cull: Default::default(),
        });
        Ok(())
    }

    /// Add the `.mdl` files at `paths`, with their collision, to [`LevelScene::models`] without
    /// placing them (RFC 0013, amendment 21): what breakable placements turn into. One loader reads
    /// them all, so they share their textures. Returns each one's place in the models, in order.
    pub fn add_models(
        &mut self,
        vfs: &dyn Vfs,
        paths: &[VfsPath],
        options: &LoadOptions,
    ) -> Vec<Result<u32>> {
        self.append(Apart::read(vfs, paths, options, &|_| false))
    }

    /// [`Self::add_models`] that also keeps the animated build of every model `moves` is true for, in
    /// [`LevelScene::skinned_models`] and not placed there either (RFC 0013, amendment 71). It has the materials and the
    /// textures of the still one. The second number of each is its place there: `None` for a model that was not asked for,
    /// that has no animated build, or that holds other models (those are only drawn on the still one).
    pub fn add_moving_models(
        &mut self,
        vfs: &dyn Vfs,
        paths: &[VfsPath],
        options: &LoadOptions,
        moves: &dyn Fn(&VfsPath) -> bool,
    ) -> Vec<Result<(u32, Option<u32>)>> {
        self.append_moving(Apart::read(vfs, paths, options, moves))
    }

    /// Put what was read apart behind what the scene has.
    fn append(&mut self, apart: Apart) -> Vec<Result<u32>> {
        let added = self.append_moving(apart).into_iter();
        added.map(|model| model.map(|(still, _)| still)).collect()
    }

    /// [`Self::append`], with the places of the animated builds.
    fn append_moving(&mut self, apart: Apart) -> Vec<Result<(u32, Option<u32>)>> {
        let index = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let (first_texture, first_material) =
            (index(self.textures.len()), index(self.materials.len()));
        self.textures.extend(apart.textures);
        self.materials.extend(
            apart
                .materials
                .into_iter()
                .map(|m| with_textures_from(m, first_texture)),
        );
        self.skipped.extend(apart.skipped);
        apart
            .models
            .into_iter()
            .zip(apart.moving)
            .map(|(model, moving)| {
                let mut model = model.map_err(|e| Error::invalid("substitute model", e))?;
                // T09-907: those of the coarser levels of detail too.
                let coarser = model.lods.coarser.iter_mut().flatten();
                for part in model.parts.iter_mut().chain(coarser) {
                    part.material += first_material;
                }
                self.models.push(model);
                let moving = moving.map(|mut moving| {
                    let coarser = moving.lods.coarser.iter_mut().flatten();
                    for part in moving.parts.iter_mut().chain(coarser) {
                        part.material += first_material;
                    }
                    // What it collides with is the still one's.
                    moving.collision = None;
                    self.skinned_models.push(moving);
                    index(self.skinned_models.len() - 1)
                });
                Ok((index(self.models.len() - 1), moving))
            })
            .collect()
    }
}

/// Models with the materials and textures they use, whose numbers count from 0 ([`LevelScene::add_models`]).
#[derive(Clone, Debug)]
struct Apart {
    /// Each model asked for, or why it could not be built.
    models: Vec<std::result::Result<ModelData, String>>,
    /// The animated build of each, for those it was asked for.
    moving: Vec<Option<SkinnedModelData>>,
    materials: Vec<MaterialData>,
    textures: Vec<TextureData>,
    skipped: Vec<String>,
}

impl Apart {
    fn read(
        vfs: &dyn Vfs,
        paths: &[VfsPath],
        options: &LoadOptions,
        moves: &dyn Fn(&VfsPath) -> bool,
    ) -> Self {
        let mut loader = Loader::new(vfs);
        let mut models = Vec::with_capacity(paths.len());
        let mut moving = Vec::with_capacity(paths.len());
        let read = |path: &VfsPath| ReadModel::read(vfs, path);
        in_order(paths, MODELS_AHEAD, read, |path, read| {
            let built = read.and_then(|read| loader.model_read(path, &read, true, UNLIT));
            let (model, animated) = match built {
                Ok(built) => (Ok(built.model), built.skinned),
                Err(e) => (Err(format!("{}: {e}", path.as_str())), None),
            };
            let bare = |m: &SkinnedModelData| m.attachments.iter().all(|a| a.model.is_none());
            moving.push(animated.filter(|m| moves(path) && bare(m)));
            models.push(model);
        });
        let textures = loader.textures(options);
        Self {
            models,
            moving,
            materials: loader.materials,
            textures,
            skipped: loader.skipped,
        }
    }
}

/// Models read once to be placed in one scene as often as it needs them ([`LevelScene::add_movable_substitute`],
/// T02-048): a late level places a tree a hundred times that turns into the same model when it breaks.
#[derive(Clone, Debug)]
pub struct SubstituteModels(BTreeMap<VfsPath, Substitute>);

/// One of the [`SubstituteModels`].
#[derive(Clone, Debug)]
enum Substitute {
    /// Not placed yet.
    Read(Apart),
    /// Its place in [`LevelScene::models`].
    InScene(u32),
}

impl SubstituteModels {
    /// Read the `.mdl` files at `paths`, with their collision and their textures, each on its own.
    #[must_use]
    pub fn read(vfs: &dyn Vfs, paths: &[VfsPath], options: &LoadOptions) -> Self {
        let mut paths = paths.to_vec();
        paths.sort_unstable();
        paths.dedup();
        let mut models = BTreeMap::new();
        let read =
            |path: &VfsPath| Apart::read(vfs, std::slice::from_ref(path), options, &|_| false);
        in_order(&paths, KEPT, read, |path, apart| {
            models.insert(path.clone(), Substitute::Read(apart));
        });
        Self(models)
    }
}

/// `material` with every texture it names moved on by `first` places.
fn with_textures_from(mut material: MaterialData, first: u32) -> MaterialData {
    let layer = |l: &mut Option<MaterialLayer>| {
        if let Some(l) = l {
            l.texture += first;
        }
    };
    material.base_texture = material.base_texture.map(|t| t + first);
    if let Some(m) = &mut material.layered {
        m.mask += first;
        m.layers.iter_mut().chain(&mut m.shades).for_each(layer);
    }
    if let Some(m) = &mut material.water {
        m.reflection += first;
        layer(&mut m.bump);
        layer(&mut m.mask);
    }
    if let Some(m) = &mut material.shade {
        m.shades.iter_mut().for_each(layer);
        layer(&mut m.add);
    }
    if let Some(m) = &mut material.refraction {
        layer(&mut m.bump);
        layer(&mut m.mask);
    }
    let tiled = |t: &mut Option<TiledTexture>| {
        if let Some(t) = t {
            t.texture += first;
        }
    };
    for pass in &mut material.passes {
        pass.texture = pass.texture.map(|t| t + first);
        match &mut pass.program {
            PassProgram::Shade(m) => {
                m.shades.iter_mut().for_each(layer);
                layer(&mut m.add);
            }
            PassProgram::Specular(m) => {
                tiled(&mut m.detail);
                tiled(&mut m.shade);
            }
            PassProgram::Reflection(m) => {
                m.cube = m.cube.map(|t| t + first);
                tiled(&mut m.bump);
                tiled(&mut m.shade);
                if let Some(h) = &mut m.height {
                    h.texture += first;
                }
            }
            PassProgram::NormalMapped(m) => {
                tiled(&mut m.normal);
                if let Some(h) = &mut m.height {
                    h.texture += first;
                }
            }
        }
    }
    material
}

/// The model at `path` built static as [`load_standalone_model`] builds it, with the triangles that the
/// bone named `bone` of its skeleton moves parted from the rest (T09-145: a model whose parts a
/// mechanism moves apart, like a hanging platform's slab and its bracket). The returned model holds
/// the rest; the list holds the bone's parts, whose material indices name the same `materials`.
/// Both are in the model's own space at the bind pose.
///
/// # Errors
/// As [`load_standalone_model`], and when the model has no skeleton with a bone of that name or no
/// triangle follows it.
pub fn load_model_parted_by_bone(
    vfs: &dyn Vfs,
    path: &VfsPath,
    bone: &str,
    options: &LoadOptions,
) -> Result<(StandaloneModel, Vec<ModelPart>)> {
    let mut loader = Loader::new(vfs);
    let invalid = |e: String| Error::invalid("parted model", format!("{}: {e}", path.as_str()));
    let (rest, moved) = loader.parted(path, bone).map_err(invalid)?;
    let textures = loader.textures(options);
    let model = StandaloneModel {
        model: ModelData {
            lods: Default::default(),
            cull: None,
            fade_distance: 0.0,
            name: path.as_str().to_string(),
            parts: rest,
            collision: None,
        },
        skinned: None,
        materials: loader.materials,
        textures,
        skipped: loader.skipped,
    };
    Ok((model, moved))
}

/// Where a model comes from: one key per distinct model of a load.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ModelKey {
    /// An external `.mdl` file.
    File(VfsPath),
    /// A `CModelConfiguration` stored in the world (its object id).
    Embedded(u32),
}

/// The rest of [`load_level_with_report`], once the world is read.
fn scene_of_world(
    vfs: &dyn Vfs,
    wld: &VfsPath,
    world: &World,
    options: &LoadOptions,
    progress: &mut dyn FnMut(LoadProgress),
) -> (LevelScene, LightmapReport) {
    let report = |progress: &mut dyn FnMut(LoadProgress), stage, done: usize, total: usize| {
        let n = |x: usize| u32::try_from(x).unwrap_or(u32::MAX);
        progress(LoadProgress {
            stage,
            done: n(done),
            total: n(total),
        });
    };
    let mut loader = Loader::new(vfs);
    // The distinct models in order of first use, with how many placements use each, whether any
    // of them has a hull and how many of them are lit.
    let mut model_order: Vec<ModelKey> = Vec::new();
    let mut model_use: BTreeMap<ModelKey, (usize, bool, usize)> = BTreeMap::new();
    // The UV map name of each lit model's first lit placement.
    let mut uv_map_names: BTreeMap<ModelKey, &str> = BTreeMap::new();
    let mut placement_model: Vec<Option<ModelKey>> = Vec::with_capacity(world.static_models.len());
    for m in &world.static_models {
        let path = match &m.model {
            ModelRef::External(raw) => match VfsPath::new(raw) {
                Ok(p) => Some(ModelKey::File(p)),
                Err(e) => {
                    loader.skip(format!(
                        "static model {} ({}): model path `{raw}`: {e}",
                        m.serial, m.name
                    ));
                    None
                }
            },
            ModelRef::Embedded(id) => Some(ModelKey::Embedded(*id)),
        };
        if let Some(p) = &path {
            let entry = model_use.entry(p.clone()).or_insert_with(|| {
                model_order.push(p.clone());
                (0, false, 0)
            });
            entry.0 += 1;
            entry.1 |= m.has_hull;
            entry.2 += usize::from(m.lightmap.is_some());
            if let Some(lm) = &m.lightmap {
                uv_map_names.entry(p.clone()).or_insert(&lm.uv_map.name);
            }
        }
        placement_model.push(path);
    }

    let mut models: Vec<ModelData> = Vec::new();
    let mut model_index: BTreeMap<ModelKey, u32> = BTreeMap::new();
    let mut skinned_models: Vec<SkinnedModelData> = Vec::new();
    let mut skinned_index: BTreeMap<ModelKey, u32> = BTreeMap::new();
    report(progress, LoadStage::Models, 0, model_order.len());
    let mut built_models = 0;
    let read = |key: &ModelKey| match key {
        ModelKey::File(path) => Some(ReadModel::read(vfs, path)),
        ModelKey::Embedded(_) => None,
    };
    in_order(&model_order, MODELS_AHEAD, read, |key, read| {
        let (uses, collide, placements) = model_use[key];
        let lit = Lit {
            placements,
            uv_map: uv_map_names.get(key).copied().unwrap_or_default(),
        };
        let (label, built) = match key {
            ModelKey::File(path) => (
                format!("`{}`", path.as_str()),
                read.unwrap_or_else(|| ReadModel::read(vfs, path))
                    .and_then(|read| loader.model_read(path, &read, collide, lit)),
            ),
            ModelKey::Embedded(id) => {
                let name = format!("{}#{id}", wld.as_str());
                let built = match world.embedded_model(*id).map(|e| &e.model) {
                    // A model stored in the world names its bones through the world's
                    // identifier table, so it is drawn static (module docs, "Animated models").
                    Some(Ok(model)) => loader.model_parts(&name, model, &[], collide, lit, false),
                    Some(Err(why)) => Err(why.clone()),
                    None => Err("the world did not read it".to_string()),
                };
                (format!("`{name}` (embedded model {id})"), built)
            }
        };
        match built {
            Ok(Built {
                skinned: Some(skinned),
                ..
            }) => {
                skinned_index.insert(key.clone(), index_u32(skinned_models.len()));
                skinned_models.push(skinned);
            }
            Ok(Built { model, .. }) => {
                model_index.insert(key.clone(), index_u32(models.len()));
                models.push(model);
            }
            Err(why) => loader.skip(format!(
                "model {label}: {why} ({uses} placement{} left out)",
                if uses == 1 { "" } else { "s" }
            )),
        }
        built_models += 1;
        report(progress, LoadStage::Models, built_models, model_order.len());
    });

    loader.report.lit_placements = world
        .static_models
        .iter()
        .filter(|m| m.lightmap.is_some())
        .count();
    let mut instances = Vec::new();
    let mut skinned_instances = Vec::new();
    // The static model of each instance, for its lightmap.
    let mut instance_source = Vec::new();
    // Same, for each skinned instance (T04-047).
    let mut skinned_instance_source = Vec::new();
    let mut own_hulls = std::collections::BTreeMap::new();
    for (m, path) in world.static_models.iter().zip(&placement_model) {
        let skinned = path.as_ref().and_then(|p| skinned_index.get(p)).copied();
        let Some(model) = path
            .as_ref()
            .and_then(|p| model_index.get(p))
            .copied()
            .or(skinned)
        else {
            continue;
        };
        let rotation = m.rotation;
        let length = rotation.length();
        if !(length.is_finite() && length > 1e-6 && m.translation.is_finite())
            || !m.scale.is_finite()
            || m.scale.abs().min_element() == 0.0
        {
            loader.skip(format!(
                "static model {} ({}): unusable placement {:?} {} scale {}",
                m.serial, m.name, m.rotation, m.translation, m.scale
            ));
            continue;
        }
        let transform = Transform {
            translation: m.translation,
            rotation: rotation / length,
            scale: m.scale,
        };
        // Hulls of the entity's own stand for its model's collision mesh (T09-139).
        let mesh = if skinned.is_some() {
            skinned_models[model as usize].collision.as_ref()
        } else {
            models[model as usize].collision.as_ref()
        };
        let mut collides = mesh.is_some();
        if let Some(own) = crate::own_hulls::collision(&m.hulls, transform.matrix(), mesh) {
            let own = OwnHulls {
                animated: skinned.is_some(),
                model,
                collision: own,
            };
            own_hulls.insert(m.serial, own);
            collides = true;
        }
        if skinned.is_some() {
            skinned_instances.push(SkinnedInstance {
                model,
                transform,
                collidable: m.has_hull && collides,
                // Its own player (T04-048), playing what the level says for this placement (T09-275).
                animation: skin::placed_player(
                    &skinned_models[model as usize],
                    &m.configured_animation,
                    &m.animation,
                ),
                // Set after the textures, below, exactly like a static placement's (T04-047).
                lightmap: None,
                entity: Some(m.serial),
                materials: None,
            });
            skinned_instance_source.push(m);
            continue;
        }
        instances.push(Instance {
            model,
            transform,
            collidable: m.has_hull && collides,
            // Set after the textures, below.
            lightmap: None,
            entity: Some(m.serial),
            materials: None,
            casts_shadow: m.casts_shadow,
            cull: placement_cull(m),
        });
        instance_source.push(m);
    }

    // T04-077: what each placement hands down to its model's materials (its instance's modifier list), before the
    // textures are read: a material it changes may name another texture.
    let mut material_sets: Vec<Vec<u32>> = Vec::new();
    let mut sets_by_frame = BTreeMap::new();
    for (instance, m) in instances.iter_mut().zip(&instance_source) {
        // T04-158: the coarser levels of detail take what the placement hands down too, or a house changes colour at the
        // distance the level of detail changes.
        let own = models[instance.model as usize].materials_in_all_levels();
        instance.materials = placement_set(
            &mut loader,
            (&mut material_sets, &mut sets_by_frame),
            (false, instance.model),
            &own,
            &m.modifiers,
        );
    }
    for (instance, m) in skinned_instances.iter_mut().zip(&skinned_instance_source) {
        let own: Vec<u32> = skinned_models[instance.model as usize]
            .parts
            .iter()
            .map(|p| p.material)
            .collect();
        instance.materials = placement_set(
            &mut loader,
            (&mut material_sets, &mut sets_by_frame),
            (true, instance.model),
            &own,
            &m.modifiers,
        );
    }

    // T04-064: the models of the ground crumbs, each once (a model also placed as a static model is shared), before
    // the textures are read; `crumb_models[field][bag][kind]` is the scene model of each kind.
    let mut crumb_models: Vec<Vec<Vec<Option<u32>>>> = Vec::with_capacity(world.crumbs.len());
    for field in &world.crumbs {
        let mut bags = Vec::with_capacity(field.bags.len());
        for bag in &field.bags {
            let mut kinds = Vec::with_capacity(bag.kinds.len());
            for kind in &bag.kinds {
                let Some(raw) = &kind.model else {
                    kinds.push(None);
                    continue;
                };
                let path = match VfsPath::new(raw) {
                    Ok(p) => p,
                    Err(e) => {
                        loader.skip(format!("crumbs {}: model path `{raw}`: {e}", field.serial));
                        kinds.push(None);
                        continue;
                    }
                };
                let key = ModelKey::File(path.clone());
                if let Some(index) = model_index.get(&key) {
                    kinds.push(Some(*index));
                    continue;
                }
                let built = loader
                    .vfs
                    .read(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|bytes| {
                        let model = Model::from_bytes(&bytes).map_err(|e| e.to_string())?;
                        loader.model_parts(
                            path.as_str(),
                            &model,
                            &file_idents(&bytes),
                            false,
                            UNLIT,
                            false,
                        )
                    });
                match built {
                    Ok(built) => {
                        let index = index_u32(models.len());
                        models.push(built.model);
                        model_index.insert(key, index);
                        kinds.push(Some(index));
                    }
                    Err(why) => {
                        loader.skip(format!("crumbs {}: model `{raw}`: {why}", field.serial));
                        kinds.push(None);
                    }
                }
            }
            bags.push(kinds);
        }
        crumb_models.push(bags);
    }
    let radius: Vec<f32> = models
        .iter()
        .map(|m| {
            m.parts
                .iter()
                .filter_map(|p| p.mesh.bounds())
                .map(|b| b.min.abs().max(b.max.abs()).length())
                .fold(0.0, f32::max)
        })
        .collect();
    let mut crumbs = Vec::with_capacity(world.crumbs.len());
    let settings = crumbs::CrumbSettings::chosen(options.crumbs_level, vfs);
    let shown = crumb_models
        .iter()
        .take(if settings.rendering { usize::MAX } else { 0 });
    for (field, models) in world.crumbs.iter().zip(shown) {
        match crumbs::scatter(field, &settings, models, &radius) {
            Ok(f) => crumbs.push(f),
            Err(why) => loader.skip(format!(
                "crumbs {} ({}): not scattered: {why}",
                field.serial, field.name
            )),
        }
    }

    // The flares' images are read with the other textures, too.
    let sky_viewer = world.sky.as_ref().map(flares::sky_viewer);
    let (flares, flare_parents) = flares::flares(&mut loader, &world.flares, sky_viewer);

    // The sky's faces are read with the other textures; a face whose image needs turning gets
    // its own turned copy after them.
    let mut sky_faces: Vec<(CubeFace, u32, sky::Turn)> = Vec::new();
    if let Some(s) = &world.sky {
        for face in SkyFace::ALL {
            let Some(raw) = s.face(face) else { continue };
            let path = match VfsPath::new(raw) {
                Ok(p) => p,
                Err(e) => {
                    loader.skip(format!("sky {face:?} face: texture path `{raw}`: {e}"));
                    continue;
                }
            };
            let (cube, right, down) = sky::game_face(face);
            let Some(turn) = sky::turn(right, down, cube.basis()) else {
                loader.skip(format!("sky {face:?} face: no turn into {cube:?}"));
                continue;
            };
            sky_faces.push((cube, loader.texture_id(path), turn));
        }
    }

    let total = loader.texture_paths.len();
    report(progress, LoadStage::Textures, 0, total);
    let mut textures = Vec::with_capacity(total);
    loader.read_textures(options.max_texture_size, |texture| {
        textures.push(texture);
        report(progress, LoadStage::Textures, textures.len(), total);
    });

    // Each lit placement's own lightmap, after the file textures.
    for (instance, m) in instances.iter_mut().zip(&instance_source) {
        let Some(lm) = &m.lightmap else { continue };
        let model = &models[instance.model as usize];
        if model.parts.iter().any(|p| p.mesh.lightmap_uvs.is_none()) {
            loader.report.unlit_no_uvs += 1;
            continue;
        }
        match lm
            .texture
            .as_ref()
            .map_err(String::clone)
            .and_then(|t| texture_data(t, options.max_texture_size))
        {
            Ok(data) => {
                textures.push(data);
                instance.lightmap = Some(index_u32(textures.len() - 1));
                loader.report.lightmapped += 1;
            }
            Err(why) => {
                loader.report.unlit_texture += 1;
                loader.skip(format!(
                    "static model {} ({}): lightmap (oven modifier {}): {why} (drawn unlit)",
                    m.serial, m.name, lm.modifier
                ));
            }
        }
    }
    // An animated placement's own lightmap (T04-047): the same rule as a static placement's.
    for (instance, m) in skinned_instances.iter_mut().zip(&skinned_instance_source) {
        let Some(lm) = &m.lightmap else { continue };
        let model = &skinned_models[instance.model as usize];
        if model.parts.iter().any(|p| p.mesh.lightmap_uvs.is_none()) {
            loader.report.unlit_no_uvs += 1;
            continue;
        }
        match lm
            .texture
            .as_ref()
            .map_err(String::clone)
            .and_then(|t| texture_data(t, options.max_texture_size))
        {
            Ok(data) => {
                textures.push(data);
                instance.lightmap = Some(index_u32(textures.len() - 1));
                loader.report.lightmapped += 1;
            }
            Err(why) => {
                loader.report.unlit_texture += 1;
                loader.skip(format!(
                    "static model {} ({}): lightmap (oven modifier {}): {why} (drawn unlit)",
                    m.serial, m.name, lm.modifier
                ));
            }
        }
    }
    let report = &mut loader.report;
    report.dropped = report.lit_placements
        - report.lightmapped
        - report.unlit_no_uvs
        - report.unlit_texture
        - report.unlit_animated;

    let sky = world.sky.as_ref().map(|s| {
        let mut faces = [None; 6];
        for (cube, id, turn) in sky_faces {
            faces[cube.index()] = Some(if turn == sky::Turn::NONE {
                id
            } else {
                textures.push(sky::orient(textures[id as usize].clone(), turn));
                index_u32(textures.len() - 1)
            });
        }
        let (rotation, size, viewer_height) = sky_placement(s, &mut loader.skipped);
        let (wall_depth, wall_v) = sky_walls(
            s.flag_4,
            faces[0..6]
                .iter()
                .flatten()
                .next()
                .map(|&t| &textures[t as usize]),
        );
        SkyData {
            faces,
            tint: sky::tint(s.color),
            rotation,
            // The entity's size is the cube's edge: the engine draws its faces half of it from the centre (T04-069).
            size: SKY_EXTENT_PER_SIZE * size,
            viewer_height,
            wall_depth,
            wall_v,
        }
    });

    let hazes = world
        .hazes
        .iter()
        .filter_map(|h| haze_volume(h, &mut loader.skipped))
        .collect();
    let blooms = world
        .blooms
        .iter()
        .filter_map(|b| bloom_volume(b, &mut loader.skipped))
        .collect();
    let lights = world
        .lights
        .iter()
        .filter_map(|l| scene_light(l, &mut loader.skipped))
        .collect();

    let spawns = start_markers(world)
        .into_iter()
        .filter_map(|marker| loader.spawn(marker))
        .collect();

    let name = wld
        .file_name()
        .map(|n| n.rsplit_once('.').map_or(n, |(stem, _)| stem))
        .unwrap_or_default()
        .to_string();
    let vis_boxes = world
        .vis_boxes
        .iter()
        .map(|b| ss2_render_api::model_cull::VisBox {
            rotation: b.rotation,
            center: b.translation,
            half: b.size * 0.5,
            cull: b.cull_distance,
            parent: b.parent,
        })
        .collect();
    let vis_members = world
        .static_models
        .iter()
        .filter_map(|m| Some((m.serial, m.vis_box?)))
        .collect();
    let vis_flares = world
        .flares
        .iter()
        .filter_map(|f| Some((f.translation, f.vis_box?)))
        .collect();
    let vis_effects = world.vis_effects.iter().copied().collect();
    let vis_things = world.vis_things.iter().copied().collect();
    let scene = LevelScene {
        vis_effects,
        vis_things,
        vis_boxes,
        vis_members,
        vis_flares,
        hazes,
        blooms,
        flares,
        flare_parents,
        name,
        gravity: if world.gravity.is_finite() {
            world.gravity
        } else {
            loader.skip(format!(
                "gravity {} is not finite, using (0, -30, 0)",
                world.gravity
            ));
            Vec3::new(0.0, -30.0, 0.0)
        },
        models,
        materials: loader.materials,
        textures,
        instances,
        spawns,
        skipped: loader.skipped,
        sky,
        sky_viewer,
        skinned_models,
        skinned_instances,
        movable: crate::scene::MovablePlacements::default(),
        breakables: Vec::new(),
        crumbs,
        lights,
        material_sets,
        own_hulls,
    };
    debug_assert!(scene.validate().is_ok(), "{:?}", scene.validate());
    (scene, loader.report)
}

/// The material list made for each model (whether animated, its index) and frame, if any.
type SetsMade = BTreeMap<(bool, u32, String), Option<u32>>;

/// The material list ([`Instance::materials`]) of a placement of `model` (`.0` whether it is an animated model's)
/// whose parts' own materials are `own` and whose instance's modifier list is `modifiers` (T04-077); `None` when it
/// changes none. Placements of one model handing down the same values share one list (`sets`: the lists, and the
/// list already made for each model and frame).
fn placement_set(
    loader: &mut Loader<'_>,
    sets: (&mut Vec<Vec<u32>>, &mut SetsMade),
    model: (bool, u32),
    own: &[u32],
    modifiers: &[ss2_format_mtr::Modifier],
) -> Option<u32> {
    let frame = Frame::of(modifiers);
    // T04-079: an oven alone changes no argument, but a material may rename its lightmap away.
    if frame.is_empty() {
        return None;
    }
    let (lists, made) = sets;
    let key = (model.0, model.1, format!("{frame:?}"));
    if let Some(s) = made.get(&key) {
        return *s;
    }
    let s = loader.placement_materials(own, &frame).map(|set| {
        lists.push(set);
        index_u32(lists.len() - 1)
    });
    made.insert(key, s);
    s
}

/// The scene's copy of one light source (RFC 0013 amendment 19); `None` with a line in `skipped` when its numbers
/// cannot be used. Colours keep their red, green and blue bytes.
fn scene_light(l: &Light, skipped: &mut Vec<String>) -> Option<SceneLight> {
    let length = l.rotation.length();
    let rotation = if length.is_finite() && length > 1e-6 {
        l.rotation / length
    } else {
        skipped.push(format!(
            "light: rotation {:?} cannot be normalised",
            l.rotation
        ));
        return None;
    };
    let kind = match &l.kind {
        LightKind::Directional { min, max, shadow } => SceneLightKind::Directional {
            min: *min,
            max: *max,
            shadow: shadow.as_ref().map(|b| {
                std::sync::Arc::new(ShadowMap {
                    width: b.width,
                    height: b.height,
                    matrix: b.matrix,
                    depths: b.depths.clone(),
                })
            }),
        },
        LightKind::Point {
            hot_spot,
            fall_off,
            cone,
            soft,
        } => SceneLightKind::Point {
            hot_spot: *hot_spot,
            fall_off: *fall_off,
            cone: *cone,
            soft: *soft,
        },
    };
    let light = SceneLight {
        colour: l.color & 0x00ff_ffff,
        ambient: l.ambient & 0x00ff_ffff,
        dark: l.dark,
        intensity: l.intensity,
        rotation,
        position: l.translation,
        kind,
    };
    match light.validate() {
        Ok(()) => Some(light),
        Err(e) => {
            skipped.push(format!("light: {e}"));
            None
        }
    }
}

/// The scene's haze volume of one haze entity (module docs, "Haze"); `None` with a line in
/// `skipped` when its numbers cannot be used.
fn haze_volume(h: &Haze, skipped: &mut Vec<String>) -> Option<HazeVolume> {
    let length = h.rotation.length();
    let rotation = if length.is_finite() && length > 1e-6 {
        h.rotation / length
    } else {
        skipped.push(format!(
            "haze {} ({}): rotation {:?} cannot be normalised, not turned",
            h.serial, h.name, h.rotation
        ));
        Quat::IDENTITY
    };
    if !(h.size.is_finite() && h.size.min_element() > 0.0) || !h.translation.is_finite() {
        skipped.push(format!(
            "haze {} ({}): unusable box, size {} at {}",
            h.serial, h.name, h.size, h.translation
        ));
        return None;
    }
    let centre = rotation.inverse() * h.translation;
    let channel = |shift: u32| ((h.color >> shift) & 0xFF) as f32 / 255.0;
    let volume = HazeVolume {
        min: centre - h.size / 2.0,
        max: centre + h.size / 2.0,
        rotation,
        colour: [
            sky::srgb_to_linear(channel(16)),
            sky::srgb_to_linear(channel(8)),
            sky::srgb_to_linear(channel(0)),
            channel(24),
        ],
        fade_margin: h.fade.max(HazeVolume::MIN_FADE_MARGIN),
        near: h.near,
        far: h.near.max(0.01).max(h.far),
        clip: h.value_10.max(0.0),
    };
    if [h.fade, h.near, h.far, h.value_10]
        .iter()
        .all(|v| v.is_finite())
    {
        Some(volume)
    } else {
        skipped.push(format!(
            "haze {} ({}): fade {}, near {}, far {}, clip {} are not all finite",
            h.serial, h.name, h.fade, h.near, h.far, h.value_10
        ));
        None
    }
}

/// The scene's bloom volume of one bloom entity (module docs, "Bloom"); `None` with a line in
/// `skipped` when its numbers cannot be used.
fn bloom_volume(b: &Bloom, skipped: &mut Vec<String>) -> Option<BloomVolume> {
    let length = b.rotation.length();
    let rotation = if length.is_finite() && length > 1e-6 {
        b.rotation / length
    } else {
        skipped.push(format!(
            "bloom {} ({}): rotation {:?} cannot be normalised, not turned",
            b.serial, b.name, b.rotation
        ));
        Quat::IDENTITY
    };
    if !(b.size.is_finite() && b.size.min_element() > 0.0) || !b.translation.is_finite() {
        skipped.push(format!(
            "bloom {} ({}): unusable box, size {} at {}",
            b.serial, b.name, b.size, b.translation
        ));
        return None;
    }
    let numbers = [b.fade, b.strength, b.ramp, b.blur, b.balance, b.high_pass];
    if !numbers.iter().all(|v| v.is_finite()) {
        skipped.push(format!(
            "bloom {} ({}): fade, strength, ramp, blur, balance, high-pass {numbers:?} are not \
             all finite",
            b.serial, b.name
        ));
        return None;
    }
    let centre = rotation.inverse() * b.translation;
    let channel = |shift: u32| ((b.color >> shift) & 0xFF) as f32 / 255.0;
    Some(BloomVolume {
        min: centre - b.size / 2.0,
        max: centre + b.size / 2.0,
        rotation,
        // As stored: the bloom chain works in the frame's stored values (RFC 0013 amendment 18).
        colour: [channel(16), channel(8), channel(0), channel(24)],
        fade_margin: b.fade.max(0.0).max(HazeVolume::MIN_FADE_MARGIN),
        strength: b.strength.clamp(0.0, 2.0),
        blur: b.blur.clamp(0.0, 8.0),
        balance: b.balance.clamp(0.1, 10.0),
        high_pass: b.high_pass.clamp(0.0, 1.0),
        ramp: b.ramp.clamp(0.0, 2.0),
    })
}

/// The drawn sky cube's half-extent per unit of the entity's size (`environment.md`, "The cube's extent and the
/// background view", T04-069): a size-64 sky has its faces 32 units from its centre, which is what the viewer's height
/// is measured against.
const SKY_EXTENT_PER_SIZE: f32 = 0.5;

/// The placement of the sky cube (`environment.md`, T01-409): the entity's rotation normalised
/// (its position is never used), the entity's size (its edge, not yet halved) and the viewer height
/// as stored. A value that cannot be
/// used is replaced by the unplaced one with a line in `skipped`.
fn sky_placement(s: &Sky, skipped: &mut Vec<String>) -> (Quat, f32, f32) {
    let length = s.rotation.length();
    let rotation = if length.is_finite() && length > 1e-6 {
        s.rotation / length
    } else {
        skipped.push(format!(
            "sky: rotation {:?} cannot be normalised, not turned",
            s.rotation
        ));
        Quat::IDENTITY
    };
    let size = if s.size.is_finite() && s.size > 0.0 {
        s.size
    } else {
        skipped.push(format!(
            "sky: size {} is not positive, using {}",
            s.size,
            SkyData::UNPLACED_SIZE
        ));
        SkyData::UNPLACED_SIZE
    };
    let viewer_height = if s.viewer_y.is_finite() {
        s.viewer_y
    } else {
        skipped.push(format!(
            "sky: viewer height {} is not finite, using 0",
            s.viewer_y
        ));
        0.0
    };
    (rotation, size, viewer_height)
}

/// How far down a sky's ring walls reach and how much of their images they show (T04-074): the record's `.4` is the
/// share of the half-extent the walls go down below the centre (1 for a plain cube, 0: they stop at the centre's
/// height), and their images' vertical coordinate runs from 0 to `(.4 + 1) / 2`, doubled when the image is wider than
/// tall (it already is the upper half; `docs/re/environment.md`, "The cube's extent and the background view").
fn sky_walls(flag_4: f32, image: Option<&TextureData>) -> (f32, f32) {
    let depth = if flag_4.is_finite() {
        flag_4.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let wide = image.is_some_and(|t| t.width > t.height);
    let v = (depth + 1.0) / 2.0 * if wide { 2.0 } else { 1.0 };
    (depth, v.min(1.0))
}

/// The markers the spawn points come from, first the start (`chapter-restore-players.md`
/// sections 2.8 and 2.9): a deathmatch world's spawn markers; otherwise the chapter chain from the
/// world's first chapter; without a chain, the chapters in entity-list order.
fn start_markers(world: &World) -> Vec<&Marker> {
    if !world.spawn_markers.is_empty() {
        return world.spawn_markers.iter().collect();
    }
    let chain = world.chapter_chain();
    if chain.is_empty() {
        world.chapters.iter().collect()
    } else {
        chain.into_iter().map(|i| &world.chapters[i]).collect()
    }
}

/// The heading of a rotation: the angle about +Y of its rotated -Z, 0 when it looks down -Z and
/// positive towards -X. A rotation looking straight up or down has heading 0.
/// The cull distance and fade length a static model's placement carries of its own (T04-024c).
fn placement_cull(m: &ss2_format_wld::StaticModel) -> ss2_render_api::model_cull::PlacementCull {
    ss2_render_api::model_cull::PlacementCull {
        cull: m.cull_distance,
        fade_length: m.fade_length,
    }
}

fn yaw_of(rotation: Quat) -> f32 {
    let forward = rotation * Vec3::NEG_Z;
    if forward.x.abs() < 1e-6 && forward.z.abs() < 1e-6 {
        return 0.0;
    }
    (-forward.x).atan2(-forward.z)
}

/// `n` as a `u32` index (saturating; the scene's own lists never come near the limit).
fn index_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// A material's identity for de-duplication: texture, alpha mode and colour, as bits.
/// The last member tells layered materials apart (their debug text: every number in it is exact).
type MaterialKey = (Option<u32>, u8, u32, [u32; 4], bool, String);

fn material_key(m: &MaterialData) -> MaterialKey {
    let (kind, cutoff) = match m.alpha {
        AlphaMode::Opaque => (0, 0),
        AlphaMode::Mask { cutoff } => (1, cutoff.to_bits()),
        AlphaMode::Blend => (2, 0),
    };
    (
        m.base_texture,
        kind,
        cutoff,
        m.base_color.map(f32::to_bits),
        m.double_sided,
        format!(
            "{:?} {:?} {:?} {:?} {:?} {}",
            m.layered, m.water, m.shade, m.refraction, m.passes, m.drops_lightmap
        ),
    )
}

/// A built model.
struct Built {
    model: ModelData,
    /// The model drawn animated, when it is one (module docs, "Animated models"); its placements
    /// then become skinned instances and `model` is not used.
    skinned: Option<SkinnedModelData>,
    /// The lightmap stream chosen for `model.parts` (`None` without a lit placement or a stream to take); given to
    /// the skinned build too, so a part of `skinned` gets lightmap UVs from the same stream (T04-047).
    lightmap_stream: Option<LightStream>,
}

/// What the lit placements of a model ask of its build.
#[derive(Clone, Copy, Debug)]
struct Lit<'a> {
    /// How many there are.
    placements: usize,
    /// The UV map name of their oven modifier.
    uv_map: &'a str,
}

/// No lit placement: no lightmap UVs.
const UNLIT: Lit<'static> = Lit {
    placements: 0,
    uv_map: "",
};

/// How many models read ahead of the one being built may wait (T02-048): a model as its file has it is larger than what
/// the scene keeps of it, and most are read faster than built.
const MODELS_AHEAD: usize = 8;

/// A model file read and decoded: what building it needs that depends on the file alone.
struct ReadModel {
    model: Model,
    /// The file's identifier table: an embedded mesh's bone palette names its bones through it
    /// (`skin::skinned_parts`).
    idents: Vec<String>,
}

impl ReadModel {
    fn read(vfs: &dyn Vfs, path: &VfsPath) -> std::result::Result<Self, String> {
        let bytes = vfs.read(path).map_err(|e| e.to_string())?;
        Ok(Self {
            model: Model::from_bytes(&bytes).map_err(|e| e.to_string())?,
            idents: file_idents(&bytes),
        })
    }
}

/// How a scene material is built from the preset recorded for it.
#[derive(Clone, Copy, PartialEq)]
enum PresetUse {
    /// [`Loader::material_in`].
    Surface,
    /// The refraction a glass part is drawn with ([`Loader::glass_in`]).
    Glass,
    /// The preset's configs laid over another part of the surface ([`Loader::over_in`]).
    Over,
}

/// What a part of a surface is drawn with, and on which of the surface's UV maps.
#[derive(Clone, Debug, PartialEq)]
struct Drawn {
    /// The scene material.
    material: u32,
    /// The UV map of the part's own coordinates.
    uv_map: Option<u32>,
    /// That of its second ones, when the material reads them ([`ModelPart::mask_uvs`]).
    second: Option<u32>,
    /// That of its third ones, when the material reads them ([`ModelPart::third_uvs`]).
    third: Option<u32>,
    /// The preset's configs that need other coordinates than these: they are drawn as parts of their own, laid over
    /// this one ([`Loader::over`], T04-154).
    rest: Vec<ShaderConfig>,
}

/// The state of one load: what was skipped and the de-duplicated materials and textures.
struct Loader<'a> {
    vfs: &'a dyn Vfs,
    skipped: Vec<String>,
    materials: Vec<MaterialData>,
    material_ids: BTreeMap<MaterialKey, u32>,
    /// The first preset each material was built from with nothing handed down: what a placement's own values are
    /// applied to (T04-077, [`Loader::placement_materials`]), and how it is built from it.
    material_presets: BTreeMap<u32, (Material, PresetUse)>,
    /// Distinct textures in order of first use; read after the models.
    texture_paths: Vec<VfsPath>,
    texture_ids: BTreeMap<VfsPath, u32>,
    /// External `.mtr` files by path (`None`: could not be read, already recorded).
    mtr_cache: BTreeMap<VfsPath, Option<Material>>,
    /// External `.skl` files by path (`None`: could not be read, already recorded).
    skeleton_cache: BTreeMap<VfsPath, Option<Skeleton>>,
    /// External `.ans` files by path (`None`: could not be read, already recorded).
    anim_cache: BTreeMap<VfsPath, Option<AnimSet>>,
    report: LightmapReport,
}

impl<'a> Loader<'a> {
    fn new(vfs: &'a dyn Vfs) -> Self {
        Loader {
            vfs,
            skipped: Vec::new(),
            materials: Vec::new(),
            material_ids: BTreeMap::new(),
            material_presets: BTreeMap::new(),
            texture_paths: Vec::new(),
            texture_ids: BTreeMap::new(),
            mtr_cache: BTreeMap::new(),
            skeleton_cache: BTreeMap::new(),
            anim_cache: BTreeMap::new(),
            report: LightmapReport::default(),
        }
    }

    fn skip(&mut self, line: String) {
        self.skipped.push(line);
    }

    /// Read one model and build its drawable parts (and collision when `collide`; lightmap UVs
    /// when `lit` placements use it).
    fn model(
        &mut self,
        path: &VfsPath,
        collide: bool,
        lit: Lit<'_>,
    ) -> std::result::Result<Built, String> {
        let read = ReadModel::read(self.vfs, path)?;
        self.model_read(path, &read, collide, lit)
    }

    /// [`Self::model`] of a file that was read already.
    fn model_read(
        &mut self,
        path: &VfsPath,
        read: &ReadModel,
        collide: bool,
        lit: Lit<'_>,
    ) -> std::result::Result<Built, String> {
        self.model_parts(path.as_str(), &read.model, &read.idents, collide, lit, true)
    }

    /// Build a read model (from a `.mdl` file or embedded in the world); `name` names it in
    /// [`ModelData::name`] and in messages. With `animate`, a model with a skeleton, skinned
    /// surfaces and animations is also built animated ([`Built::skinned`]); `idents` is the
    /// identifier table of the file `model` was read from, through which an embedded mesh's bone
    /// palette names its bones (an external mesh uses its own file's).
    fn model_parts(
        &mut self,
        name: &str,
        model: &Model,
        idents: &[String],
        collide: bool,
        lit: Lit<'_>,
        animate: bool,
    ) -> std::result::Result<Built, String> {
        match model.mesh() {
            MeshSource::Embedded(mesh) => {
                let lookup = |id| model.material(id);
                let mut built = self.build(name, model, mesh, collide, lit, &lookup)?;
                if animate {
                    built.skinned = self.skinned(
                        name,
                        model,
                        mesh,
                        idents,
                        &lookup,
                        &built.model,
                        built.lightmap_stream.as_ref(),
                    );
                }
                Ok(built)
            }
            MeshSource::External(raw) => {
                let bmf = VfsPath::new(raw).map_err(|e| format!("mesh path `{raw}`: {e}"))?;
                let bytes = self
                    .vfs
                    .read(&bmf)
                    .map_err(|e| format!("mesh `{}`: {e}", bmf.as_str()))?;
                let (mesh, materials, problems, mesh_idents) =
                    read_bmf(&bytes).map_err(|e| format!("mesh `{}`: {e}", bmf.as_str()))?;
                for p in problems {
                    self.skip(format!(
                        "mesh `{}`: {p} (drawn with the grey material)",
                        bmf.as_str()
                    ));
                }
                let lookup = |id: u32| {
                    materials
                        .binary_search_by_key(&id, |m| m.id)
                        .ok()
                        .map(|i| &materials[i])
                };
                let mut built = self.build(name, model, &mesh, collide, lit, &lookup)?;
                if animate {
                    built.skinned = self.skinned(
                        name,
                        model,
                        &mesh,
                        &mesh_idents,
                        &lookup,
                        &built.model,
                        built.lightmap_stream.as_ref(),
                    );
                }
                Ok(built)
            }
            MeshSource::None => Err("the model has no mesh".to_string()),
        }
    }

    /// The parts of the model at `path`, parted into those the bone named `bone` does not move and
    /// those it does ([`load_model_parted_by_bone`]).
    fn parted(
        &mut self,
        path: &VfsPath,
        bone: &str,
    ) -> std::result::Result<(Vec<ModelPart>, Vec<ModelPart>), String> {
        let bytes = self.vfs.read(path).map_err(|e| e.to_string())?;
        let model = Model::from_bytes(&bytes).map_err(|e| e.to_string())?;
        let name = path.as_str();
        match model.mesh() {
            MeshSource::Embedded(mesh) => {
                let idents = file_idents(&bytes);
                self.part_mesh(name, &model, mesh, &idents, &|id| model.material(id), bone)
            }
            MeshSource::External(raw) => {
                let bmf = VfsPath::new(raw).map_err(|e| format!("mesh path `{raw}`: {e}"))?;
                let bytes = self
                    .vfs
                    .read(&bmf)
                    .map_err(|e| format!("mesh `{}`: {e}", bmf.as_str()))?;
                let (mesh, materials, _, idents) =
                    read_bmf(&bytes).map_err(|e| format!("mesh `{}`: {e}", bmf.as_str()))?;
                let lookup = |id: u32| {
                    materials
                        .binary_search_by_key(&id, |m| m.id)
                        .ok()
                        .map(|i| &materials[i])
                };
                self.part_mesh(name, &model, &mesh, &idents, &lookup, bone)
            }
            MeshSource::None => Err("the model has no mesh".to_string()),
        }
    }

    fn part_mesh<'m>(
        &mut self,
        name: &str,
        model: &Model,
        mesh: &Mesh,
        idents: &[String],
        embedded: &dyn Fn(u32) -> Option<&'m Material>,
        bone: &str,
    ) -> std::result::Result<(Vec<ModelPart>, Vec<ModelPart>), String> {
        let lod = mesh
            .lods
            .iter()
            .find(|l| l.is_for_pc())
            .ok_or("no level of detail is for the PC")?;
        let skeleton = match &model.skeleton {
            SkeletonSource::Embedded(s) => s.clone(),
            SkeletonSource::External(raw) => self
                .external_skeleton(raw, name)
                .ok_or("the skeleton cannot be read")?,
            _ => return Err("the model has no readable skeleton".to_string()),
        };
        let skeleton = skeleton
            .lods()
            .first()
            .ok_or_else(|| "the skeleton has no level of detail".to_string())
            .and_then(skin::skeleton_data)?;
        let joint = skeleton
            .index_of_name(bone)
            .ok_or_else(|| format!("no bone `{bone}`"))?;
        let materials = self.surface_materials(name, model, 0, lod, embedded);
        let (parts, _, _) = skin::skinned_parts(&lod.surfaces, &skeleton, idents, None, |i| {
            self.skinned_materials(materials[i].as_ref())
        });
        let (mut rest, mut moved) = (Vec::new(), Vec::new());
        for part in parts {
            let follows: Vec<bool> = part
                .mesh
                .vertices
                .iter()
                .map(|v| {
                    let total: f32 = v.weights.iter().sum();
                    let own: f32 = v
                        .joints
                        .iter()
                        .zip(v.weights)
                        .filter(|(j, _)| usize::from(**j) == joint)
                        .map(|(_, w)| w)
                        .sum();
                    total > 0.0 && own * 2.0 > total
                })
                .collect();
            // A triangle goes with the bone when most of its corners do.
            for wanted in [false, true] {
                let mut mesh = MeshData {
                    vertices: part
                        .mesh
                        .vertices
                        .iter()
                        .map(|v| MeshVertex {
                            position: v.position,
                            normal: v.normal,
                            uv: v.uv,
                        })
                        .collect(),
                    indices: Vec::new(),
                    lightmap_uvs: None,
                    tangents: Some(part.mesh.vertices.iter().map(|v| v.tangent).collect()),
                };
                for t in part.mesh.indices.as_chunks::<3>().0 {
                    let count = t.iter().filter(|&&i| follows[i as usize]).count();
                    if (count >= 2) == wanted {
                        mesh.indices.extend_from_slice(t);
                    }
                }
                if !mesh.indices.is_empty() {
                    let out = if wanted { &mut moved } else { &mut rest };
                    out.push(ModelPart {
                        mesh,
                        material: part.material,
                        // Every vertex is kept, so the second coordinates stay in step.
                        mask_uvs: part.mask_uvs.clone(),
                        third_uvs: part.third_uvs.clone(),
                    });
                }
            }
        }
        if moved.is_empty() {
            return Err(format!("no triangle follows the bone `{bone}`"));
        }
        Ok((rest, moved))
    }

    /// The parts (and collision) of `mesh`, the first mesh instance of `model`; `embedded` finds
    /// the presets stored with the mesh. With `lit` placements, the parts get lightmap UVs from the
    /// stream `lightmap::choose` picks.
    fn build<'m>(
        &mut self,
        name: &str,
        model: &Model,
        mesh: &Mesh,
        collide: bool,
        lit: Lit<'_>,
        embedded: &dyn Fn(u32) -> Option<&'m Material>,
    ) -> std::result::Result<Built, String> {
        let lod = mesh
            .lods
            .iter()
            .find(|l| l.is_for_pc())
            .ok_or("no level of detail is for the PC")?;
        let materials = self.surface_materials(name, model, 0, lod, embedded);
        let lightmap_stream = self.lightmap_stream(&lod.surfaces, &materials, lit);
        let (kept, left_out) = self.parts(&lod.surfaces, &materials, lightmap_stream.as_ref());
        for e in left_out {
            self.skip(format!("model `{name}`: a part is left out: {e}"));
        }
        if kept.is_empty() {
            return Err("nothing to draw".to_string());
        }
        // Only a level's own placements are drawn with the coarser levels (a model with a second mesh instance is not).
        let collide_lods = model.meshes.len() == 1;
        if lit.placements > 0 {
            self.count_lightmap_choice(name, lightmap_stream.as_ref(), lit.placements);
        }
        let collision = if collide {
            let coarsest = mesh
                .lods
                .iter()
                .rev()
                .find(|l| l.is_for_pc())
                .unwrap_or(lod);
            let c = match mesh.collision.as_deref().filter(|c| !c.is_empty()) {
                Some(own) => collision_from_mesh(own),
                None => collision_of(coarsest),
            };
            if c.positions.iter().all(|p| p.is_finite()) {
                Some(c)
            } else {
                self.skip(format!(
                    "model `{name}`: collision has non-finite positions, it does not collide"
                ));
                None
            }
        } else {
            None
        };
        let lods = if collide_lods {
            self.coarser_levels(name, model, mesh, &kept, lit, embedded)
        } else {
            Lods::default()
        };
        Ok(Built {
            model: ModelData {
                lods,
                cull: ModelCull::from_files(mesh.distances[2], model.distances[2]),
                fade_distance: model.distances[0],
                name: name.to_string(),
                parts: kept,
                collision,
            },
            skinned: None,
            lightmap_stream,
        })
    }

    /// The coarser PC levels of detail of `mesh` after its first, built as `build` builds the first (T04-024b): their
    /// parts and the distances the levels change at. Nothing (one level) when the mesh has one PC level, or when a
    /// material of any level is drawn by a pass of its own (a layered ground, water, glass): those are drawn at every
    /// distance whichever level is chosen. A level that comes out empty ends the list there.
    fn coarser_levels<'m>(
        &mut self,
        name: &str,
        model: &Model,
        mesh: &Mesh,
        first: &[ModelPart],
        lit: Lit<'_>,
        embedded: &dyn Fn(u32) -> Option<&'m Material>,
    ) -> Lods<ModelPart> {
        let levels: Vec<&Lod> = mesh.lods.iter().filter(|l| l.is_for_pc()).collect();
        if levels.len() < 2 {
            return Lods::default();
        }
        let mut limits = vec![levels[0].switch_distance];
        let mut coarser = Vec::new();
        for lod in &levels[1..] {
            let materials = self.surface_materials(name, model, 0, lod, embedded);
            // Each level's own lightmap stream.
            let stream = self.lightmap_stream(&lod.surfaces, &materials, lit);
            let (kept, left_out) = self.parts(&lod.surfaces, &materials, stream.as_ref());
            for e in left_out {
                self.skip(format!(
                    "model `{name}`: a part of a coarser level is left out: {e}"
                ));
            }
            if kept.is_empty() {
                break;
            }
            limits.push(lod.switch_distance);
            coarser.push(kept);
        }
        let plain = |parts: &[ModelPart]| {
            parts.iter().all(|p| {
                let m = &self.materials[p.material as usize];
                m.layered.is_none() && m.water.is_none() && m.refraction.is_none()
            })
        };
        let lods = Lods { limits, coarser };
        if !lods.is_used()
            || lods.distances().is_none()
            || !plain(first)
            || !lods.coarser.iter().all(|parts| plain(parts))
        {
            return Lods::default();
        }
        lods
    }

    /// The coarser PC levels of detail of an animated model's `mesh` (T04-024b), skinned to `skeleton` as the first is;
    /// nothing for a model of one PC level or one with further mesh instances (a weapon's view model).
    #[allow(clippy::too_many_arguments)]
    fn coarser_skinned<'m>(
        &mut self,
        name: &str,
        model: &Model,
        mesh: &Mesh,
        skeleton: &SkeletonData,
        first: &[crate::scene::SkinnedPart],
        idents: &[String],
        lightmap_stream: Option<&LightStream>,
        embedded: &dyn Fn(u32) -> Option<&'m Material>,
    ) -> Lods<crate::scene::SkinnedPart> {
        let levels: Vec<&Lod> = mesh.lods.iter().filter(|l| l.is_for_pc()).collect();
        if levels.len() < 2 || model.meshes.len() != 1 {
            return Lods::default();
        }
        let mut limits = vec![levels[0].switch_distance];
        let mut coarser = Vec::new();
        for lod in &levels[1..] {
            let materials = self.surface_materials(name, model, 0, lod, embedded);
            let (parts, left_out, _) =
                skin::skinned_parts(&lod.surfaces, skeleton, idents, lightmap_stream, |i| {
                    self.skinned_materials(materials[i].as_ref())
                });
            for e in left_out {
                self.skip(format!(
                    "model `{name}`: an animated part of a coarser level is left out: {e}"
                ));
            }
            if parts.is_empty() {
                break;
            }
            limits.push(lod.switch_distance);
            coarser.push(parts);
        }
        let lods = Lods { limits, coarser };
        // A refracting part is drawn by the refraction pass whichever level is chosen.
        let refracts = |parts: &[crate::scene::SkinnedPart]| {
            parts
                .iter()
                .any(|p| self.materials[p.material as usize].refraction.is_some())
        };
        if lods.distances().is_none() || refracts(first) || lods.coarser.iter().any(|p| refracts(p))
        {
            return Lods::default();
        }
        lods
    }

    /// The skeleton of `model`, its animations that bind to it and the one to play by default, or `None` (with a
    /// skipped line where something was there but cannot be used). `surfaces` are all that are drawn on the skeleton:
    /// it gets a channel for each of their shapes that shows ([`skin::with_shapes`]).
    fn animations<'s>(
        &mut self,
        name: &str,
        model: &Model,
        surfaces: impl IntoIterator<Item = &'s ss2_format_bmf::Surface>,
    ) -> Option<(SkeletonData, Vec<SkeletalAnimation>, u32)> {
        let skeleton = match &model.skeleton {
            SkeletonSource::None => return None,
            SkeletonSource::Embedded(s) => s.clone(),
            SkeletonSource::External(raw) => self.external_skeleton(raw, name)?,
            SkeletonSource::Unreadable(why) => {
                self.skip(format!("model `{name}`: skeleton: {why} (drawn static)"));
                return None;
            }
        };
        let skeleton = match skeleton.lods().first().map(skin::skeleton_data) {
            Some(Ok(s)) => s,
            Some(Err(why)) => {
                self.skip(format!("model `{name}`: skeleton: {why} (drawn static)"));
                return None;
            }
            None => {
                self.skip(format!(
                    "model `{name}`: the skeleton has no level of detail (drawn static)"
                ));
                return None;
            }
        };
        let mut sets: Vec<AnimSet> = Vec::new();
        for source in &model.anim_sets {
            match source {
                AnimSetSource::Embedded(set) => sets.push(set.clone()),
                AnimSetSource::External(raw) => {
                    if let Some(set) = self.external_anim_set(raw, name) {
                        sets.push(set);
                    }
                }
                AnimSetSource::Unreadable(why) => {
                    self.skip(format!("model `{name}`: animation set: {why}"));
                }
                AnimSetSource::None => {}
            }
        }
        let skeleton = match skin::with_shapes(&skeleton, surfaces, &sets) {
            Ok(Some(shaped)) => shaped,
            Ok(None) => skeleton,
            Err(why) => {
                self.skip(format!("model `{name}`: drawn without its shapes: {why}"));
                skeleton
            }
        };
        let (animations, default_animation) = skin::bind_animations(&sets, &skeleton);
        if animations.is_empty() {
            self.skip(format!(
                "model `{name}`: no animation binds to its skeleton (drawn static)"
            ));
            return None;
        }
        Some((skeleton, animations, default_animation))
    }

    /// `model` built animated (module docs, "Animated models"), or `None` to draw it static: it
    /// needs a skinned surface in its drawn level of detail, a readable skeleton and an animation
    /// that binds to it. `stat` is the static build (its collision is reused). `lightmap_stream` is
    /// `stat`'s chosen lightmap stream (`build`'s `lightmap_stream`, T04-047): every animated part gets lightmap
    /// UVs from the same stream, so a lit placement of this model gets its lightmap exactly when a static
    /// placement of it would. A model that has what it takes but whose skeleton or animations cannot be used gets
    /// a skipped line. `idents` is the identifier table of the file `mesh` was read from: the
    /// palette entries of its surfaces name their bones through it (`skin::skinned_parts`).
    #[allow(clippy::too_many_arguments)]
    fn skinned<'m>(
        &mut self,
        name: &str,
        model: &Model,
        mesh: &Mesh,
        idents: &[String],
        embedded: &dyn Fn(u32) -> Option<&'m Material>,
        stat: &ModelData,
        lightmap_stream: Option<&LightStream>,
    ) -> Option<SkinnedModelData> {
        let lod = mesh.lods.iter().find(|l| l.is_for_pc())?;
        if !lod.surfaces.iter().any(skin::is_skinned) || model.anim_sets.is_empty() {
            return None;
        }
        let further: Vec<_> = (1..model.meshes.len())
            .map(|instance| self.further_mesh(model, instance, idents))
            .collect();
        let surfaces = std::iter::once(mesh)
            .chain(further.iter().flatten().flatten().map(|f| f.mesh.as_ref()))
            .flat_map(|m| m.lods.iter().filter(|l| l.is_for_pc()))
            .flat_map(|l| &l.surfaces);
        let surfaces: Vec<_> = surfaces.collect();
        for why in surfaces.iter().flat_map(|s| &s.broken_morphs) {
            self.skip(format!("model `{name}`: left out: {why}"));
        }
        let (skeleton, animations, default_animation) = self.animations(name, model, surfaces)?;
        let materials = self.surface_materials(name, model, 0, lod, embedded);
        let (mut parts, mut left_out, mut dropped) =
            skin::skinned_parts(&lod.surfaces, &skeleton, idents, lightmap_stream, |i| {
                self.skinned_materials(materials[i].as_ref())
            });
        // Further mesh instances are drawn with the first, on the same skeleton: the hand of a
        // weapon's view model.
        for (instance, read) in (1..).zip(further) {
            let built = read.and_then(|f| match f {
                Some(f) => self.further_instance(name, model, instance, &skeleton, &f),
                None => Ok(Default::default()),
            });
            match built {
                Ok((more, more_left_out, more_dropped)) => {
                    parts.extend(more);
                    left_out.extend(more_left_out);
                    dropped += more_dropped;
                }
                Err(why) => self.skip(format!("model `{name}`: mesh {instance}: {why}")),
            }
        }
        for e in left_out {
            self.skip(format!("model `{name}`: an animated part is left out: {e}"));
        }
        if dropped > 0 {
            self.skip(format!(
                "model `{name}`: {dropped} bone weights name a palette entry that is no bone of \
                 the skeleton (those vertices follow their other bones or stay put)"
            ));
        }
        if parts.is_empty() {
            self.skip(format!(
                "model `{name}`: nothing to draw animated (drawn static)"
            ));
            return None;
        }
        let attachments = self.attachments(name, &model.children, &skeleton);
        let lods = self.coarser_skinned(
            name,
            model,
            mesh,
            &skeleton,
            &parts,
            idents,
            lightmap_stream,
            embedded,
        );
        Some(SkinnedModelData {
            lods,
            cull: stat.cull,
            fade_distance: stat.fade_distance,
            name: name.to_string(),
            skeleton,
            parts,
            animations,
            default_animation,
            collision: stat.collision.clone(),
            attachments,
        })
    }

    /// The mesh of `model`'s mesh instance `instance` (not the first), `None` for an instance without one. `idents` are
    /// the first instance's.
    fn further_mesh<'m>(
        &self,
        model: &'m Model,
        instance: usize,
        idents: &'m [String],
    ) -> std::result::Result<Option<FurtherMesh<'m>>, String> {
        match &model.meshes[instance] {
            MeshSource::External(raw) => {
                let bmf = VfsPath::new(raw).map_err(|e| format!("`{raw}`: {e}"))?;
                let bytes = self
                    .vfs
                    .read(&bmf)
                    .map_err(|e| format!("`{}`: {e}", bmf.as_str()))?;
                let (mesh, presets, _, idents) =
                    read_bmf(&bytes).map_err(|e| format!("`{}`: {e}", bmf.as_str()))?;
                Ok(Some(FurtherMesh {
                    mesh: Cow::Owned(mesh),
                    idents: Cow::Owned(idents),
                    presets: Cow::Owned(presets),
                }))
            }
            // Names of an embedded mesh are the model file's, known only if the first one is
            // embedded too (no retail model mixes them).
            MeshSource::Embedded(mesh) if matches!(model.mesh(), MeshSource::Embedded(_)) => {
                Ok(Some(FurtherMesh {
                    mesh: Cow::Borrowed(mesh),
                    idents: Cow::Borrowed(idents),
                    presets: Cow::Borrowed(&model.materials),
                }))
            }
            MeshSource::Embedded(_) => Err("embedded after an external one".to_string()),
            MeshSource::None => Ok(None),
        }
    }

    /// The animated parts of `model`'s mesh instance `instance` (not the first), what of it is
    /// left out and the bone weights dropped.
    fn further_instance(
        &mut self,
        name: &str,
        model: &Model,
        instance: usize,
        skeleton: &SkeletonData,
        FurtherMesh {
            mesh,
            idents,
            presets,
        }: &FurtherMesh<'_>,
    ) -> std::result::Result<(Vec<crate::scene::SkinnedPart>, Vec<String>, usize), String> {
        let lod = mesh
            .lods
            .iter()
            .find(|l| l.is_for_pc())
            .ok_or("no level of detail is for the PC")?;
        let lookup = |id: u32| {
            presets
                .binary_search_by_key(&id, |m| m.id)
                .ok()
                .map(|i| &presets[i])
        };
        let materials = self.surface_materials(name, model, instance, lod, &lookup);
        Ok(skin::skinned_parts(
            &lod.surfaces,
            skeleton,
            idents,
            None,
            |i| self.skinned_materials(materials[i].as_ref()),
        ))
    }

    /// The material of each surface of `lod`, a LOD of `model`'s mesh instance `instance`, in the order
    /// of [`Model::surface_material`]: the surface's own, else the model's mesh modifier for its
    /// name and LOD, else its master surface's (module docs, "Materials"). `embedded` finds the
    /// presets stored with the mesh; a modifier's embedded preset is the model's.
    fn surface_materials<'m>(
        &mut self,
        name: &str,
        model: &Model,
        instance: usize,
        lod: &Lod,
        embedded: &dyn Fn(u32) -> Option<&'m Material>,
    ) -> Vec<Option<Material>> {
        let mut materials = Vec::with_capacity(lod.surfaces.len());
        for i in 0..lod.surfaces.len() {
            materials.push(match model.surface_material(instance, lod, i) {
                SurfaceMaterial::None => None,
                SurfaceMaterial::Mesh(MaterialRef::Embedded(id)) => embedded(*id).cloned(),
                SurfaceMaterial::Model(MaterialRef::Embedded(id)) => model.material(*id).cloned(),
                SurfaceMaterial::Mesh(MaterialRef::External(raw))
                | SurfaceMaterial::Model(MaterialRef::External(raw)) => self.mtr(raw, name),
                SurfaceMaterial::Mesh(MaterialRef::None)
                | SurfaceMaterial::Model(MaterialRef::None) => None,
            });
        }
        materials
    }

    /// `children`'s attachment slots (`docs/re/mdl.md`, "Attachment children"), each bound to its bone in
    /// `skeleton` (RFC 0013 amendment 11, T04-046), found **by name** (`AttachmentChild::parent_among`, T04-059). A
    /// child that names no bone of the skeleton is left out with a skipped line; a filled slot's model is read and built like any other ([`Loader::attachment_model`]),
    /// never itself animated.
    fn attachments(
        &mut self,
        name: &str,
        children: &[AttachmentChild],
        skeleton: &SkeletonData,
    ) -> Vec<Attachment> {
        children
            .iter()
            .filter_map(|child| {
                let names = (0..skeleton.bones().len())
                    .map(|i| skeleton.bone_name(i).unwrap_or_default());
                let bone = match child.parent_among(names) {
                    SlotParent::Bone(i) => i,
                    SlotParent::Origin => {
                        // An `Attachment` follows a bone; the only such slots of animated models are hidden
                        // markers and a weapon view model's muzzle, which the app places itself.
                        self.skip(format!(
                            "model `{name}`: attachment `{}`: names no bone (left out)",
                            child.name
                        ));
                        return None;
                    }
                    SlotParent::Missing => {
                        self.skip(format!(
                            "model `{name}`: attachment `{}`: parent bone `{}` is not in the skeleton (left out)",
                            child.name, child.parent_name
                        ));
                        return None;
                    }
                };
                let model = match &child.model {
                    AttachedModel::External(raw) => self.attachment_model(raw, name),
                    AttachedModel::None => None,
                    AttachedModel::Unreadable(why) => {
                        self.skip(format!(
                            "model `{name}`: attachment `{}`: {why} (empty slot)",
                            child.name
                        ));
                        None
                    }
                };
                let mut stretch = child.scale;
                if !stretch.is_finite() || stretch.abs().min_element() == 0.0 {
                    self.skip(format!(
                        "model `{name}`: attachment `{}`: bad stretch {stretch:?} (not stretched)",
                        child.name
                    ));
                    stretch = Vec3::ONE;
                }
                Some(Attachment {
                    name: child.name.clone(),
                    bone,
                    offset: BoneTransform::new(child.rotation, child.translation),
                    stretch,
                    model,
                    hidden: child.hidden,
                })
            })
            .collect()
    }

    /// The model held in one attachment slot (`raw`, an external `.mdl` path): read and built like any other model,
    /// but never animated (an attachment is drawn as plain world batches) and without its own collision (a held
    /// model does not collide). `None` with a skipped line if it cannot be read or built.
    fn attachment_model(&mut self, raw: &str, user: &str) -> Option<ModelData> {
        let path = match VfsPath::new(raw) {
            Ok(p) => p,
            Err(e) => {
                self.skip(format!("attachment `{raw}` (used by `{user}`): {e}"));
                return None;
            }
        };
        let bytes = match self.vfs.read(&path) {
            Ok(b) => b,
            Err(e) => {
                self.skip(format!("attachment `{raw}` (used by `{user}`): {e}"));
                return None;
            }
        };
        let model = match Model::from_bytes(&bytes) {
            Ok(m) => m,
            Err(e) => {
                self.skip(format!("attachment `{raw}` (used by `{user}`): {e}"));
                return None;
            }
        };
        match self.model_parts(raw, &model, &[], false, UNLIT, false) {
            Ok(built) => Some(built.model),
            Err(e) => {
                self.skip(format!("attachment `{raw}` (used by `{user}`): {e}"));
                None
            }
        }
    }

    /// An external skeleton file (read once per load); `None` with a skipped line when it cannot
    /// be read.
    fn external_skeleton(&mut self, raw: &str, user: &str) -> Option<Skeleton> {
        let path = match VfsPath::new(raw) {
            Ok(p) => p,
            Err(e) => {
                self.skip(format!(
                    "skeleton `{raw}` (used by `{user}`): {e} (drawn static)"
                ));
                return None;
            }
        };
        if let Some(s) = self.skeleton_cache.get(&path) {
            return s.clone();
        }
        let read = self.vfs.read(&path).and_then(|b| Skeleton::parse(&b));
        let skeleton = match read {
            Ok(s) => Some(s),
            Err(e) => {
                self.skip(format!(
                    "skeleton `{}` (used by `{user}`): {e} (drawn static)",
                    path.as_str()
                ));
                None
            }
        };
        self.skeleton_cache.insert(path, skeleton.clone());
        skeleton
    }

    /// An external `.ans` file (read once per load); `None` with a skipped line when it cannot be
    /// read.
    fn external_anim_set(&mut self, raw: &str, user: &str) -> Option<AnimSet> {
        let path = match VfsPath::new(raw) {
            Ok(p) => p,
            Err(e) => {
                self.skip(format!("animation set `{raw}` (used by `{user}`): {e}"));
                return None;
            }
        };
        if let Some(s) = self.anim_cache.get(&path) {
            return s.clone();
        }
        let read = self.vfs.read(&path).and_then(|b| AnimSet::from_bytes(&b));
        let set = match read {
            Ok(s) => Some(s),
            Err(e) => {
                self.skip(format!(
                    "animation set `{}` (used by `{user}`): {e}",
                    path.as_str()
                ));
                None
            }
        };
        self.anim_cache.insert(path, set.clone());
        set
    }

    /// The parts of the surfaces of one level of detail (their `materials`), with lightmap UVs
    /// from `lightmap_stream`; and why parts were left out.
    fn parts(
        &mut self,
        surfaces: &[Surface],
        materials: &[Option<Material>],
        lightmap_stream: Option<&LightStream>,
    ) -> (Vec<ModelPart>, Vec<String>) {
        let mut parts: Vec<ModelPart> = Vec::new();
        let mut part_of: BTreeMap<u32, usize> = BTreeMap::new();
        let mut add =
            |parts: &mut Vec<ModelPart>, material, surface, uv_map, mask_map, third_map| {
                let i = *part_of.entry(material).or_insert_with(|| {
                    parts.push(ModelPart {
                        mesh: MeshData::default(),
                        material,
                        mask_uvs: None,
                        third_uvs: None,
                    });
                    parts.len() - 1
                });
                // A layered material's mask has its own coordinates (T04-065); every surface of the part shares the
                // material, so they stay in step with the vertices.
                if let Some(map) = mask_map {
                    let uvs = parts[i].mask_uvs.get_or_insert_with(Vec::new);
                    append_uv_stream(uvs, surface, Some(map));
                }
                // A shade material's textures on a third UV map (T04-086).
                if let Some(map) = third_map {
                    let uvs = parts[i].third_uvs.get_or_insert_with(Vec::new);
                    append_uv_stream(uvs, surface, Some(map));
                }
                // A surface without the stream still gets lightmap UVs (zeros), in step with the vertices.
                append_surface(&mut parts[i].mesh, surface, uv_map, lightmap_stream);
                append_tangents(&mut parts[i].mesh, surface);
            };
        for (surface, material) in surfaces.iter().zip(materials) {
            let glass = material.as_ref().is_some_and(is_glass);
            // Glass without a colour of its own is only the glass pane below, not the grey
            // material.
            if !glass
                || material
                    .as_ref()
                    .and_then(|m| m.base_color_texture())
                    .is_some()
            {
                let mask_map = material.as_ref().and_then(mask_uv_map);
                let drawn = self.material(material.as_ref());
                let data = &self.materials[drawn.material as usize];
                // A layered ground's or water's mask, else a shade material's second UV map (T04-072).
                let mask_map = if data.layered.is_some() || data.water.is_some() {
                    mask_map
                } else {
                    drawn.second
                };
                add(
                    &mut parts,
                    drawn.material,
                    surface,
                    drawn.uv_map,
                    mask_map,
                    drawn.third,
                );
                // T04-154: the configs that need other coordinates, laid over it.
                for over in self.over(drawn.rest) {
                    add(
                        &mut parts,
                        over.material,
                        surface,
                        over.uv_map,
                        over.second,
                        over.third,
                    );
                }
            }
            if let Some(m) = material.as_ref().filter(|_| glass) {
                let (material, uv_map, mask_map) = self.glass_surface(m);
                add(&mut parts, material, surface, uv_map, mask_map, None);
            }
        }
        let mut kept = Vec::with_capacity(parts.len());
        let mut left_out = Vec::new();
        for mut part in parts {
            // Only the later configs and the bump-mapped ones read them (T04-105).
            if self.materials[part.material as usize].passes.is_empty() {
                part.mesh.tangents = None;
            }
            match part.mesh.validate() {
                Ok(()) if !part.mesh.indices.is_empty() => kept.push(part),
                Ok(()) => {}
                Err(e) => left_out.push(e.to_string()),
            }
        }
        (kept, left_out)
    }

    /// The lightmap stream of one level of detail's `surfaces` (their `materials`), when lit placements use the
    /// model.
    fn lightmap_stream(
        &self,
        surfaces: &[Surface],
        materials: &[Option<Material>],
        lit: Lit<'_>,
    ) -> Option<LightStream> {
        if lit.placements == 0 {
            return None;
        }
        let uv_ids: Vec<Vec<u32>> = materials
            .iter()
            .map(|m| m.as_ref().map(material_uv_ids).unwrap_or_default())
            .collect();
        lightmap::choose(surfaces, lit.uv_map, &uv_ids)
    }

    /// Count which rule chose the lightmap stream of a lit model; a model left without one gets a
    /// skipped line.
    fn count_lightmap_choice(&mut self, name: &str, choice: Option<&LightStream>, lit: usize) {
        let report = &mut self.report;
        report.lit_models += 1;
        match choice {
            Some(LightStream::Named(_)) => report.by_name += 1,
            Some(LightStream::At(k)) => *report.guessed.entry(*k).or_default() += 1,
            Some(LightStream::Positions) => {
                report.at_positions += 1;
                let placements = if lit == 1 { "placement" } else { "placements" };
                self.skip(format!(
                    "model `{name}`: no UV stream of the lightmap's name and none in [0, 1]: the lightmap of its {lit} lit \
                     {placements} is read at the vertices' positions"
                ));
            }
            None => {
                report.none_in_range += 1;
                let placements = if lit == 1 { "placement" } else { "placements" };
                self.skip(format!(
                    "model `{name}`: no drawn triangle, so no lightmap UVs ({lit} lit {placements} drawn unlit)"
                ));
            }
        }
    }

    /// What a surface with no material, or whose material cannot be read, is drawn with (T04-181). The original draws
    /// such a surface with its default shader: a plain grey, `0xAAAAAA`, lit, on the front faces only (the faces it
    /// culls are drawn in a colour that is off), with the outline of the triangles in `0xEEEEEE` over it. It is a shade
    /// material so that the renderer culls the backs (a plain one is always two-sided): the mid grey texel times twice
    /// the colour. **Stand-in:** the outline is not drawn. Retail has 11 surfaces without a material; the stray
    /// triangle of `terrain_all.mdl` in `7_7` is one (it lies 1.7 m under the ground, and was drawn from both sides, so
    /// it showed from beneath the level).
    fn no_material(&mut self) -> Drawn {
        let grey = self.mid_grey();
        let data = MaterialData {
            base_color: [1.0; 4],
            base_texture: Some(grey),
            double_sided: false,
            shade: Some(ShadeMaterial {
                colour: [170.0 / 255.0, 170.0 / 255.0, 170.0 / 255.0, 1.0],
                full_bright: false,
                blend: ParticleBlend::Opaque,
                base_uv: ShadeMaterial::IDENTITY_UV,
                shades: [None; 3],
                add: None,
                second_uv: [false; 4],
                third_uv: [false; 4],
                layers: None,
                animation: None,
            }),
            ..MaterialData::FALLBACK
        };
        self.drawn(data, "", None, None, None)
    }

    /// The preset of an external `.mtr` file (read once per load).
    fn mtr(&mut self, raw: &str, user: &str) -> Option<Material> {
        let path = match VfsPath::new(raw) {
            Ok(p) => p,
            Err(e) => {
                self.skip(format!("material `{raw}` (used by `{user}`): {e}"));
                return None;
            }
        };
        if let Some(m) = self.mtr_cache.get(&path) {
            return m.clone();
        }
        let read = self
            .vfs
            .read(&path)
            .and_then(|b| MaterialFile::from_bytes(&b))
            .and_then(|f| {
                // `mtr.md`: a `.mtr` file holds exactly one preset.
                f.presets
                    .into_iter()
                    .next()
                    .ok_or_else(|| Error::invalid(".mtr material", "the file has no preset"))
            });
        let material = match read {
            Ok(m) => Some(m),
            Err(e) => {
                self.skip(format!(
                    "material `{}` (used by `{user}`): {e} (drawn with the grey material)",
                    path.as_str()
                ));
                None
            }
        };
        self.mtr_cache.insert(path, material.clone());
        material
    }

    /// The scene material for a preset (de-duplicated) and the coordinates it is drawn on: its base colour's, and those
    /// its shade textures need (module docs, "Shade materials"), as the preset draws when nothing
    /// is handed down to it (its own constant modifiers applied, T04-077).
    fn material(&mut self, material: Option<&Material>) -> Drawn {
        let drawn = self.material_in(material, &Frame::default());
        if let Some(m) = material {
            self.material_presets
                .entry(drawn.material)
                .or_insert_with(|| (m.clone(), PresetUse::Surface));
        }
        drawn
    }

    /// The parts `rest` ([`Drawn::rest`]) are drawn as, over the part they were left out of and in their order: each has
    /// the coordinates of its first config and takes the configs after it that need no others (T04-154).
    fn over(&mut self, mut rest: Vec<ShaderConfig>) -> Vec<Drawn> {
        let mut out = Vec::new();
        while !rest.is_empty() {
            let preset = Material {
                id: 0,
                configs: rest,
                physical: PhysicalMaterial::None,
            };
            let (drawn, left) = self.over_in(&preset, &Frame::default());
            if let Some(drawn) = drawn {
                self.material_presets
                    .entry(drawn.material)
                    .or_insert_with(|| (preset, PresetUse::Over));
                out.push(drawn);
            }
            rest = left;
        }
        out
    }

    /// The configs of `preset`, all for the PC, as a scene material of nothing but passes, laid over another part of the
    /// same surface: on the coordinates of the first of them, with as many of the others as need no more, read in
    /// `outer`; and the configs left. No material when none of them is drawn.
    fn over_in(&mut self, preset: &Material, outer: &Frame) -> (Option<Drawn>, Vec<ShaderConfig>) {
        let stored: Vec<&ShaderConfig> = preset.configs.iter().collect();
        // The coordinates are the part's own, whatever a placement hands down.
        let (plain, _) = later_configs(&stored, &Frame::default());
        let Some(first) = plain.first() else {
            return (None, Vec::new());
        };
        let uv_map = pass_uv_map(first);
        let (second, third) = pass_uv_maps(&plain, uv_map, second_uv_map(first, uv_map));
        // The first one is drawn whatever it needs, so that every config has its turn.
        let kept = 1 + fitting(&plain[1..], uv_map, second, third);
        let (configs, lit) = later_configs(&stored[..kept], outer);
        let salt = values_taken(stored[..kept].iter().copied());
        let mut passes = self.passes(&configs, &lit, uv_map, (second, third));
        let left = preset.configs[kept..].to_vec();
        let Some(pass) = passes.first_mut() else {
            return (None, left);
        };
        pass.replaces_base = true;
        let data = MaterialData {
            // Whoever draws no passes draws nothing of it.
            base_color: [1.0, 1.0, 1.0, 0.0],
            alpha: AlphaMode::Blend,
            passes,
            ..MaterialData::FALLBACK
        };
        (Some(self.drawn(data, &salt, uv_map, second, third)), left)
    }

    /// `data` as a scene material on these coordinates, the second and third ones only when it reads them.
    fn drawn(
        &mut self,
        data: MaterialData,
        salt: &str,
        uv_map: Option<u32>,
        second: Option<u32>,
        third: Option<u32>,
    ) -> Drawn {
        let second = second.filter(|_| reads_second_uvs(&data));
        let third = third.filter(|_| second.is_some() && reads_third_uvs(&data));
        Drawn {
            material: self.intern_salted(data, salt),
            uv_map,
            second,
            third,
            rest: Vec::new(),
        }
    }

    /// [`Loader::material`] for a surface of an animated model (T04-080), and the parts laid over it (T04-154): glass
    /// without a colour of its own is drawn as a static one is. A glass surface with a colour texture keeps only that:
    /// a surface of a skinned part is in one material.
    fn skinned_materials(&mut self, material: Option<&Material>) -> Vec<Drawn> {
        match material.filter(|m| is_glass(m) && m.base_color_texture().is_none()) {
            Some(m) => {
                let (material, uv_map, second) = self.glass_surface(m);
                vec![Drawn {
                    material,
                    uv_map,
                    second,
                    third: None,
                    rest: Vec::new(),
                }]
            }
            None => {
                let mut drawn = self.material(material);
                let over = self.over(std::mem::take(&mut drawn.rest));
                std::iter::once(drawn).chain(over).collect()
            }
        }
    }

    /// [`Loader::glass`], with the UV map its shade mask is read on (its bump map is on its refraction config's).
    fn glass_surface(&mut self, material: &Material) -> (u32, Option<u32>, Option<u32>) {
        let (id, uv_map) = self.glass(material);
        let mask_map = material
            .configs
            .iter()
            .find(|c| c.platform_mask & 0x1 != 0 && c.args_class == "CRefractionShaderArgs")
            .and_then(|c| c.uv_map_of(20))
            .filter(|_| {
                self.materials[id as usize]
                    .refraction
                    .as_ref()
                    .is_some_and(|r| r.mask.is_some())
            });
        (id, uv_map, mask_map)
    }

    /// The scene material a glass part is drawn with (T04-078): the preset's refraction config as a
    /// [`RefractionMaterial`] over a faint pane, and the UV map id of its bump map.
    fn glass(&mut self, material: &Material) -> (u32, Option<u32>) {
        let (id, uv_map) = self.glass_in(material, &Frame::default());
        self.material_presets
            .entry(id)
            .or_insert_with(|| (material.clone(), PresetUse::Glass));
        (id, uv_map)
    }

    /// [`Loader::glass`] with the values a placement hands down in `outer`.
    fn glass_in(&mut self, material: &Material, outer: &Frame) -> (u32, Option<u32>) {
        let Some(stored) = material
            .configs
            .iter()
            .find(|c| c.platform_mask & 0x1 != 0 && c.args_class == "CRefractionShaderArgs")
        else {
            return (self.intern(GLASS), None);
        };
        let config = frame::effective(stored, outer);
        let refraction = self.refraction(&config);
        let data = MaterialData {
            refraction: Some(refraction),
            ..GLASS
        };
        (self.intern(data), config.uv_map_of(11))
    }

    /// A refraction config as a [`RefractionMaterial`] (module docs, "Glass"). The original clamps both strengths to
    /// -2 ... 2; the mask's group has no tiling members.
    fn refraction(&mut self, config: &ShaderConfig) -> RefractionMaterial {
        let float = |member: u32, default: f32| match config.param(member) {
            Some(Param::Float(v)) if v.is_finite() => *v,
            _ => default,
        };
        let mut texture = |member: u32| match config.param(member) {
            Some(Param::Texture(TextureRef::External(raw))) => match VfsPath::new(raw) {
                Ok(p) => Some(self.texture_id(p)),
                Err(e) => {
                    self.skip(format!("texture `{raw}`: {e}"));
                    None
                }
            },
            _ => None,
        };
        let bump = texture(11).map(|texture| MaterialLayer {
            texture,
            colour: [0.5, 0.5, 0.5, 1.0],
            uv: [
                float(13, 1.0),
                float(14, 1.0),
                float(15, 0.0),
                float(16, 0.0),
            ],
        });
        let mask = texture(20).map(|texture| MaterialLayer {
            texture,
            colour: [0.5, 0.5, 0.5, 1.0],
            uv: [1.0, 1.0, 0.0, 0.0],
        });
        let colour = match config.param(1) {
            Some(Param::Color(c)) => [16, 8, 0, 24].map(|s| ((c >> s) & 0xFF) as f32 / 255.0),
            _ => [0.5, 0.5, 0.5, 1.0],
        };
        let tracks = material_tracks(config, refraction_target);
        RefractionMaterial {
            colour,
            distortion: float(3, 1.0).clamp(-2.0, 2.0),
            ripple: float(10, 1.0).clamp(-2.0, 2.0),
            bump,
            mask,
            two_sided: matches!(config.param(30), Some(Param::Bool(true))),
            animation: (!tracks.is_empty()).then(|| Arc::new(WaterAnimation { tracks })),
        }
    }

    /// [`Loader::material`] with the values a placement hands down in `outer` (module docs, "Shade materials";
    /// `frame`).
    fn material_in(&mut self, material: Option<&Material>, outer: &Frame) -> Drawn {
        let Some(m) = material else {
            return self.no_material();
        };
        let pc: Vec<&ShaderConfig> = m
            .configs
            .iter()
            .filter(|c| c.platform_mask & 0x1 != 0)
            .collect();
        // A water surface's config is preferred (T04-066): its preset's other one draws what is under it bent by the
        // waves, which is not drawn.
        let config = pc
            .iter()
            .find(|c| c.args_class == "CWaterShaderArgs")
            // T04-136: one without a texture is drawn in its own colour, and the others over it.
            .or_else(|| pc.first().filter(|c| is_plain_shade(c)))
            .or_else(|| pc.iter().find(|c| c.base_color_texture().is_some()))
            .or(pc.first())
            .copied()
            .or(m.configs.first());
        let Some(stored) = config else {
            return self.no_material();
        };
        // Presets that look alike but take what is handed down differently stay apart, so that a placement can
        // rebuild a part's material from the one preset recorded for it (`Loader::material_presets`).
        // A first config drawn by its own program (below) takes values too.
        let drawn_first = pc
            .first()
            .filter(|c| program_first(c) && !std::ptr::eq(**c, stored));
        let salt = values_taken(drawn_first.into_iter().chain([&stored]).copied());
        let effective = frame::effective(stored, outer);
        let config = &effective;
        let uv_map = if config.args_class == "CWaterShaderArgs" {
            config.uv_map_of(20)
        } else if is_plain_shade(config) {
            plain_shade_uv_map(config)
        } else {
            config
                .base_color_slot()
                .and_then(|slot| config.uv_map_of(slot))
        };
        let texture = config
            .base_color_texture()
            .or_else(|| m.base_color_texture())
            .map(str::to_string);
        let texture = texture.as_deref().and_then(|raw| match VfsPath::new(raw) {
            Ok(p) => Some(self.texture_id(p)),
            Err(e) => {
                self.skip(format!("texture `{raw}`: {e}"));
                None
            }
        });
        // T04-136: a shade config's empty texture slot is mid grey, which its colour tints.
        let texture = texture.or_else(|| is_plain_shade(config).then(|| self.mid_grey()));
        let layered = (config.args_class == "CTerrainShaderArgs")
            .then(|| self.layered(config))
            .flatten();
        let water = (config.args_class == "CWaterShaderArgs").then(|| self.water(config));
        // T04-078: a water surface's refraction config draws what is under it, bent.
        let refraction = match pc.iter().find(|c| c.args_class == "CRefractionShaderArgs") {
            Some(r) if water.is_some() => Some(self.refraction(&frame::effective(r, outer))),
            _ => None,
        };
        // A layered ground's second coordinates are its mask's (`mask_uv_map`): a pass over it finds them there (T04-133).
        let second = if layered.is_some() {
            config.uv_map_of(1).filter(|m| Some(*m) != uv_map)
        } else {
            second_uv_map(config, uv_map)
        };
        let third = third_uv_map(config, uv_map, second);
        let shade = match config.args_class.as_str() {
            "CShadeShaderArgs" => self.shade(config, uv_map, (second, third)),
            "CBlendShaderArgs" => self.blend_layers(config, uv_map, (second, third)),
            _ => None,
        };
        // T04-082: a first config of the specular or reflection class is drawn by its own program in place of the
        // fields above (a stand-in), and every config after it over it, on that config's coordinates.
        let first = pc
            .first()
            .filter(|c| water.is_none() && program_first(c))
            .and_then(|c| {
                let lightmapped = frame::takes_lightmap(c, outer);
                let c = frame::effective(c, outer);
                let uv = program_uv_map(&c).or(uv_map);
                let second = second_uv_map(&c, uv);
                let pass = self.pass(&c, uv, (second, None))?;
                Some((
                    MaterialPass {
                        replaces_base: true,
                        lightmapped,
                        ..pass
                    },
                    uv,
                    second,
                ))
            });
        // T04-071: the configs after the one drawn first, each drawn over it as the original draws a preset (a water
        // surface's other config is its refraction, above).
        let (first, uv_map, needed, later) = match first {
            Some((first, uv, second)) => (Some(first), uv, second, &pc[1..]),
            None => {
                let after = pc.iter().position(|c| std::ptr::eq(*c, stored));
                let later = match after {
                    Some(i) if water.is_none() => &pc[i + 1..],
                    _ => &[],
                };
                (None, uv_map, None, later)
            }
        };
        let (configs, lit) = later_configs(later, outer);
        // A shade pass reads its shade textures on the part's second coordinates as the config above does (T04-084); one
        // whose base texture is on another UV map than the part's is drawn with its textures swapped (T04-119).
        let second = needed.or(second.filter(|m| Some(*m) != uv_map));
        let third = third.filter(|m| Some(*m) != uv_map && Some(*m) != second);
        let (second, third) = match second {
            Some(_) => (
                second,
                third.or_else(|| later_third(&configs, uv_map, second)),
            ),
            None => pass_uv_maps(&configs, uv_map, None),
        };
        // T04-154: from the first of them that needs other coordinates still, they are drawn as parts of their own. The
        // parts are the model's, so what a placement hands down does not move the cut.
        let (plain, _) = later_configs(later, &Frame::default());
        let kept = fitting(&plain, uv_map, second, third);
        let mut passes: Vec<MaterialPass> = first.into_iter().collect();
        passes.extend(self.passes(&configs[..kept], &lit[..kept], uv_map, (second, third)));
        let rest = later[kept..].iter().map(|c| (*c).clone()).collect();
        let data = MaterialData {
            base_color: if texture.is_some() {
                [1.0; 4]
            } else {
                MaterialData::FALLBACK.base_color
            },
            base_texture: texture,
            alpha: alpha_of(config),
            double_sided: double_sided(config),
            layered,
            water,
            shade,
            refraction,
            passes,
            // T04-079: the config drawn above, read in the placement's frame, may rename its lightmap away.
            drops_lightmap: frame::drops_lightmap(stored, outer),
        };
        Drawn {
            rest,
            ..self.drawn(data, &salt, uv_map, second, third)
        }
    }

    /// The passes of `configs`, drawn in turn on these coordinates; `lit` says which take the placement's lightmap.
    fn passes(
        &mut self,
        configs: &[ShaderConfig],
        lit: &[bool],
        uv_map: Option<u32>,
        extra: (Option<u32>, Option<u32>),
    ) -> Vec<MaterialPass> {
        configs
            .iter()
            .zip(lit)
            .filter_map(|(c, &lightmapped)| {
                let pass = self.pass(c, uv_map, extra)?;
                Some(MaterialPass {
                    lightmapped,
                    ..pass
                })
            })
            .collect()
    }

    /// A config drawn after the first of its preset as its own pass (module docs, "Passes"; RFC 0013 amendment 26), on
    /// the mesh's coordinates `uv_map`: `None` for a class without a pass program, or whose own texture is on other
    /// coordinates. A shade pass without a base texture is not drawn, as the first one is not; its shade textures on
    /// the UV map `second` are read on the part's second coordinates (T04-084).
    fn pass(
        &mut self,
        config: &ShaderConfig,
        uv_map: Option<u32>,
        extra: (Option<u32>, Option<u32>),
    ) -> Option<MaterialPass> {
        let float = |member: u32, default: f32| match config.param(member) {
            Some(Param::Float(v)) if v.is_finite() => *v,
            _ => default,
        };
        let colour = |member: u32, default: u32| {
            let c = match config.param(member) {
                Some(Param::Color(c)) => *c,
                _ => default,
            };
            [16, 8, 0, 24].map(|s| ((c >> s) & 0xFF) as f32 / 255.0)
        };
        let blend = match config.common_param(1) {
            Some(Param::BlendType(b)) => ParticleBlend::from_gfu(*b),
            _ => ParticleBlend::Opaque,
        };
        let full_bright = matches!(config.common_param(8), Some(Param::Bool(true)));
        let alpha = match alpha_of(config) {
            AlphaMode::Blend => AlphaMode::Opaque,
            a => a,
        };
        // A texture on the mesh's coordinates or on its second ones, with the tiling of the four members from `tiling`.
        let mut tiled = |member: u32, tiling: u32| {
            let map = config.uv_map_of(member);
            let second_uv = map != uv_map;
            if second_uv && (map.is_none() || map != extra.0) {
                return None;
            }
            let texture = self.texture_param(config, member)?;
            Some(TiledTexture {
                texture,
                uv: [
                    float(tiling, 1.0),
                    float(tiling + 1, 1.0),
                    float(tiling + 2, 0.0),
                    float(tiling + 3, 0.0),
                ],
                second_uv,
            })
        };
        let (texture, program) = match config.args_class.as_str() {
            "CShadeShaderArgs" => {
                // T04-119: a base texture on the part's second coordinates is drawn as a shade texture there, the
                // pass's base being one of its layers on the mesh's own coordinates.
                let swapped;
                let config = if config.uv_map_of(10) == uv_map || is_plain_shade(config) {
                    config
                } else {
                    swapped = swap_base_with_layer(config, uv_map, extra.0)?;
                    &swapped
                };
                let texture = if is_plain_shade(config) {
                    self.mid_grey()
                } else {
                    self.texture_param(config, 10)?
                };
                (
                    Some(texture),
                    PassProgram::Shade(self.shade(config, uv_map, extra)?),
                )
            }
            "CBlendShaderArgs" => {
                let look = self.blend_layers(config, uv_map, extra)?;
                (self.texture_param(config, 10), PassProgram::Shade(look))
            }
            "CPixelightShaderArgs" => {
                // Its diffuse texture is on the mesh's coordinates only (T04-106).
                if config.uv_map_of(10) != uv_map {
                    return None;
                }
                let normal = tiled(20, 22);
                let texture = self.texture_param(config, 10)?;
                // T04-134. The parallax variant's reach, as the reflection program's below.
                let bump_strength = float(5, 1.0).clamp(0.0, 1.0);
                let reach = bump_strength * float(31, 1.0).clamp(0.0, 2.0);
                // It moves the diffuse map's coordinates too, so it needs both maps on the same ones.
                let height = if normal.is_some_and(|n| !n.second_uv) && reach > 0.0 {
                    self.texture_param(config, 30).map(|texture| HeightMap {
                        texture,
                        scale: reach * 0.04,
                        bias: reach * -0.02,
                    })
                } else {
                    None
                };
                let specular = colour(40, 0xFF7F_7F7F);
                let base = (
                    [float(12, 1.0), float(13, 1.0)],
                    [float(14, 0.0), float(15, 0.0)],
                    float(17, 0.0),
                );
                let program = PassProgram::NormalMapped(NormalMappedMaterial {
                    colour: colour(1, 0xFF7F_7F7F),
                    base_uv: ShadeMaterial::mapping(base.0, base.1, base.2),
                    normal,
                    bump_strength,
                    specular_colour: [specular[0], specular[1], specular[2]],
                    power: float(42, 10.0).clamp(1.0, 127.0),
                    height,
                    blend,
                    // T04-135: a waterfall's scrolling maps.
                    animation: shade_animation(config, base, pixelight_target),
                });
                (Some(texture), program)
            }
            "CSpecularShaderArgs" => {
                let has = |m: u32| {
                    matches!(
                        config.param(m),
                        Some(Param::Texture(TextureRef::External(_)))
                    )
                };
                if has(21) && config.uv_map_of(21) != uv_map {
                    return None;
                }
                let detail = tiled(10, 12);
                let shade = tiled(30, 32);
                let texture = self.texture_param(config, 21);
                let base = (
                    [float(23, 1.0), float(24, 1.0)],
                    [float(25, 0.0), float(26, 0.0)],
                    float(28, 0.0),
                );
                let specular = colour(9, 0xFF7F_7F7F);
                (
                    texture,
                    PassProgram::Specular(SpecularMaterial {
                        colour: colour(20, 0xFF00_0000),
                        specular_colour: [specular[0], specular[1], specular[2]],
                        power: float(8, 10.0).clamp(1.0, 127.0),
                        gloss: float(1, 0.5).clamp(0.0, 1.0),
                        full_bright,
                        blend,
                        base_uv: ShadeMaterial::mapping(base.0, base.1, base.2),
                        detail,
                        shade,
                        // T04-154: a conveyor's belt.
                        animation: shade_animation(config, base, specular_target),
                    }),
                )
            }
            "CReflectionShaderArgs" => {
                let bump = tiled(20, 23);
                let shade = tiled(10, 13);
                let cube = self.texture_param(config, 2);
                let fresnel = float(5, 0.0).clamp(-1.0, 1.0);
                let angle = float(6, 90.0).clamp(0.0, 90.0);
                let bump_power = float(27, 1.0).clamp(0.0, 2.0);
                // T04-083: the parallax variant, with a height map (`.30`) read at the bump map's coordinates and a
                // coefficient (`.31`) times the bump power above zero; its offset is that product times 0.04 and
                // -0.02.
                let reach = bump_power * float(31, 1.0).clamp(0.0, 2.0);
                let height = if bump.is_some() && reach > 0.0 {
                    self.texture_param(config, 30).map(|texture| HeightMap {
                        texture,
                        scale: reach * 0.04,
                        bias: reach * -0.02,
                    })
                } else {
                    None
                };
                (
                    None,
                    PassProgram::Reflection(ReflectionMaterial {
                        colour: colour(1, 0xFF7F_7F7F),
                        cube,
                        fresnel: [
                            angle / 90.0 * fresnel,
                            if fresnel > 0.0 { 1.0 - fresnel } else { 1.0 },
                        ],
                        bump,
                        bump_power,
                        shade,
                        shade_strength: float(12, 0.5).clamp(0.0, 1.0),
                        height,
                        full_bright,
                        blend,
                        // T04-154: a swamp's ripples, the glow of a switch to press.
                        animation: shade_animation(
                            config,
                            ([1.0; 2], [0.0; 2], 0.0),
                            reflection_target,
                        ),
                    }),
                )
            }
            _ => return None,
        };
        Some(MaterialPass {
            texture,
            alpha,
            program,
            replaces_base: false,
            double_sided: double_sided(config),
            lightmapped: false,
        })
    }

    /// The texture `config` names in `member`, if any (an unusable path is reported and left out).
    fn texture_param(&mut self, config: &ShaderConfig, member: u32) -> Option<u32> {
        match config.param(member) {
            Some(Param::Texture(TextureRef::External(raw))) => match VfsPath::new(raw) {
                Ok(p) => Some(self.texture_id(p)),
                Err(e) => {
                    self.skip(format!("texture `{raw}`: {e}"));
                    None
                }
            },
            _ => None,
        }
    }

    /// The texture of an empty slot, as in the original (T04-136): twice it is white, so that a material's colour shows
    /// as it is.
    fn mid_grey(&mut self) -> u32 {
        match VfsPath::new(MID_GREY) {
            Ok(p) => self.texture_id(p),
            // Not reached: the name is a valid path.
            Err(_) => 0,
        }
    }

    /// A shade config's own settings (module docs, "Shade materials"). `uv_map` is the UV map of the mesh's coordinates, `second` that of the
    /// part's second ones when it has them ([`second_uv_map`]).
    fn shade(
        &mut self,
        config: &ShaderConfig,
        uv_map: Option<u32>,
        (second, third): (Option<u32>, Option<u32>),
    ) -> Option<ShadeMaterial> {
        let float = |member: u32, default: f32| match config.param(member) {
            Some(Param::Float(v)) if v.is_finite() => *v,
            _ => default,
        };
        let texture_path = |member: u32| match config.param(member) {
            Some(Param::Texture(TextureRef::External(raw))) => Some(raw.clone()),
            _ => None,
        };
        let stored = |c: u32| [16, 8, 0, 24].map(|s| ((c >> s) & 0xFF) as f32 / 255.0);
        // A gradient on the constant colour replaces it every frame; the colour given is the start of its cycle.
        let colour = config
            .modifiers
            .iter()
            .filter(|m| m.target.eq_ignore_ascii_case("constant color"))
            .find_map(|m| m.gradient_colour(0.0))
            .or(match config.param(1) {
                Some(Param::Color(c)) => Some(*c),
                _ => None,
            })
            .unwrap_or(0xFF7F_7F7F);
        let add_colour = match config.param(6) {
            Some(Param::Color(c)) => *c,
            _ => 0,
        };
        let blend = match config.common_param(1) {
            Some(Param::BlendType(b)) => ParticleBlend::from_gfu(*b),
            _ => ParticleBlend::Opaque,
        };
        // The texture groups after the base, the empty ones left out (the game binds them in this order); with an
        // add colour the last one is the illumination texture.
        let mut groups: Vec<(u32, String)> = [20, 30, 40]
            .into_iter()
            .filter_map(|g| texture_path(g).map(|p| (g, p)))
            .collect();
        let add_group = ((add_colour >> 24) != 0).then(|| groups.pop()).flatten();
        // On the base texture's coordinates, on the part's second ones (T04-072) or on its third ones (T04-086); a layer
        // on another set is left out.
        let other = |group: u32| config.uv_map_of(group) != uv_map;
        let on_third =
            |group: u32| other(group) && third.is_some() && config.uv_map_of(group) == third;
        let on_second = |group: u32| other(group) && !on_third(group);
        let mut layer = |(group, raw): (u32, String), colour: [f32; 4]| {
            if on_second(group) && (second.is_none() || config.uv_map_of(group) != second) {
                return None;
            }
            let texture = match VfsPath::new(&raw) {
                Ok(p) => self.texture_id(p),
                Err(e) => {
                    self.skip(format!("texture `{raw}`: {e}"));
                    return None;
                }
            };
            Some(MaterialLayer {
                texture,
                colour,
                uv: [
                    float(group + 2, 1.0),
                    float(group + 3, 1.0),
                    float(group + 4, 0.0),
                    float(group + 5, 0.0),
                ],
            })
        };
        // Which material texture each texture group became, for the modifiers that move one.
        let mut slots = vec![(10, ShadeLayer::Base)];
        slots.extend(
            groups
                .iter()
                .enumerate()
                .map(|(i, (g, _))| (*g, ShadeLayer::Shade(i as u8))),
        );
        slots.extend(add_group.as_ref().map(|(g, _)| (*g, ShadeLayer::Add)));
        let mut shades = [None; 3];
        let mut second_uv = [false; 4];
        let mut third_uv = [false; 4];
        for (((slot, flag), flag3), g) in shades
            .iter_mut()
            .zip(&mut second_uv)
            .zip(&mut third_uv)
            .zip(groups)
        {
            let group = g.0;
            *slot = layer(g, [0.5; 4]);
            *flag = slot.is_some() && on_second(group);
            *flag3 = slot.is_some() && on_third(group);
        }
        let strength = ((add_colour >> 24) & 0xFF) as f32 / 255.0;
        let add = add_group.and_then(|g| {
            let c = stored(add_colour);
            second_uv[3] = on_second(g.0);
            third_uv[3] = on_third(g.0);
            layer(g, [c[0] * strength, c[1] * strength, c[2] * strength, 1.0])
        });
        second_uv[3] &= add.is_some();
        third_uv[3] &= add.is_some();
        let base = (
            [float(12, 1.0), float(13, 1.0)],
            [float(14, 0.0), float(15, 0.0)],
            float(17, 0.0),
        );
        let animation = shade_animation(config, base, |name| {
            shade_target(name, |group| {
                slots.iter().find(|(g, _)| *g == group).map(|(_, l)| *l)
            })
        });
        Some(ShadeMaterial {
            colour: stored(colour),
            full_bright: matches!(config.common_param(8), Some(Param::Bool(true))),
            blend,
            base_uv: ShadeMaterial::mapping(base.0, base.1, base.2),
            shades,
            add,
            second_uv,
            third_uv,
            layers: None,
            animation,
        })
    }

    /// A blend-layers config (`CBlendShaderArgs`, `mtr.md` "Blend layers"; T04-133) as a shade material that combines
    /// its textures its own way, the first one the base texture. `None` when a texture its masks need is missing or on
    /// coordinates the part does not carry (`uv_map` the mesh's, then its second and third ones).
    fn blend_layers(
        &mut self,
        config: &ShaderConfig,
        uv_map: Option<u32>,
        (second, third): (Option<u32>, Option<u32>),
    ) -> Option<ShadeMaterial> {
        let float = |member: u32, default: f32| match config.param(member) {
            Some(Param::Float(v)) if v.is_finite() => *v,
            _ => default,
        };
        let on = |member: u32| matches!(config.param(member), Some(Param::Bool(true)));
        // Which coordinates a texture is on: neither flag for the mesh's own.
        let set = |group: u32| {
            let map = config.uv_map_of(group);
            if map == uv_map {
                Some((false, false))
            } else if second.is_some() && map == second {
                Some((true, false))
            } else if third.is_some() && map == third {
                Some((false, true))
            } else {
                None
            }
        };
        self.texture_param(config, 10)?;
        let (base_second_uv, base_third_uv) = set(10)?;
        let mut shades = [None; 3];
        let mut second_uv = [false; 4];
        let mut third_uv = [false; 4];
        let mut textures = 1;
        for (i, group) in [20, 30, 40].into_iter().enumerate() {
            let Some(texture) = self.texture_param(config, group) else {
                break;
            };
            (second_uv[i], third_uv[i]) = set(group)?;
            let tiling = if group == 40 { group + 2 } else { group + 4 };
            shades[i] = Some(MaterialLayer {
                texture,
                colour: [0.5; 4],
                uv: [
                    float(tiling, 1.0),
                    float(tiling + 1, 1.0),
                    float(tiling + 2, 0.0),
                    float(tiling + 3, 0.0),
                ],
            });
            textures += 1;
        }
        let masks = [10, 20, 30].map(|g| on(g + 2));
        let layers = BlendLayers {
            masks,
            mask_shades: [10, 20, 30].map(|g| on(g + 2) && on(g + 3)),
            base_second_uv,
            base_third_uv,
        };
        if !layers.is_drawable(textures) {
            return None;
        }
        let colour = match config.param(1) {
            Some(Param::Color(c)) => *c,
            _ => 0xFF7F_7F7F,
        };
        let base = (
            [float(14, 1.0), float(15, 1.0)],
            [float(16, 0.0), float(17, 0.0)],
            float(19, 0.0),
        );
        let animation = shade_animation(config, base, |name| {
            shade_target(name, |group| match group {
                10 => Some(ShadeLayer::Base),
                g => {
                    let i = (g / 10 - 2) as usize;
                    shades[i].map(|_| ShadeLayer::Shade(i as u8))
                }
            })
        });
        Some(ShadeMaterial {
            colour: [16, 8, 0, 24].map(|s| ((colour >> s) & 0xFF) as f32 / 255.0),
            full_bright: matches!(config.common_param(8), Some(Param::Bool(true))),
            blend: match config.common_param(1) {
                Some(Param::BlendType(b)) => ParticleBlend::from_gfu(*b),
                _ => ParticleBlend::Opaque,
            },
            base_uv: ShadeMaterial::mapping(base.0, base.1, base.2),
            shades,
            add: None,
            second_uv,
            third_uv,
            layers: Some(layers),
            animation,
        })
    }

    /// A water config as a water surface (module docs, "Water").
    fn water(&mut self, config: &ShaderConfig) -> WaterMaterial {
        let float = |member: u32, default: f32| match config.param(member) {
            Some(Param::Float(v)) if v.is_finite() => *v,
            _ => default,
        };
        let mut texture = |member: u32| match config.param(member) {
            Some(Param::Texture(TextureRef::External(raw))) => match VfsPath::new(raw) {
                Ok(p) => Some(self.texture_id(p)),
                Err(e) => {
                    self.skip(format!("texture `{raw}`: {e}"));
                    None
                }
            },
            _ => None,
        };
        let reflection = texture(2);
        let layer = |texture: Option<u32>, group: u32| {
            texture.map(|texture| MaterialLayer {
                texture,
                colour: [0.5, 0.5, 0.5, 1.0],
                uv: [
                    float(group + 2, 1.0),
                    float(group + 3, 1.0),
                    float(group + 4, 0.0),
                    float(group + 5, 0.0),
                ],
            })
        };
        let mask = texture(10);
        let bump = texture(20);
        let colour = match config.param(1) {
            Some(Param::Color(c)) => [16, 8, 0, 24].map(|s| ((c >> s) & 0xFF) as f32 / 255.0),
            _ => [0.5, 0.5, 0.5, 0.5],
        };
        // The waves' groups `.30` to `.60`: height, length, direction, offset.
        let waves = [30, 40, 50, 60].map(|g| {
            [
                float(g, 0.0),
                float(g + 1, 1.0),
                float(g + 2, 0.0),
                float(g + 3, 0.0),
            ]
        });
        let tracks = material_tracks(config, water_target);
        // T04-136: without an image to reflect the surface is its mask's pattern in its colour (the cloth of flags).
        let reflection = reflection.unwrap_or_else(|| self.mid_grey());
        WaterMaterial {
            reflection,
            // The mask's group has no tiling members.
            mask: mask.map(|texture| MaterialLayer {
                texture,
                colour: [0.5, 0.5, 0.5, 1.0],
                uv: [1.0, 1.0, 0.0, 0.0],
            }),
            bump: layer(bump, 20),
            bump_rotation: float(27, 0.0),
            // The original's clamps (it applies them every frame; no modifier moves these).
            scattering: float(28, 0.0).clamp(0.0, 1.0),
            colour,
            fresnel: float(3, 0.0).clamp(0.0, 1.0),
            ripple: float(8, 0.0).clamp(0.0, 2.0),
            waves,
            wave_strength: float(7, 0.0).clamp(0.0, 2.0),
            flatness: float(6, 1.0).max(1.0),
            full_bright: matches!(config.common_param(8), Some(Param::Bool(true))),
            opaque: alpha_of(config) != AlphaMode::Blend,
            one_sided: !double_sided(config),
            animation: (!tracks.is_empty()).then(|| Arc::new(WaterAnimation { tracks })),
        }
    }

    /// A terrain config as a layered material (module docs, "Layered ground"); `None` without a mask texture or
    /// without any layer.
    fn layered(&mut self, config: &ShaderConfig) -> Option<LayeredMaterial> {
        let float = |member: u32, default: f32| match config.param(member) {
            Some(Param::Float(v)) if v.is_finite() => *v,
            _ => default,
        };
        let mut texture = |member: u32| match config.param(member) {
            Some(Param::Texture(TextureRef::External(raw))) => match VfsPath::new(raw) {
                Ok(p) => Some(self.texture_id(p)),
                Err(e) => {
                    self.skip(format!("texture `{raw}`: {e}"));
                    None
                }
            },
            _ => None,
        };
        let mask = texture(1)?;
        let mut layer = |group: u32| {
            let texture = texture(group)?;
            let colour = match config.param(group + 6) {
                Some(Param::Color(c)) => [16, 8, 0, 24].map(|s| ((c >> s) & 0xFF) as f32 / 255.0),
                _ => [0.5, 0.5, 0.5, 1.0],
            };
            Some(MaterialLayer {
                texture,
                colour,
                uv: [
                    float(group + 2, 1.0),
                    float(group + 3, 1.0),
                    float(group + 4, 0.0),
                    float(group + 5, 0.0),
                ],
            })
        };
        let mut layers = [10, 20].map(&mut layer).to_vec();
        // The original adds the layers from the third on while each has a texture and stops at the first without one.
        for group in [30, 40, 50] {
            let before = layers.len() == 2 || layers.last().is_some_and(Option::is_some);
            layers.push(before.then(|| layer(group)).flatten());
        }
        let layers: [Option<MaterialLayer>; 5] = std::array::from_fn(|i| layers[i]);
        let shades = [60, 70].map(&mut layer);
        // A modifier on a texture that is not drawn changes nothing seen; it is left out.
        let drawn = |t: &LayeredTarget| {
            let t = usize::from(t.texture);
            layers
                .get(t)
                .or_else(|| shades.get(t - 5))
                .is_some_and(Option::is_some)
        };
        let tracks: Vec<_> = material_tracks(config, layered_target)
            .into_iter()
            .filter(|t| drawn(&t.target))
            .collect();
        layers.iter().any(Option::is_some).then(|| LayeredMaterial {
            mask,
            mask_uv: [float(3, 1.0), float(4, 1.0), float(5, 0.0), float(6, 0.0)],
            layers,
            turns: [float(28, 0.0), float(38, 0.0)],
            shades,
            animation: (!tracks.is_empty()).then(|| Arc::new(LayeredAnimation { tracks })),
        })
    }

    fn intern(&mut self, data: MaterialData) -> u32 {
        self.intern_salted(data, "")
    }

    /// The material of each part (`own`, the parts' own materials) for a placement handing down `frame` (T04-077):
    /// each part's material rebuilt from the preset recorded for it; `None` when that changes none. A part without
    /// a recorded preset (the glass pane, the grey stand-in) keeps its own.
    fn placement_materials(&mut self, own: &[u32], frame: &Frame) -> Option<Vec<u32>> {
        let set: Vec<u32> = own
            .iter()
            .map(|&m| match self.material_presets.get(&m).cloned() {
                Some((preset, PresetUse::Surface)) => {
                    self.material_in(Some(&preset), frame).material
                }
                Some((preset, PresetUse::Glass)) => self.glass_in(&preset, frame).0,
                Some((preset, PresetUse::Over)) => {
                    self.over_in(&preset, frame).0.map_or(m, |d| d.material)
                }
                None => m,
            })
            .collect();
        (set != own).then_some(set)
    }

    /// [`Loader::intern`], kept apart from an equal material with another `salt`.
    fn intern_salted(&mut self, data: MaterialData, salt: &str) -> u32 {
        let next = index_u32(self.materials.len());
        let mut key = material_key(&data);
        key.5.push_str(salt);
        let id = *self.material_ids.entry(key).or_insert(next);
        if id == next {
            self.materials.push(data);
        }
        id
    }

    fn texture_id(&mut self, path: VfsPath) -> u32 {
        let next = index_u32(self.texture_paths.len());
        *self.texture_ids.entry(path.clone()).or_insert_with(|| {
            self.texture_paths.push(path);
            next
        })
    }

    /// [`Self::read_textures`], all of them together.
    fn textures(&mut self, options: &LoadOptions) -> Vec<TextureData> {
        let mut textures = Vec::with_capacity(self.texture_paths.len());
        self.read_textures(options.max_texture_size, |texture| textures.push(texture));
        textures
    }

    /// Read and convert the textures named so far, in their order; white for one that cannot be read. They are taken
    /// off the list.
    fn read_textures(&mut self, max: u32, mut take: impl FnMut(TextureData)) {
        let vfs = self.vfs;
        let read = |path: &VfsPath| {
            if path.as_str() == MID_GREY {
                return Ok(TextureData::solid([128, 128, 128, 255]));
            }
            vfs.read(path)
                .and_then(|b| Texture::from_bytes(&b))
                .map_err(|e| e.to_string())
                .and_then(|t| texture_data(&t, max))
        };
        let paths = std::mem::take(&mut self.texture_paths);
        in_order(&paths, KEPT, read, |path, texture| {
            take(texture.unwrap_or_else(|why| {
                self.skip(format!("texture `{}`: {why} (drawn white)", path.as_str()));
                TextureData::solid([255; 4])
            }));
        });
    }

    fn spawn(&mut self, marker: &Marker) -> Option<SpawnPoint> {
        let yaw = yaw_of(marker.rotation.normalize());
        if marker.translation.is_finite() && yaw.is_finite() {
            Some(SpawnPoint {
                position: marker.translation,
                yaw,
            })
        } else {
            self.skip(format!(
                "marker {} ({}): unusable placement {:?} {}",
                marker.serial, marker.name, marker.rotation, marker.translation
            ));
            None
        }
    }
}

/// Glass for whoever does not draw refraction (T04-078: a glass part's material has a [`RefractionMaterial`] over
/// this): a faint pane, so that a glass thing is seen.
const GLASS: MaterialData = MaterialData {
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

/// Whether a preset refracts on PC and is not water: rivers and pools refract too, and their
/// look is not this stand-in's business.
fn is_glass(material: &Material) -> bool {
    let has = |class: &str| {
        material
            .configs
            .iter()
            .any(|c| c.platform_mask & 0x1 != 0 && c.args_class == class)
    };
    has("CRefractionShaderArgs") && !has("CWaterShaderArgs")
}

/// The name the loader gives the texture of an empty slot (`Loader::mid_grey`): no file of the game.
const MID_GREY: &str = "ss2rs/mid_grey";

/// A shade config without a base texture (T04-136): a surface of one colour (lamps, light panels, bouncers), or of its
/// shade textures alone.
fn is_plain_shade(config: &ShaderConfig) -> bool {
    config.args_class == "CShadeShaderArgs"
        && !matches!(
            config.param(10),
            Some(Param::Texture(TextureRef::External(_)))
        )
}

/// The coordinates a plain shade config is drawn on: its first texture's, or without one those its empty base names.
fn plain_shade_uv_map(config: &ShaderConfig) -> Option<u32> {
    [20, 30, 40, 10]
        .into_iter()
        .find(|m| {
            *m == 10
                || matches!(
                    config.param(*m),
                    Some(Param::Texture(TextureRef::External(_)))
                )
        })
        .and_then(|m| config.uv_map_of(m))
}

/// Whether a preset's first config is drawn by its own pass program in place of the plain base draw (module docs,
/// "Passes"; T04-082, T04-134): a specular, reflection or normal-mapped config.
fn program_first(config: &ShaderConfig) -> bool {
    matches!(
        config.args_class.as_str(),
        "CSpecularShaderArgs" | "CReflectionShaderArgs" | "CPixelightShaderArgs"
    )
}

/// The coordinates a specular, reflection or normal-mapped config is drawn on: those of its first texture of the diffuse, bump,
/// detail and shade maps it has (`None` without one).
fn program_uv_map(config: &ShaderConfig) -> Option<u32> {
    let members: &[u32] = match config.args_class.as_str() {
        "CPixelightShaderArgs" => &[10],
        _ => program_maps(config),
    };
    members
        .iter()
        .find(|m| names_a_texture(config, **m))
        .and_then(|m| config.uv_map_of(*m))
}

/// The members of the maps a specular, reflection or normal-mapped config is drawn with, the one that is laid on the
/// mesh's own coordinates first; none for the other classes.
fn program_maps(config: &ShaderConfig) -> &'static [u32] {
    match config.args_class.as_str() {
        "CSpecularShaderArgs" => &[21, 10, 30],
        "CReflectionShaderArgs" => &[20, 10],
        "CPixelightShaderArgs" => &[10, 20],
        _ => &[],
    }
}

/// The modifiers of `configs` that may take a value handed down, as text that tells materials apart; empty without any.
fn values_taken<'c>(configs: impl Iterator<Item = &'c ShaderConfig>) -> String {
    let taken: Vec<&ss2_format_mtr::Modifier> = configs
        .flat_map(|c| &c.modifiers)
        .filter(|m| m.class == "CConstantShaderModifier" || !m.source.is_empty())
        .collect();
    if taken.is_empty() {
        String::new()
    } else {
        format!("{taken:?}")
    }
}

/// The configs drawn over a preset's first one as they are read in `outer`, and whether each takes the placement's
/// lightmap (T04-142).
fn later_configs(configs: &[&ShaderConfig], outer: &Frame) -> (Vec<ShaderConfig>, Vec<bool>) {
    configs
        .iter()
        .map(|c| (frame::effective(c, outer), frame::takes_lightmap(c, outer)))
        .unzip()
}

/// Whether both sides of a config's surface are drawn (T04-141): the original leaves out the back of one that is not
/// "double sided", the default.
fn double_sided(config: &ShaderConfig) -> bool {
    matches!(config.common_param(7), Some(Param::Bool(true)))
}

/// The alpha mode of a config (`mtr.md`, "Common parameters"): a blend type above `0x1F4`
/// blends; otherwise the alpha test switch `.5` masks at `.6`.
fn alpha_of(config: &ShaderConfig) -> AlphaMode {
    if let Some(Param::BlendType(b)) = config.common_param(1)
        && *b > BLEND_NONE
    {
        return AlphaMode::Blend;
    }
    if let Some(Param::Bool(true)) = config.common_param(5) {
        let cutoff = match config.common_param(6) {
            Some(Param::Float(f)) if f.is_finite() => f.clamp(0.0, 1.0),
            _ => 0.5,
        };
        return AlphaMode::Mask { cutoff };
    }
    AlphaMode::Opaque
}

/// Every UV map id `material` uses: of all its configs, the UV map of each texture group whose
/// texture is not empty (`mtr.md`: the UV map id is the member after its texture, "UV map ids").
/// The animating modifiers of `config` (RFC 0013 amendment 22): every gradient and float graph whose target the
/// shader class names (`target` turns a name into what it moves), in the config's order; `None` without one. `base`
/// is the base texture's stretch, offset and turn. `config` is already read in its frame (`frame::effective`): each
/// curve here is the one that won its argument, named by the argument.
fn shade_animation(
    config: &ShaderConfig,
    base: ([f32; 2], [f32; 2], f32),
    target: impl Fn(&str) -> Option<ShadeTarget>,
) -> Option<Arc<ShadeAnimation>> {
    let animation = ShadeAnimation {
        tracks: material_tracks(config, target),
        base,
    };
    (!animation.tracks.is_empty() && animation.is_valid()).then(|| Arc::new(animation))
}

/// Every gradient and float graph modifier of `config` whose target `target` turns into a value of the look, in the
/// config's order (RFC 0013 amendments 22 and 23).
fn material_tracks<T>(
    config: &ShaderConfig,
    target: impl Fn(&str) -> Option<T>,
) -> Vec<MaterialTrack<T>> {
    config
        .modifiers
        .iter()
        .filter_map(|m| {
            let target = target(&m.target)?;
            let curve = if let Some(g) = &m.graph {
                MaterialCurve::Graph(GraphCurve {
                    kind: match g.kind {
                        ss2_format_mtr::GraphKind::Linear { frequency } => {
                            GraphKind::Linear { frequency }
                        }
                        ss2_format_mtr::GraphKind::Sine => GraphKind::Sine,
                        ss2_format_mtr::GraphKind::Ramp => GraphKind::Ramp,
                        ss2_format_mtr::GraphKind::Steps { steps } => GraphKind::Steps { steps },
                        ss2_format_mtr::GraphKind::Random { seed } => GraphKind::Random { seed },
                        ss2_format_mtr::GraphKind::Value => GraphKind::Value,
                    },
                    stretch: g.stretch,
                    points: g.points.clone(),
                })
            } else if m.class == "CGradientShaderModifier" && !m.gradient.is_empty() {
                MaterialCurve::Gradient(m.gradient.clone())
            } else {
                return None;
            };
            Some(MaterialTrack {
                target,
                period: m.period.filter(|p| p.is_finite()).unwrap_or(0.0),
                curve,
            })
        })
        .filter(MaterialTrack::is_valid)
        .collect()
}

/// What a `CWaterShaderArgs` argument named `name` is (`mtr.md`, "Modifiers"), for the ones the water surface is drawn
/// with.
fn water_target(name: &str) -> Option<WaterTarget> {
    let name = name.to_ascii_lowercase();
    Some(match name.as_str() {
        "constant color" => WaterTarget::Colour,
        "bump stretch u" => WaterTarget::BumpStretch { axis: 0 },
        "bump stretch v" => WaterTarget::BumpStretch { axis: 1 },
        "bump offset u" => WaterTarget::BumpOffset { axis: 0 },
        "bump offset v" => WaterTarget::BumpOffset { axis: 1 },
        "bump rotation" => WaterTarget::BumpRotation,
        _ => {
            let (wave, what) = name.split_once(" wave ")?;
            let wave: u8 = wave.parse().ok().filter(|w| (1..=4).contains(w))?;
            let value = match what {
                "height" => 0,
                "length" => 1,
                "direction" => 2,
                "offset" => 3,
                _ => return None,
            };
            WaterTarget::Wave {
                wave: wave - 1,
                value,
            }
        }
    })
}

/// What a `CRefractionShaderArgs` argument named `name` is (T04-078), for the ones a refracting surface is drawn with:
/// its colour and the bump map's tiling, as a water surface's.
fn refraction_target(name: &str) -> Option<WaterTarget> {
    Some(match name.to_ascii_lowercase().as_str() {
        "refraction color" => WaterTarget::Colour,
        "bump stretch u" => WaterTarget::BumpStretch { axis: 0 },
        "bump stretch v" => WaterTarget::BumpStretch { axis: 1 },
        "bump offset u" => WaterTarget::BumpOffset { axis: 0 },
        "bump offset v" => WaterTarget::BumpOffset { axis: 1 },
        _ => return None,
    })
}

/// What a `CTerrainShaderArgs` argument named `name` is (`N layer stretch U` ... `N layer offset V` for the layers 1
/// to 5, `N shade ...` for the shades 1 and 2), for the tilings the layered ground is drawn with.
fn layered_target(name: &str) -> Option<LayeredTarget> {
    let name = name.to_ascii_lowercase();
    let mut words = name.split(' ');
    let n: u8 = words.next()?.parse().ok()?;
    let texture = match (words.next()?, n) {
        ("layer", 1..=5) => n - 1,
        ("shade", 1..=2) => n + 4,
        _ => return None,
    };
    let value = match (words.next()?, words.next()?) {
        ("stretch", "u") => 0,
        ("stretch", "v") => 1,
        ("offset", "u") => 2,
        ("offset", "v") => 3,
        _ => return None,
    };
    words
        .next()
        .is_none()
        .then_some(LayeredTarget { texture, value })
}

/// What a shade config's argument named `name` is (`mtr.md`, "Modifiers": the names of `CShadeShaderArgs`), `layer`
/// telling which material texture a texture group (`.20`, `.30`, `.40`) became; `None` for one that is not drawn.
fn shade_target(name: &str, layer: impl Fn(u32) -> Option<ShadeLayer>) -> Option<ShadeTarget> {
    let name = name.to_ascii_lowercase();
    match name.as_str() {
        "constant color" => return Some(ShadeTarget::Colour),
        "illumination" => return Some(ShadeTarget::AddColour),
        "0 rotation" => return Some(ShadeTarget::Rotation),
        _ => {}
    }
    let (group, what) = name.split_once(' ')?;
    let group: u32 = group.parse().ok().filter(|g| *g <= 3)?;
    let layer = layer((group + 1) * 10)?;
    match what {
        "offset u" => Some(ShadeTarget::Offset { layer, axis: 0 }),
        "offset v" => Some(ShadeTarget::Offset { layer, axis: 1 }),
        "stretch u" => Some(ShadeTarget::Stretch { layer, axis: 0 }),
        "stretch v" => Some(ShadeTarget::Stretch { layer, axis: 1 }),
        _ => None,
    }
}

/// What a `CPixelightShaderArgs` argument named `name` is, for the ones that move or recolour its maps; its normal map
/// counts as the first shade texture.
fn pixelight_target(name: &str) -> Option<ShadeTarget> {
    let maps = [
        ("diffuse", ShadeLayer::Base),
        ("normal", ShadeLayer::Shade(0)),
    ];
    program_target(name, "constant color", &maps)
}

/// What a `CSpecularShaderArgs` argument named `name` is, as [`pixelight_target`]; its detail map counts as the first
/// shade texture, its shade map as the second.
fn specular_target(name: &str) -> Option<ShadeTarget> {
    let maps = [
        ("diffuse", ShadeLayer::Base),
        ("detail", ShadeLayer::Shade(0)),
        ("shade", ShadeLayer::Shade(1)),
    ];
    program_target(name, "diffuse color", &maps)
}

/// What a `CReflectionShaderArgs` argument named `name` is, as [`pixelight_target`]; its bump map counts as the first
/// shade texture, its shade map as the second.
fn reflection_target(name: &str) -> Option<ShadeTarget> {
    let maps = [
        ("bump", ShadeLayer::Shade(0)),
        ("shade", ShadeLayer::Shade(1)),
    ];
    program_target(name, "reflection color", &maps)
}

/// What the argument `name` of a pass program moves: its `colour`, or the tiling (and the base map's turn) of one of its
/// `maps`, each by the word its arguments start with.
fn program_target(name: &str, colour: &str, maps: &[(&str, ShadeLayer)]) -> Option<ShadeTarget> {
    let name = name.to_ascii_lowercase();
    if name == colour {
        return Some(ShadeTarget::Colour);
    }
    let (map, what) = name.split_once(' ')?;
    let (_, layer) = *maps.iter().find(|(m, _)| *m == map)?;
    Some(match what {
        "offset u" => ShadeTarget::Offset { layer, axis: 0 },
        "offset v" => ShadeTarget::Offset { layer, axis: 1 },
        "stretch u" => ShadeTarget::Stretch { layer, axis: 0 },
        "stretch v" => ShadeTarget::Stretch { layer, axis: 1 },
        "rotation" if layer == ShadeLayer::Base => ShadeTarget::Rotation,
        _ => return None,
    })
}

fn material_uv_ids(material: &Material) -> Vec<u32> {
    material
        .configs
        .iter()
        .flat_map(|c| {
            c.params.iter().filter_map(|(member, p)| match p {
                Param::UvMap(id)
                    if member.checked_sub(1).and_then(|t| c.param(t)).is_some_and(
                        |t| matches!(t, Param::Texture(r) if *r != TextureRef::None),
                    ) =>
                {
                    Some(*id)
                }
                _ => None,
            })
        })
        .collect()
}

/// Whether `material` reads a texture on the part's second coordinates: in its own shade look or in a pass (T04-072,
/// T04-084, T04-154).
fn reads_second_uvs(material: &MaterialData) -> bool {
    let own = material.shade.as_ref();
    own.is_some_and(ShadeMaterial::reads_second_uvs)
        || material.passes.iter().any(|p| p.program.reads_second_uvs())
}

/// Whether `material` reads a shade or add texture on the part's third coordinates (T04-086).
fn reads_third_uvs(material: &MaterialData) -> bool {
    let own = material.shade.as_ref();
    own.is_some_and(ShadeMaterial::reads_third_uvs)
        || material.passes.iter().any(|p| p.program.reads_third_uvs())
}

/// A shade config whose base texture is on another UV map than the pass's `uv_map` (the part's second coordinates,
/// `second`) but that has a shade texture on `uv_map`, with the two exchanged: the shade texture is the base on the
/// mesh's own coordinates and the old base a shade texture on the second ones (T04-119). The shade program multiplies
/// the base, the colour and every shade texture together, so the product is the same; this is how the Prophecy Stone
/// of `1_1_jungle` gets its painting (a modulate pass whose base `Prophecy_colors` is on the `Drawing` map, laid over
/// the stone's detail texture on the `Stone` map). `None` when there is no such shade texture or the config's
/// modifiers move its textures by group.
fn swap_base_with_layer(
    config: &ShaderConfig,
    uv_map: Option<u32>,
    second: Option<u32>,
) -> Option<ShaderConfig> {
    let base_map = config.uv_map_of(10)?;
    if Some(base_map) != second || !config.modifiers.is_empty() {
        return None;
    }
    let group = [20, 30, 40].into_iter().find(|g| {
        matches!(
            config.param(*g),
            Some(Param::Texture(TextureRef::External(_)))
        ) && config.uv_map_of(*g) == uv_map
    })?;
    let mut swapped = config.clone();
    for offset in 0..=5 {
        let (a, b) = (10 + offset, group + offset);
        for (member, _) in &mut swapped.params {
            if *member == a {
                *member = b;
            } else if *member == b {
                *member = a;
            }
        }
    }
    Some(swapped)
}

/// The second UV map `configs` (the configs after the first one drawn, on the coordinates `uv_map`) need for a shade
/// pass whose base texture is swapped with a shade texture ([`swap_base_with_layer`]).
fn swapped_base_map(configs: &[ShaderConfig], uv_map: Option<u32>) -> Option<u32> {
    configs
        .iter()
        .filter(|c| c.args_class == "CShadeShaderArgs")
        .find_map(|c| {
            let map = c.uv_map_of(10).filter(|m| Some(*m) != uv_map)?;
            swap_base_with_layer(c, uv_map, Some(map)).map(|_| map)
        })
}

/// The UV map a config's textures need besides the first one's `uv_map`: that of the first of them on another one (a
/// shade config's shade and add textures, T04-072; the detail, shade or normal map of the other programs, T04-154). An
/// id of 0 names no map of any mesh; like every other id the mesh does not have, it is read at the vertices' positions
/// ([`append_uv_stream`]).
fn second_uv_map(config: &ShaderConfig, uv_map: Option<u32>) -> Option<u32> {
    other_uv_map(config, |m| m != uv_map)
}

/// The UV map of the first shade or add texture of `config` that is on neither the base texture's `uv_map` nor the
/// `second` one (T04-086: the stain `Stain06`): the part's third coordinates, which only the shade program reads.
fn third_uv_map(config: &ShaderConfig, uv_map: Option<u32>, second: Option<u32>) -> Option<u32> {
    second.filter(|_| !program_first(config))?;
    other_uv_map(config, |m| m != uv_map && m != second)
}

/// The second and third UV maps the shade passes `configs` need besides the coordinates `uv_map`: `second` when it is
/// known already, else that of the first shade texture on another map of a pass that is itself on `uv_map`, else the map
/// of a pass whose textures are swapped ([`swap_base_with_layer`]).
fn pass_uv_maps(
    configs: &[ShaderConfig],
    uv_map: Option<u32>,
    second: Option<u32>,
) -> (Option<u32>, Option<u32>) {
    let second = second.or_else(|| {
        on_the_coordinates(configs, uv_map)
            .find_map(|c| second_uv_map(c, uv_map))
            .or_else(|| swapped_base_map(configs, uv_map))
    });
    (second, later_third(configs, uv_map, second))
}

/// The third UV map the passes `configs` need besides `uv_map` and `second`.
fn later_third(configs: &[ShaderConfig], uv_map: Option<u32>, second: Option<u32>) -> Option<u32> {
    on_the_coordinates(configs, uv_map).find_map(|c| third_uv_map(c, uv_map, second))
}

/// Those of `configs` whose own texture is on the coordinates `uv_map`, or may be on others.
fn on_the_coordinates(
    configs: &[ShaderConfig],
    uv_map: Option<u32>,
) -> impl Iterator<Item = &ShaderConfig> {
    configs.iter().filter(move |c| {
        let own = if program_first(c) {
            program_uv_map(c)
        } else {
            c.uv_map_of(10)
        };
        own == uv_map || is_blend_layers(c)
    })
}

/// How many of `configs`, from the first, can be drawn as passes on the coordinates `uv_map` and the part's second and
/// third ones without leaving a texture out (T04-154).
fn fitting(
    configs: &[ShaderConfig],
    uv_map: Option<u32>,
    second: Option<u32>,
    third: Option<u32>,
) -> usize {
    configs
        .iter()
        .take_while(|c| fits(c, uv_map, second, third))
        .count()
}

/// Whether `config` finds the coordinates its textures need among `uv_map` and the part's `second` and `third` ones. A
/// specular, reflection or normal-mapped config does not read the third ones, and its first texture is on `uv_map`.
fn fits(
    config: &ShaderConfig,
    uv_map: Option<u32>,
    second: Option<u32>,
    third: Option<u32>,
) -> bool {
    let on = |group: &u32, sets: &[Option<u32>]| {
        let map = config.uv_map_of(*group);
        !names_a_texture(config, *group) || map.is_none() || sets.contains(&map)
    };
    let carried = |group: u32| on(&group, &[uv_map, second, third]);
    match config.args_class.as_str() {
        "CShadeShaderArgs" => {
            let base = is_plain_shade(config)
                || config.uv_map_of(10) == uv_map
                || swap_base_with_layer(config, uv_map, second).is_some();
            base && [20, 30, 40].into_iter().all(carried)
        }
        "CBlendShaderArgs" => [10, 20, 30, 40].into_iter().all(carried),
        _ if program_first(config) => {
            program_uv_map(config).is_none_or(|m| Some(m) == uv_map)
                && program_maps(config)
                    .iter()
                    .all(|m| on(m, &[uv_map, second]))
        }
        // Not drawn as a pass at all.
        _ => true,
    }
}

/// The coordinates a config is drawn on when it is the first of its part: its own texture's.
fn pass_uv_map(config: &ShaderConfig) -> Option<u32> {
    if program_first(config) {
        program_uv_map(config)
    } else if is_plain_shade(config) {
        plain_shade_uv_map(config)
    } else {
        config.uv_map_of(10)
    }
}

/// Whether `config` names a texture in the slot `member`.
fn names_a_texture(config: &ShaderConfig, member: u32) -> bool {
    matches!(
        config.param(member),
        Some(Param::Texture(TextureRef::External(_)))
    )
}

/// Whether `config` is of the blend-layers class (`mtr.md`, "Blend layers").
fn is_blend_layers(config: &ShaderConfig) -> bool {
    config.args_class == "CBlendShaderArgs"
}

/// The first UV map of a config's textures after its first that `wanted` accepts.
fn other_uv_map(config: &ShaderConfig, wanted: impl Fn(Option<u32>) -> bool) -> Option<u32> {
    // A blend-layers config's first texture may be on other coordinates than the mesh's own too, as a pass.
    let groups: &[u32] = match config.args_class.as_str() {
        "CShadeShaderArgs" => &[20, 30, 40],
        "CBlendShaderArgs" => &[10, 20, 30, 40],
        _ => program_maps(config),
    };
    groups
        .iter()
        .copied()
        .filter(|g| names_a_texture(config, *g))
        .map(|g| config.uv_map_of(g))
        .find(|m| wanted(*m) && m.is_some())
        .flatten()
}

/// The UV map id of a material's terrain mask (`mtr.md`: `CTerrainShaderArgs.2`) or water shade mask
/// (`CWaterShaderArgs.11`) on PC, if it has one.
fn mask_uv_map(material: &Material) -> Option<u32> {
    material
        .configs
        .iter()
        .filter(|c| c.platform_mask & 0x1 != 0)
        .find_map(|c| match c.args_class.as_str() {
            "CTerrainShaderArgs" => c.uv_map_of(1),
            "CWaterShaderArgs" => c.uv_map_of(10),
            _ => None,
        })
}

/// Append one surface's texture coordinates from the stream with map id `uv_map` to `uvs`, one per vertex (zero where a
/// value is missing or not finite). A surface that has no such stream is read at its vertices' own positions, across and
/// up, as the original does (T04-138: the painted windows of Mdigbo's house groups name a map the mesh lacks; on the
/// first stream, their lightmap's, one window's black middle covered whole walls).
fn append_uv_stream(uvs: &mut Vec<[f32; 2]>, surface: &Surface, uv_map: Option<u32>) {
    let finite = |uv: [f32; 2]| Some(uv).filter(|u| u.iter().all(|c| c.is_finite()));
    let named = uv_map.and_then(|id| surface.uv_map_ids.iter().position(|m| *m == id));
    let set = named.and_then(|i| surface.uv_sets.get(i));
    uvs.extend(surface.positions.iter().enumerate().map(|(i, p)| {
        set.map_or(Some([p[0], p[1]]), |set| set.get(i).copied())
            .and_then(finite)
            .unwrap_or([0.0, 0.0])
    }));
}

/// The UV stream a surface's base texture is read on: the one whose map id is `uv_map`. When the surface declares no
/// such id (the big spider's body asks for map 1 of surfaces that declare 3 and 4, T09-441), the first stream that
/// holds coordinates at all, since a surface may declare a second stream and leave it all zero (the spider's body has
/// its unwrap in the second slot, its legs in the first); the first stream when none does.
pub(super) fn base_uv_stream(surface: &Surface, uv_map: Option<u32>) -> usize {
    let usable = |i: &usize| *i < surface.uv_sets.len();
    uv_map
        .and_then(|id| surface.uv_map_ids.iter().position(|m| *m == id))
        .filter(usable)
        .or_else(|| {
            surface
                .uv_sets
                .iter()
                .position(|set| set.iter().any(|uv| uv.iter().any(|c| *c != 0.0)))
        })
        .unwrap_or(0)
}

/// Append one surface's triangles to `mesh`, taking the UV stream with map id `uv_map` (else the
/// first, see [`base_uv_stream`]) and, with `lightmap_stream`, the lightmap UVs it names ([`LightStream::uvs`]).
/// Non-finite normals and UVs are replaced (up, zero); positions are left for validation.
fn append_surface(
    mesh: &mut MeshData,
    surface: &Surface,
    uv_map: Option<u32>,
    lightmap_stream: Option<&LightStream>,
) {
    let base = index_u32(mesh.vertices.len());
    if let Some(stream) = lightmap_stream {
        let uvs = mesh
            .lightmap_uvs
            .get_or_insert_with(|| vec![[0.0, 0.0]; mesh.vertices.len()]);
        uvs.extend(stream.uvs(surface));
    }
    let uvs = surface.uv_sets.get(base_uv_stream(surface, uv_map));
    for (i, position) in surface.positions.iter().enumerate() {
        let normal = surface
            .normals
            .get(i)
            .copied()
            .filter(|n| n.iter().all(|c| c.is_finite()))
            .unwrap_or([0.0, 1.0, 0.0]);
        let uv = uvs
            .and_then(|u| u.get(i))
            .copied()
            .filter(|u| u.iter().all(|c| c.is_finite()))
            .unwrap_or([0.0, 0.0]);
        mesh.vertices.push(MeshVertex {
            position: *position,
            normal,
            uv,
        });
    }
    mesh.indices
        .extend(surface.indices.iter().map(|i| base + u32::from(*i)));
}

/// The tangents of `surface`, which [`append_surface`] has just added to `mesh` (T04-105): its stream, and zeros where it
/// has none; `mesh` gets none at all while no surface of it has any.
fn append_tangents(mesh: &mut MeshData, surface: &Surface) {
    if surface.tangents.is_none() && mesh.tangents.is_none() {
        return;
    }
    let before = mesh.vertices.len() - surface.positions.len();
    let tangents = mesh.tangents.get_or_insert_with(|| vec![[0.0; 4]; before]);
    tangents.extend((0..surface.positions.len()).map(|i| skin::tangent_of(surface, i)));
}

/// A model's own collision mesh as collision: its vertices and triangles as stored.
fn collision_from_mesh(mesh: &CollisionMesh) -> CollisionData {
    CollisionData {
        positions: mesh.positions.iter().map(|p| Vec3::from(*p)).collect(),
        indices: mesh.triangles.iter().flatten().copied().collect(),
        from_collision_mesh: true,
        surfaces: surfaces_of_mesh(mesh),
    }
}

/// The physical material of every triangle of `mesh` (its surface table; only external `.mat` files), and which have a
/// front only.
fn surfaces_of_mesh(mesh: &CollisionMesh) -> CollisionSurfaces {
    let mut out = CollisionSurfaces::default();
    let triangles: Vec<u16> = (0..mesh.triangle_count())
        .map(|t| {
            let Some(MaterialRef::External(path)) = mesh.surface_of(t).map(|s| &s.material) else {
                return 0;
            };
            if !path.to_ascii_lowercase().ends_with(".mat") {
                return 0;
            }
            let found = out
                .materials
                .iter()
                .position(|m| m.eq_ignore_ascii_case(path))
                .unwrap_or_else(|| {
                    out.materials.push(path.clone());
                    out.materials.len() - 1
                });
            u16::try_from(found + 1).unwrap_or(0)
        })
        .collect();
    if !out.materials.is_empty() {
        out.triangles = triangles;
    }
    // Also those whose surface is flagged double-sided: the original's bullet does not look at the flag. Its flying
    // projectiles do (84 triangles of the seven levels looked at).
    out.one_sided = vec![true; mesh.triangle_count()];
    let double: Vec<bool> = (0..mesh.triangle_count())
        .map(|t| mesh.surface_of(t).is_some_and(|s| s.double_sided))
        .collect();
    if double.contains(&true) {
        out.double_sided = double;
    }
    out
}

/// All triangles of one level of detail as collision (the fallback).
fn collision_of(lod: &Lod) -> CollisionData {
    let mut c = CollisionData::default();
    for s in &lod.surfaces {
        let base = index_u32(c.positions.len());
        c.positions
            .extend(s.positions.iter().map(|p| Vec3::from(*p)));
        c.indices
            .extend(s.indices.iter().map(|i| base + u32::from(*i)));
    }
    c
}

/// Read a `.bmf` file: its mesh, the presets embedded in it that its surfaces name (sorted by
/// id), and a line for each preset that could not be read.
/// The identifier table of the CTSEMETA file `bytes` (`docs/re/ctsemeta-container.md`); empty when it cannot be
/// parsed (the reader of the file itself reports why).
fn file_idents(bytes: &[u8]) -> Vec<String> {
    ss2_meta::Container::parse(bytes)
        .map(|c| c.idents.iter().map(|i| i.to_string()).collect())
        .unwrap_or_default()
}

/// A further mesh of a model (the hand of a weapon's view model), with the identifiers and the presets it names.
struct FurtherMesh<'m> {
    mesh: Cow<'m, Mesh>,
    idents: Cow<'m, [String]>,
    presets: Cow<'m, [Material]>,
}

/// A `.bmf` file's mesh, its embedded material presets, problems with those, and the file's identifier table (its
/// bone palettes name their bones through it, `skin::skinned_parts`).
#[allow(clippy::type_complexity)]
fn read_bmf(bytes: &[u8]) -> Result<(Mesh, Vec<Material>, Vec<String>, Vec<String>)> {
    let container = ss2_meta::Container::parse(bytes)?;
    if container.header.format_version != 8 {
        return Err(Error::invalid(
            ".bmf mesh",
            format!("format version {}", container.header.format_version),
        ));
    }
    let decoded = container.decode_objects()?;
    let id = decoded
        .objects
        .iter()
        .find(|o| decoded.types.type_name(o.type_id) == Some("CMesh"))
        .map(|o| o.id)
        .ok_or_else(|| Error::invalid(".bmf mesh", "the file has no CMesh object"))?;
    let mesh = Mesh::from_object(&container, &decoded, id)?;
    let mut ids: Vec<u32> = mesh
        .lods
        .iter()
        .flat_map(|l| &l.surfaces)
        .filter_map(|s| match s.material {
            MaterialRef::Embedded(id) => Some(id),
            _ => None,
        })
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let mut materials = Vec::with_capacity(ids.len());
    let mut problems = Vec::new();
    for id in ids {
        match Material::from_preset(&container, &decoded, id) {
            Ok(m) => materials.push(m),
            Err(e) => problems.push(format!("preset {id}: {e}")),
        }
    }
    let idents = container.idents.iter().map(|i| i.to_string()).collect();
    Ok((mesh, materials, problems, idents))
}

/// Convert a decoded `.tex` into [`TextureData`], keeping both sides at most `max` (0 counts as
/// 1). A cube map keeps its six faces in each level ([`TextureData::cube`], T04-071). Errors say why
/// it cannot be used.
fn texture_data(t: &Texture, max: u32) -> std::result::Result<TextureData, String> {
    let cube = t.is_cube_map();
    if cube && t.width != t.height {
        return Err(format!("a {} x {} cube map", t.width, t.height));
    }
    let faces = if cube { 6 } else { 1 };
    let max = max.max(1);
    let size = |l: u32| ((t.width >> l).max(1), (t.height >> l).max(1));
    let level = |face: u32, l: u32| {
        t.level(face, l)
            .map(|m| m.data)
            .ok_or_else(|| format!("mip level {l} of face {face} is missing"))
    };
    let (format, mips, (width, height)) = match t.format {
        PixelFormat::Dxt1 | PixelFormat::Dxt3 | PixelFormat::Dxt5 => {
            let format = match t.format {
                PixelFormat::Dxt1 => TexelFormat::Bc1,
                PixelFormat::Dxt3 => TexelFormat::Bc2,
                _ => TexelFormat::Bc3,
            };
            let first = (0..t.mip_levels)
                .find(|l| {
                    let (w, h) = size(*l);
                    w <= max && h <= max
                })
                .unwrap_or(t.mip_levels.saturating_sub(1));
            let (w, h) = size(first);
            if !(w.is_multiple_of(4) && h.is_multiple_of(4)) {
                return Err(format!(
                    "a {w} x {h} block-compressed level is not a multiple of 4"
                ));
            }
            let mips = (first..t.mip_levels)
                .map(|l| {
                    (0..faces)
                        .map(|f| level(f, l))
                        .collect::<std::result::Result<Vec<_>, _>>()
                        .map(|f| f.concat())
                })
                .collect::<std::result::Result<Vec<_>, _>>()?;
            (format, mips, (w, h))
        }
        PixelFormat::Bgr8 | PixelFormat::Bgra8 => {
            let mut all = Vec::new();
            let (mut w, mut h) = (t.width, t.height);
            for f in 0..faces {
                let data = level(f, 0)?;
                let mut rgba: Vec<u8> = match t.format {
                    PixelFormat::Bgr8 => data
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .flat_map(|[b, g, r]| [*r, *g, *b, 255])
                        .collect(),
                    _ => data
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .flat_map(|[b, g, r, a]| [*r, *g, *b, *a])
                        .collect(),
                };
                (w, h) = (t.width, t.height);
                while w > max || h > max {
                    (rgba, w, h) = halve(&rgba, w, h);
                }
                all.extend(rgba);
            }
            (TexelFormat::Rgba8, vec![all], (w, h))
        }
    };
    // Any other code than repeat holds the edge (`docs/re/tex-flags.md`, "Wrap codes").
    let repeats = |wrap| wrap == WRAP_REPEAT;
    let out = TextureData {
        width,
        height,
        format,
        mips,
        repeat_u: repeats(t.wrap_u),
        repeat_v: repeats(t.wrap_v),
        // The one retail border with a colour is its image's own edge, so holding the edge shows it.
        border: t.border_color == 0 && [t.wrap_u, t.wrap_v].contains(&WRAP_BORDER),
        cube,
    };
    out.validate().map_err(|e| e.to_string())?;
    Ok(out)
}

/// Halve an RGBA8 image (a side of 1 stays 1), averaging each 2 x 2 (or 2 x 1) block.
fn halve(rgba: &[u8], w: u32, h: u32) -> (Vec<u8>, u32, u32) {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let (sx, sy) = (if w > 1 { 2 } else { 1 }, if h > 1 { 2 } else { 1 });
    let mut out = Vec::with_capacity((nw * nh * 4) as usize);
    for y in 0..nh {
        for x in 0..nw {
            for c in 0..4 {
                let mut sum = 0u32;
                for dy in 0..sy {
                    for dx in 0..sx {
                        let (px, py) = (x * sx + dx, y * sy + dy);
                        sum += u32::from(rgba[((py * w + px) * 4 + c) as usize]);
                    }
                }
                let n = sx * sy;
                out.push(((sum + n / 2) / n) as u8);
            }
        }
    }
    (out, nw, nh)
}

mod crumbs;
mod flares;
mod frame;
mod lightmap;
#[cfg(test)]
mod lightmap_names;
mod skin;
pub use skin::retarget_scale;
mod sky;

#[cfg(test)]
mod coordinate_tests;
#[cfg(test)]
mod tests;
