# Changelog

All notable changes to SS2RS are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html); how both work in this project is
described in [`docs/RELEASING.md`](docs/RELEASING.md).

Add your entry under **Unreleased** in the same pull request, one line, written for a player or
mod author.

## [Unreleased]

### Added

- Co-op: the host's pause menu has PLAYERS: who is in the game with which ping, and a player chosen there can be thrown out (T10-018b).
- The plasma rifle's glowing tubes show its ammunition, as in the original: each shot draws one in, and they slide out again when you stop firing (T09-803).
- **Accessibility:** the colour-blind mode now works and corrects the whole picture, and the sniper scope can be held instead of toggled (T10-010b).
- **Menu size and wide screens:** Options, Video has "Menu size" (50 to 100 %) and "HUD on wide screens", which keeps the HUD near the middle of an ultrawide monitor instead of out at 21:9 (T10-057).
- Subtitles follow your choices: the story movies' lines are left out for a speaker (Netricsa, Sam, other characters) whose subtitle box you turned off in the Game options, long lines are wrapped instead of running off the screen, and the lines spoken in a level and over cutscene shots use your subtitle size and background (Options, Accessibility).
- About page in the look of the other menu pages (logo, caption, button bar, small font).
- Menus: the yes/no and OK popups, the level-end statistics page and the game-over menu are drawn in the original's look and places (the in-game menu's box and title font).
- "Profile Settings" on the main menu, as in the original: choose your player, then change its name, open the keyboard and mouse controls, the controller control, the game's advanced options or the page of multiplayer characters from one page. The name is no longer changed with F2 on the player list.
- Mods: the main menu has a MODS page that lists the mods of your install, tells which can run and switches them on or off for the next start; `ss2-app --mod NAME` starts with a mod for one run (`--mod none` is the plain game). Sam 2 Renovation runs; a mod that needs program code of its own (InSamnity! 2) is named and the game starts without it, and so does a mod that is broken or missing. Saves remember their mods and the game says so when they are loaded with other ones, and a co-op host with a mod no longer lets in a player without it.
- Far things now disappear where the original makes them disappear: every model is gone past its own distance (a Kleer at 150 m, the swamp's trees at 30 to 250 m) after fading out over its last metres, and the quality settings move that distance.
- Developer console: change the sound volumes and "Max sounds" with the original's variable names, `play <path>` hears a sound of the game, and `sfxInfo` (or `snd_show_info 1`) shows the sound device, voices and underruns.
- `ss2-app --gpu-report` prints your graphics cards, what each offers and what the game asks of them, then exits; if the card runs out of memory or the driver refuses something while a level loads, the log now says so plainly.
- Developer console: `r_gpu_times 1` shows how long your graphics card spends on each part of the picture (world, bloom, interface and so on); `SS2_FRAME_STATS=1` logs the same.
- Options, Video: the anti-aliasing box now lists only the multisampling your graphics card really has (up to 16x) and a new FXAA choice that smooths edges without multisampling; each choice takes effect when the next level loads.
- The options screen has the original's "Max sounds" (audio) and "Crumbs" (video) boxes, and particle effects follow the particle amount set in the install's `Sam2.ini` (T06-041, T04-091).
- People who hand you things now reach for them and swing their arm when they throw them to you.
- Far-away enemies, trees and buildings are drawn with the simpler models the original switches to by distance (more speed in big fights, the same look); the "LOD bias" quality setting now works.
- The radar: turn on "Puppet radar" on the Game page of the options and choose where it stands; it shows enemies, friends and your objectives around you. It is off unless chosen.
- Co-op: CHARACTER on the multiplayer screen opens a page with every character: see them turn and read their story before you choose.
- The loading screen shows what the original's does: the level's own character, weapon or machine turning in its frame, its name, and what NETRICSA has to say about the level. A long text is moved with the arrows above and below it, the up and down keys or the wheel. In single player a level that is ready waits for "Please press a key to continue"; its movies play after that.
- In the cold of the snow levels you see your breath and hear yourself shiver, more so the further you are frozen.
- The save and load lists show the difficulty, the time played, the score, the kills and the secrets of the highlighted save (saves made from now on).
- The dedicated server stops cleanly on Ctrl+C and when a service manager stops it: the players are told at once instead of waiting for a time-out.
- Co-op: a password for your game. Set PASSWORD on the session settings (or `--password` on the command line); whoever joins is asked for it, and the list of games shows which ones have one.
- Co-op: a server nobody has to play on. `ss2-app --dedicated` hosts a game without a window, for a machine that stays on; type `quit` to stop it.
- Press any other key during a cutscene and the game says which one skips it.
- "Extras" on the main menu: watch any of the game's movies again, by level, with the ending and its credits.
- The beam gun's beam is seen from outside too: a teammate's in co-op, and your own in the third-person view.
- Co-op: choose who you play as. CHARACTER on the multiplayer screen offers the game's eight characters (and those a mod adds), and the others see you as the one you chose.
- Wind and updraughts now move rockets, bolts and some pieces of broken things too, and each projectile is pushed by its own weight.
- Languages: a Language row on the Game page of the options. Automatic takes the language of the install or of your system, so a German system now reads the install's German level descriptions; the first-run wizard and the language row are in German too, and translation tables now reach the menus, Netricsa, the script lines and the loading screen. Choose english to keep English.
- With more enemies a level starts you with more ammunition, ammunition carried over the single player cap is no longer lost at a level change, and a level change no longer hands you Serious Bombs (T09-809).
- The character choice page shows each character's picture (T09-783).
- Menus: F1 in the pause menu opens the cheat panel when `sv_cheats` is on; Extras lists the movies by episode; up to 64 profiles. "Restart Chapter" left the pause menu, as the PC original has none (T10-157).
- **Pad buttons in the options:** a Controller page (under Controls, and from Profile Settings) shows and changes what each pad button does, and Netricsa's page shows the pad's buttons while you play with a pad (T10-054).
- Items that enemies and friends throw are as big as in the original (the double shotgun a Simba throws you is 1.75 times its size) (T09-818).
- A tipped vehicle rights itself twice as fast, leaning towards you while it turns (T09-817).
- Console cheats `slowmotion`, `timeslower` and `timefaster` change the speed of a single-player game (T09-817).
- **For mod authors:** `asset-export png2tex` makes a `.tex` from a PNG, `gro-tool pack` makes a mod's `.gro` and refuses what a mod may not hold, and a second example mod (`examples/mods/HelloSound`) replaces a menu sound (T13-010b).
- The console `spawn` cheat works: it makes characters of the level in front of you.
- The in-game menu has "Profile Settings", as in the original: change your name, controls or options without leaving the game, and choose the character for your next co-op game (T10-163).
- The right mouse button goes back in the menus, as in the original (T10-163).
- Custom Level (and F1 on the difficulty screen) opens the original's single player set-up screen: difficulty, lives, rocket jumping, sprinting, combo weapons and the two enemy multipliers, then START GAME. The level list leaves out the deathmatch levels and opens on the level played last.
- PLAY DEMOS on the main menu lists the install's recorded demos and plays one in the demo viewer; Esc goes back.
- **High-DPI screens:** on a display scaled above 100 %, small text no longer shrinks below a readable size (T10-057b).
- Demo viewer (`ss2-app --demo-view`): shows the weapons in the recorded player's hands, models for the shots and pickups, doors opening as they did in the recording, and a line from each original enemy to ours of the same kind (T11-020).
- **Gamepad:** editing a name with a pad opens a keyboard on the screen (T10-012b).
- **Accessibility:** "Text size" is on the options screen, "High contrast" reaches the HUD and menus, the protanopia and deuteranopia modes recolour the health and air bars, and "Reduce flashing" also softens the Serious Bomb's white-out and fades to white (T10-010b).
- Mods: the main menu has a SELECT MOD page that lists the mods of your install, tells which can run and switches them on or off for the next start; `ss2-app --mod NAME` starts with a mod for one run (`--mod none` is the plain game). Sam 2 Renovation runs; a mod that needs program code of its own (InSamnity! 2) is named and the game starts without it, and so does a mod that is broken or missing. Saves remember their mods and the game says so when they are loaded with other ones, and a co-op host with a mod no longer lets in a player without it.
- "Menu size" is now "Menu and HUD size": it makes the HUD smaller too, each part staying in its corner (T10-080).
- "Auto detect quality" on the Video page now tests how fast your graphics card is and picks the preset for it (T10-143).
- **Mods page:** left and right set the load order, mods show their picture, each profile keeps its own list, and leaving the page switches the mods without a restart (T13-007b).
- Mod makers: `ss2-app --hot-reload` serves the loose files of the install's `Content` folder and reads sounds and weapon timings (not damage or ammunition) again when you save them.
- Options, Game: "Puppet radar offset Y" moves the radar up or down. The words in the options boxes and the buttons under them follow the game's language tables, and a quality preset you pick now sets the anti-aliasing too. Sliders and key bindings are drawn with the game's own box and marker pictures. "Choose left weapon" is shown while you pick the left hand's weapon.
- Sound: choose the output device on the audio page of the options; 5.1 and 7.1 speaker setups now get sounds from the side they come from (music and menu sounds stay in front).
- Developer console: in single player `sv_cheats 1` allows `god`, `noclip`, `notarget`, `give`, `killall` and `skip` (the level then counts as cheated), `r_debug` switches the debug boxes, and F12 screenshots show the console and overlays.
- Co-op: the host sets the rules before the game starts, on COOPERATIVE SETTINGS and COOPERATIVE ITEM SETTINGS: lives, friendly fire, respawn in place, infinite ammo, how many and how tough the enemies are, which items stay for the others, and whether there are Serious Bombs.
- Co-op: the chat tells who joined and who left the game.
- Android: a keyboard on the screen for every text field: the address of a co-op game, names, saves and the chat, which has a button of its own.
- Co-op: a portal comes up out of the ground when it opens and goes down when it closes, for every player.
- Co-op: a bar under a teammate's name shows their health.
- Co-op: a text chat. T opens it, Enter sends, Esc closes.
- Co-op: the host can throw a player out with `kick` and the slot number in the console; `players` lists the numbers.
- The statistics say "YOU CHEATED!" and give no bonus for a level in which you flew, as in the original.
- Co-op: point something out to the team. G (down on a gamepad's cross, MARK on a phone) marks what you look at, and everybody sees the
  place with your name and how far it is, for six seconds; a mark on an enemy is red.
- Co-op: the statistics at a level's end list each player's score, kills and deaths, and everybody reads how a player died (a fall,
  the cold, his own blast, another player).
- Touch screens: every on-screen button and the move stick have their own colourful picture, sharp at every size, that lights up under the
  thumb. In the left-handed layout the previous and next weapon buttons no longer swap sides.
- The app has an icon of its own: a lit bomb, on Android's home screen and in the window's title bar on a PC.
- Dedicated server: `ss2-app --log-level LEVEL` sets how much a run logs, and `cargo build -p ss2-app --no-default-features` makes a build for a Linux server that needs no sound or gamepad libraries.

### Fixed

- The game does less work in every frame of play: the weapon in view and the level's scenery are no longer built anew each time, and the shadows of large enemies such as Kwongo cost less (T03-046).
- Co-op: a player the host throws out stays out; when the one message that told him was lost on the way, his game came back by itself (T10-018b).
- Enemies' shadows take much less work, most of all where many enemies are close on detailed ground, and the shadow of a very big one such as Kwongo no longer misses pieces (T04-011).
- Fewer freezes in play: graphics memory is taken in small pieces instead of large ones, each of which could hold a frame for 50 to 100 ms, and a level is handed to the graphics card completely behind the loading screen (T03-046).
- The game no longer uses up more and more memory while its window is minimised or hidden and the game goes on, as in co-op (T03-046).
- Co-op: ammunition you pick up while holding fire reaches your gun at once; before, a joined player's gun could run dry and change over bullets just picked up (T09-038).
- "Continue playing" after the last life no longer hands out new lives: as in the original you go on without any, still come back from every death, and score and playing time stop counting (single player; T09-802).
- A level no longer freezes for a moment right after the loading screen: the HUD and the level's first pictures are made ready behind it (T03-046).
- On a 4:3 screen the menus' background reaches the top and bottom of the window instead of leaving black strips (T10-057).
- An enemy's footsteps sound, and raise their dust, at the foot that comes down instead of under the middle of its body.
- The wide bosses (Kwongo, Prince Chan, the Transformer, ZumZum) kick and break only what their own body parts touch, not everything within the radius of their model hull.
- A turret's gun tilts only as far as its own joint lets it (the cannon 5 degrees down and 20 up, the plasma 15 each way, the machine gun 30), and the gunner's seat and view tilt with the gun; a ride that is tilted past 80 degrees says "Press E to fix" and the use key rights it instead of getting in.
- Co-op: a second player's shots meet an enemy's rocket where that player saw it, so shooting one down works through lag.
- In a ride (a dinosaur, a turret, a hovercraft), the camera that a wall or door pulled in now glides back out once the way is clear, as the view behind Sam does, instead of jumping.
- Co-op: a client's screens (the level statistics, the Netricsa page) show the host's difficulty, not the client's own setting.
- With Sam 2 Renovation the Colt's casings come out of the weapon, and the mod's own databases (its weapons and enemies) are used where it says so.
- A crate or another loose thing put on a moving platform rides on it, and things slide when the platform starts or stops too sharply for them.
- Auto-aim now measures from the whole body of an enemy, turned the way it faces, and it can choose an enemy's solid projectile (a rocket, a fireball) under the crosshair (T09-240).
- An enemy that blows up as it dies hurts you even when another enemy stands between, as in the original, and the auto-aim can choose an enemy behind another character.
- A character that a charging enemy of the other side runs into turns on it, as in the original.
- Lava and other periodic killers no longer break the props that stand in them: as in the original, they hurt only characters and players.
- The invisible barriers that stop an enemy on foot now also stop it when it is thrown, and stop its body when it dies, as in the original.
- Enemies fall away from the shot that kills them. One shot from the front used to drop on its face, towards you.
- In co-op a dead teammate falls with the character's own death animation instead of tipping over like a board.
- The big spider mechs and the ZumZum boss play their spawning animation when they release their young, which come out at the moment the animation shows; the ZumZum and the mask turrets now send out their spawn from themselves.
- Scripts that wait for a model stored inside a level file (`Push` on Cockaleekie) no longer wait three seconds.
- Enemy aircraft no longer fly through walls, houses and cliffs: they slide along them, and the mental fighters crash into what cannot be destroyed.
- A spawned enemy that wandered off and lost track of you, or left the level's height range, is removed as in the original, so a fight no longer waits for an enemy nobody can find.
- Kleerofski's arena: the crystals glow again, and the one to shoot next glows red. The beam from the arena's centre to the first crystal is there too.
- Level scripts wait for looped animations (`PlayAnimNLoops`) and for the last member of an animated group, and an animation too short to wait for no longer ends another script's wait (T07-058).
- Enemies that a level's tactic sends circling around you no longer all start the same way round, some turn back from time to time and at a wall, and a circling enemy held against a wall no longer swings back and forth every second.
- Your character cries out as in the original: a short drop off a ledge is heard, a swimmer's jump is not, and a wound under water is silent.
- The hover fighter and the saucer lean and tip about their body's middle instead of swinging about the point under them. In the air they go on rolling as they were, and they no longer lean when you only look around while standing.
- The capsules, balls and comets that bring enemies are as big as they look: they no longer lie half sunk in the floor (T09-797).
- Sounds recorded at a low sample rate no longer carry a harsh false top end.
- The enemies' rolling balls roll by their own spin, slip on ice, and knock other enemies aside instead of passing through them.
- Enemies that are knocked out, such as the zombie agents, fall the way they were hit, lie there for a moment and get up again from where they lie. They used to freeze and then snap back to their feet.
- With an enemy multiplier the first enemy of a fight no longer takes a place under the level's limit, as in the original.
- NETRICSA's first message of a chapter is heard again when the chapter starts over after a death.
- A level's command to a group of enemies reaches the rest of the group when some of them are dead already.
- The zixie of 2_3 who brings a crate carries it.
- Dead enemies fall as in the original: part of the way through the fall the body goes limp, keeps its speed, trips, rolls over and comes to lie the way the ground does, also on a slope.
- The double-barrelled shotgun tears enemies to pieces up close, as in the original: every pellet of the shot counts, also those that land after the one that kills.
- A killed enemy is thrown as in the original: each pellet adds its own push, so a full shot at close range sends a light enemy flying and hardly moves a heavy one; rockets, grenades, cannonballs and exploding enemies push as hard as their own files say. A shot no longer shoves an enemy that is still alive.
- Shots no longer go through the visible side of mirrored walls, such as two houses in the first part of the city (7_1).
- The first level can be finished again: the two dropships at its end got stuck at palm trees and never landed. Helicopters and fighters slide past trees and towers instead of stopping dead at them.
- The Alliance headquarters can be finished: some of its enemies appeared deep under the floor, where nobody could kill them.
- Levels with many moving parts, such as the wasteland and the last one, run much faster: the game sorted all of them anew several times a frame.
- Levels hold back enemies as the original does when many are alive: each level has its own limit, some lower and some higher than before, and a turret never waits for it. The spawn settings of `1_5` are read at last.
- The cannon's ball rolls on through every enemy it kills, as in the original, and the more you charge it the stronger the enemies it goes through; it used to burst on the first one.
- You can shoot enemy rockets, bombs, footballs and fireballs out of the air, as in the original; bullets used to fly through them.
- You hear enemies and items appear: the short sound the original plays where something is spawned was missing.
- Destroy what brings the enemies and the fight ends as soon as the last of them is dead, without a wait for the ones that can no longer come.
- Turrets that appear during a fight are seen tilting their guns up and down at you and swing them with some weight; only those there from the start did.
- Many grunts, tanks, gunners, witches and others in 20 levels fight as their level tells them to, most of them firing short bursts while they run at you, instead of all alike.
- Platforms, bridges and doors that move and stand at an angle are solid exactly where you see them, instead of in a bigger block around them.
- Android: the game no longer hangs when you swipe it away and open it again, or open it again after EXIT.
- Shots no longer stop at walls that are not there: an enemy in plain view inside a container or a house, or seen out of one, gets the crosshair's marker and can be hit, with every weapon. Enemies see and shoot through the same places.
- Co-op: turning the mouse wheel fast could leave a second player with one gun on the screen while another one fired. The two can no longer differ, and a stronger weapon a second player picks up comes to the hand.
- Co-op: a second player's scoped sniper shots do their full damage (four times as much as before), and two guns at once work for them too.
- Co-op: the third-person view key works, and shots go where its crosshair points. Auto aim follows each player's own gun and option instead of the host's, and works on a dedicated server.
- Co-op: a second player who gets into a vehicle, a turret or onto a mount now sees it from behind, with its health and shots left, and the others see that player sitting in it instead of standing. A second player who carries a barrel no longer has the gun up and firing as well.
- Co-op: the second player sees how frozen they are; before, the cold took their health without a word.
- The weapon in your hands moves smoothly from one animation to the next instead of jumping after a shot, a reload or a draw.
- Rolling balls that are thrown into the level (Land of Giants, Chan's palace, Sky Islands) fly out of their launcher and roll on where they land, instead of dropping where they appear.
- Third-person view: shots go to the enemy under the crosshair, not below him when the wall behind is far away, and the camera no longer looks through closed doors and big props.
- Co-op: a portal takes only who walks into its doorway, not everyone who passes close by.
- Co-op: Yollanda and Serious Sammy cry out, jump and breathe with a woman's voice instead of Sam's; a mod's character uses its own.
- With twice the enemies or more, the original's corrections per level now all count: Zum Zum's arena gets its swarm of flies, the bone snakes of the canyon come in greater numbers, some crowds are smaller, and guards on a post are no longer doubled into one another.
- In co-op the other players see what only the host saw: fires, smoke and steam that a level turns on or off, the clubs and shields enemies hold, throw and drop, turrets tilting their guns, the rolling ball rolling, and splashes. Host and players need the same version.
- Grenades and cannon balls now lose speed under water; rockets fly on as before.
- Enemies and other characters who stay under water now run out of breath and drown.
- Crates, barrels and chairs turn over when a shot or a blast hits them hard enough, and balls roll; "Press E to take" now shows only over the few things the original says it of (any other can still be taken).
- After a death, a door of a chapter already passed stays as you left it instead of going back to how the level began (T09-242).
- Levels load faster: the level's world file is read and decoded once instead of several times (T02-045).
- The HUD's bars look as the original's do, the "picked up" line ripples and grows letter by letter, and the box behind spoken lines has the original's size.
- Secrets that wait for a shot at a piece of scenery work: the rabbit targets, the talking doll, the mushrooms, the arena's switch and others.
- The repair items of the last fight mend the ship you fly.
- Picking up a power-up or a key no longer writes a line of its own on the HUD: the original has none.
- A puppet on patrol turns as fast as its patrol says, and one that steps off an edge runs on for half a second before it is seen falling.
- The distance of an objective stands on its marker, with its unit.
- Jetpack soldiers and the Mental's fighters that a spawner throws out now come flying out of it, as in the original,
- Falling out of a level on foot now puts you back at the chapter's start, without costing a life, where no abyss
- An enemy's melee blow on another character now kicks its body, as in the original, and counts its own
- The time bonus on the results page is 10 points for each second under the level's time, as in the original, not 1.
- Shots meet the tilted and turned parts of enemies where they are drawn, and explosions measure their distance to the nearest part of a big enemy, not to its middle line (T09-151).
- Flying projectiles no longer pass through the back of a surface the game marks as two-sided (T07-062).
- Auto aim works in vehicles: the ride's guns bend towards the enemy you look near.
- A vehicle's guns fire as their files say: a shot cannot leave further than the barrel turns from where the vehicle faces, and lobbed shots arc onto what you look at.
- The helicopter and the air fighter you fly collide with the shape of the craft instead of a ball, hurt what they fly into if they kick, and the helicopter waits half a second after its rockets before you can fire again.
- A shot on a hanging platform now pushes it: where and how hard it is hit decides how it swings on its hinge, and it can be knocked back up.
- Swimming monsters go after you under water: one that is under swims down or up to where you are, and one at the surface dives when you are steeply below it (T09-411).
- The save and load lists now show the time played and the score over all levels of your game, not only those of the level saved in.
- Cannon balls, rockets, grenades and other shots are now as big as in the original: a cannon ball no longer flies and rolls sunk into the floor, and a shot that passes close by an enemy or a wall now meets it.
- In the third-person view, and on other players, Sam puts a weapon away before he draws the next one instead of swapping them in an instant (T09-218).
- The cutscene cameras that follow a target (in Deserted Base, Land of Giants and Military Base) aim as the original works it out: the turn to the target comes on top of the camera path's own rotation.
- Enemies hop onto a lift or another moving part of a level that they walk into, as onto a rock (T09-148).
- Water drags on bodies as the original's does: enemies that swim bob longer at the surface, thrown crates lose their spin in it, and falling bodies their speed and spin (T07-095).
- Enemies stand on the top of a door and ride with it instead of falling through (T09-132).
- Rockets and other solid projectiles that fly into each other now burst, as in the original (T09-786).
- Pieces of broken things: at most 20 lie about, as in the original, and the oldest bursts when one more flies; Options, Video has "Debris pieces" (off, 15 to 40). Enemies thrown from spawners at markers now get the launch strength the level sets (T09-811).
- A dead player is told nothing by the level's scripts, and the save message and the invisibility timer show over cutscene shots, as in the original (T10-160).
- Enemies' melee blows now hit everyone in their reach, other enemies included, turrets and patrols no longer pick you up from the sound of a shot, and two-gun enemies fire both guns in turn (T09-822).
- Weapons: the grenade launcher shows its charging animation while you hold fire (T09-819).
- Weapons: standing against a closed door, a crate or an enemy, your shot no longer starts behind it (T09-819).
- Weapons: the sniper scope goes away as soon as you change weapons and is not taken into vehicles; your weapons stay put away for the whole ride (a charged shot no longer goes off on boarding) and come up again when you get out (T09-819).
- Weapons: the idle "bored" animation plays again after every five quiet seconds, also before your first shot (T09-819).
- The platform in Sky Islands that a secret target lets go now falls (T09-146).
- Enemies and friends jump at a door in their way as they do at a wall they can climb (T09-148).
- Some props, platforms and walls showed their baked light and shadows in the wrong places, and a few had none at all: the lightmap is now read on the coordinates the level names (T04-143).
- Menus: the move and back sounds play on every press, as in the original, also when nothing changes.
- Options: the quality preset box no longer sticks at the end of its list, and the two bandwidth limits follow the connection type.
- Platforms, doors, towers and other models that carry their own collision shapes collide with those, as in the original, and no longer with the shape of their mesh (T09-139).
- Loose crates and other box-shaped things are stopped by walls and floors at their own sides, not by a small ball inside them (T09-814).
- Co-op: after a death you come back with your own weapons, not the host's from the start of the chapter, and a player who joins gets what the team's current chapter gives (T09-834).
- Weapons that lay in earlier chapters of a level now come with a later chapter, as in the original (T09-834).
- The "serious score" power-up no longer multiplies the score of things you pick up, only of kills, and an ammunition pack scores 5 points instead of 30 (T09-834).
- Enemies the level ties to a place no longer chase you away from it (T09-831).
- A patrolling guard turns to face the way its last post says when it gets there (T09-831).
- An effect a level starts again is seen again, a projectile that raises dust is heard, a prop's landing does not carry as far, and lowered or raised ambient sounds are no longer cut or faded at the wrong moment (T06-067).
- A prop put down or thrown keeps the motion of your hands; you can no longer pick up the thing you stand on; comets, rocks and snowballs break to pieces and shake the view where they hit; a barrel kicked apart blasts once (T09-828).
- Every enemy that leaves something behind when it dies now does: only the first one of each kind did (T09-825).
- A homing shot that gets stuck, such as one of the Klodovik creatures, now blows up within about half a second, as in the original, instead of lying there until its time runs out (T09-846).
- "Restart Chapter" now takes the playing time back with the chapter, so the time spent on the lost attempt no longer counts against the level's time bonus (T09-852).
- With the console open in single player, the level's sounds now stop with the world (T09-852).
- After loading a saved game, enemy rockets and other missiles can be shot out of the air again, and they push and pierce as they should (T09-852).
- Enemies react sooner and keep acting as in the original: they strike as soon as you step into reach instead of waiting out a slower pause, go on deciding what to do while you are out of sight, and act right after their first "spotted you" animation (T09-840).
- Hopping off lava or deadly swamp and back on no longer burns you again at once; the ticks keep their own beat (T04-144).
- Floors that drag your feet do so as in the original: lava slows you to 75 %, swamp to 70 %, deadly swamp to 35 % and some wooden floors to 60 % (T04-144).
- Menus behave as the original's: the difficulty screen starts on your stored difficulty, the main menu remembers the row you left it on, "Load Game" is always on the single player screen, "Select Mod" stands above "Extras", overwriting a save starts on "yes", going on after the last life asks first, clicking a menu button or a question's answer now always makes its sound, and the number boxes (network limits, radar offset) wrap around (T10-163).
- Enemies of one kind no longer hurt each other with their ordinary attacks, only with explosions, as in the original (T09-843).
- A heavy thing you carry hangs from where you took hold of it, not from its middle (T09-829).
- A window without the focus is held to 20 frames a second, as in the original; a co-op host is not (T09-854).
- Co-op: the pause menu and Netricsa's page no longer silence the level while the game goes on (T09-853).
- Co-op: after "Restart Chapter" (or "Continue Playing" from the game-over screen) every player starts at the chapter, not only the host; a friend no longer stays where he stood in the reset level.
- Models change to their coarser shapes at the distances your original game uses: the `ren_fLODBias` of its `Sam2.ini` (a quarter at the highest quality, so detail stays four times as far) is now followed.
- The mental fighters no longer brake or back up for a goal behind them: they fly on at full speed and come round, as in the original. The dropship and the bomber, turning as hard as they can for long, slow down sooner for a point they cannot turn to.
- Enemies no longer hang in mid-air when the lift or door they stand on goes away, and a script order can no longer leave an enemy that never attacks again (T09-855).
- After "Restart Chapter" the view is no longer left zoomed when the sniper scope was up, and in co-op a friend no longer keeps the grip, keys or grenade wait of the world before.
- "Restart Chapter" after "Continue Playing" with no lives left no longer starts the score and the playing time counting again.
- Sounds that belong to the first round of a repeating animation no longer repeat every round (T09-844).
- Far-off scenery that the level groups in a "vis box" is no longer drawn beyond that box's distance, as in the original (T04-145).
- The co-op host's Players list scrolls with the wheel.
- Levels played as a co-op guest no longer count into the player's own total time and score.
- A level change or a lost host closes the page of profile settings, which no longer comes back over the next pause menu.
- Choosing a profile that plays with other mods stays on the Single Player screen.
- A profile with another language is read in it as soon as it is chosen, and a held sniper scope no longer stays up after the pause menu, the console or Netricsa.
- Enemies that aim or shoot snap into the pose where the original does, instead of always blending into it.
- The footballer's ball leaves his hand when he throws it and is back when he reloads; the Kwongo's house does the same when it throws.
- The rolling ball the player drives jumps as in the original: at half the speed from a standstill, higher the faster it rolls, at most twice a second and not off steep slopes.
- Smoke, glows and grass tufts that belong to such a group go with it, so no effect floats where its building is gone (T04-145).
- A character's effect meant for the first round of a repeating animation no longer starts again every round (T09-844).
- Aircraft ease into their new heading, where they turned at full speed up to the end (T09-858).
- The pieces of bursting comets, rocks and snowballs, and of bodies burst by later hits, fly on as these moved; pieces whose way the game's data fixes are no longer turned with the broken model (T09-829).
- A corpse on a lift or a door goes with it, and falls when it leaves, where it hung in the air (T09-860).
- A crouched player leaning on a wall no longer stands up into a low ceiling.
- Particle effects left far behind no longer keep places in the particle budget.
- Co-op: a player who leaves while carrying a thing drops it; before nobody could take it again.
- Co-op: the level scripts no longer take the game for single player (the chapter restart of the last Sirius level's boss works).
- An enemy spawner fed by another enemy (a nest, a carrier) stops when that one dies.
- Co-op: after a death, a restart of the chapter or a load the other players hear the host's world again and get its script lines and effects.
- The short freeze about a tenth of a second after a level starts is gone: the graphics card finishes taking the level in behind the loading screen, and the pictures of explosions, smoke and blood are read there too (T03-046).
- Phones: the menus keep clear of a notch or rounded corners instead of being cut at that edge.
- The save list shows each save's date in your own time zone, summer time included (Windows).
- Touch: a tap that just misses a row of the level, profile or save list picks that row.
- The game does less work in every frame of play: the weapon in view is no longer built anew each time, and the level's scenery is sent to the graphics card faster (T03-046).
- Menus: a long page caption (at the largest menu text size) is shrunk so that it no longer runs into the logo.
- Save and load: a very long save name is shrunk beside the picture and in the overwrite question instead of running over the list and out of the box.
- Choosing the game folder: with more than five folders found, the mouse wheel and a dragging finger now reach the rest.
- Options: a long name of a slider row (a larger text size or a translation) is shrunk so that it no longer runs under the slider.
- Menus on wide windows: the overwrite / throw-out question of the lists and the "Keep these settings?" question now darken the whole window: the sides of a window wider than 16:9 and the top and bottom of a 4:3 one stayed bright.
- Options: the "Keep these settings?" question after changing the display mode or resolution now has YES and NO buttons, so it can be answered with the mouse or by touch instead of only running out.
- Glass and other see-through surfaces no longer come out darker below full render scale, the "sky fog" setting is no longer lost when anti-aliasing or texture options are applied, and a resized window can no longer crash the game on a "suboptimal" picture; the shine on a model fades out with it in the distance (T09-855).
- On a phone, a touch that the system takes away (a back gesture, the notification shade) no longer presses the menu button under it (T09-855).
- Alt+Tab with the mouse button held over a menu no longer clicks what is under it (T09-855).
- In big fights, enemies with a lasting effect (smoke, flames) no longer go without it because plain enemies took every place (T09-855).
- Moving the mouse or pressing keys on the loading screen no longer turns the view or acts as the level starts (T09-855).
- On a phone, a touch on the pause menu no longer starts the level that waits behind it (T09-855).
- A level load that is backed out of or fails no longer leaves its carried inventory to the next level started from the console (T09-855).
- A controller no longer controls a window that does not have the focus, and Alt+Tab with next or previous weapon held no longer switches weapon (T09-855).
- F9 pressed over the save list no longer leaves the list open behind the game (T09-855).
- A D-pad direction released while a movie or a demo plays no longer keeps scrolling the next menu (T09-855).
- Co-op: Escape on a joined player's loading screen now leaves the game, and a host that goes back to the level list keeps its players (T09-855).
- Co-op: the other players can shoot, throw grenades and pick things up while the host has the pause menu, Netricsa or the console open (T09-855).
- Co-op: a joined player whose host leaves during the campaign's ending no longer loses the single-player automatic save (T09-855).
- Co-op: a player who joins in the place of one who left finds the items that one had picked up.
- Co-op: the "press to use" prompt shows while a teammate carries something.
- A fast enemy shot that passes through you on its way to a wall now hits you.
- A rider who dies in his seat no longer goes on firing the ride's guns.
- Co-op: an enemy rocket that hits one player now also hurts the teammates standing next to him.
- Co-op: the Serious Score power-up applies to the kills of the player who has it, also with rockets and other projectiles.
- Co-op: kills made with a ride count for the rider in the statistics.
- Co-op: an extra life earned while you are out of lives now lets you respawn.
- Enemy gunfire now hits you in a high-hovering ride.
- Co-op: while a teammate carries something you can still use levers and rides and throw grenades.
- Co-op: a player who leaves while carrying something drops it, so the others can use things and throw grenades again.
- Co-op: enemies no longer lose track of who is who once a player is dead or unseen: they strike at and keep out of the right player's body, and turn on the player who shot, was heard or was named by the level, not always the first one. A boss a script tells to die stays. A burn counts for the player who lit it, a kill with a ride counts for its driver, and on a dedicated server the level no longer thinks an absent first player stands in its areas.
- In co-op a dead player's body now goes limp as enemies' do.
- Explosions beside an enemy are now stopped by its shield or armour on that side, and the Pyramid's doors swing instead of jumping.
- Ice and snow are now slippery under the player.
- The short freeze about a tenth of a second after a level starts is gone: the graphics card finishes taking the level in behind the loading screen, and the pictures of explosions, smoke and blood are read there too (T03-046).
- The short freeze about a tenth of a second after a level starts is gone: the graphics card finishes taking the level in behind the loading screen, and the pictures of explosions, smoke and blood are read there too (T03-046).
- The short freeze about a tenth of a second after a level starts is gone: the graphics card finishes taking the level in behind the loading screen, and the pictures of explosions, smoke and blood are read there too (T03-046).
- The short freeze about a tenth of a second after a level starts is gone: the graphics card finishes taking the level in behind the loading screen, and the pictures of explosions, smoke and blood are read there too (T03-046).
- The short freeze about a tenth of a second after a level starts is gone: the graphics card finishes taking the level in behind the loading screen, and the pictures of explosions, smoke and blood are read there too (T03-046).
- A kung-fu zombie that leaps at you now turns to face you after it lands and plays the end of its leap, as in the original (T09-849).
- A boss that heals now begins and stops at health that follows the difficulty, as in the original: on an easy level it no longer heals from the start unhurt (T09-849).
- The footballer now carries his ball (T09-849).
- On the easiest difficulty, enemies that heal start healing at the same share of their health as on the others, not earlier, and a boss script that forbids healing now ends it (T09-855).
- A script that asks a busy enemy spawner for one more enemy now ends that spawner's wave as the original does, instead of adding an extra enemy and letting the wave go on (T09-827).
- Enemies that weave towards you now do so in the levels that place this order on them (before they ran straight), and the swing grows with the distance left as their files say (T09-832).
- Vehicles: a hovercraft's turn now speeds up instead of starting at once, the seat on a rolling ball turns to the way you steer instead of where you look, and a level that orders you off a ride shows you climbing off (T09-838).
- The pieces of a moving thing that breaks, or of a running enemy that bursts, fly on with its speed.
- Co-op "Restart Chapter" gives every player back his own weapons, ammunition and health, not the host's.
- A lamp's glow goes out when the lamp breaks, and goes with a model that moves.
- Enemies that lob look up before they throw, and their high lobs are no longer flattened (T09-823).
- HUD bars stack as in the original: for example a second power-up also drops by the height of the air, frost and boss bars (T10-162).
- A freezing player's screen frosts over from the edges with the original's frost picture, instead of four whitened edges (T10-161).
- A helicopter shot down with you in it now kills you, as in the original; before you could walk away from it.
- A door that the level opens for good no longer swings shut because you had walked up to it first.
- The seat on the rolling ball turns as fast as in the original.
- What a level makes one at a time now appears with its spawn effect, is counted by the level's scripts, and stops at the spawner's total (T09-825).
- A level's "everything is dead" reaction no longer repeats when a spawner goes on past its total (T09-825).
- Co-op: level events that wait for enemies to appear or die are no longer raised twice as often when the enemies are multiplied (T09-825).
- Co-op: a secret found by a script is announced to the player closest to it (T09-825).
- Spawned enemies whose model has the animation the level names now get up or fly in with it before they start fighting (T09-825).
- With "Reduce flashing" on, at most three damage flashes a second start.
- Co-op: a player who joins or comes back is protected for 3 seconds from his first move, and the choose-left-weapon key no longer turns dual wielding on while riding or zoomed (T09-816).
- Big enemies pass their waypoints a little earlier, and the dropship and the bomber slow down to turn to a point beside them instead of flying round it, as in the original (T09-815).
- The hints of the options screens are written in German when the game is in German (T10-053).
- In German, the multiplayer, About and popup texts of our own are now German; level and character names and the original's menu texts are translated when a language pack brings text tables (T10-085).
- Walking enemies speed up and stop by the ground under them, as in the original: they slide on ice and snow, and grip grass harder (T09-800).
- Carriers that let other enemies out now usually keep moving while they do, and those that stop turn to where they throw.
- God mode now also saves you from deadly pits and killer zones, and things that can be used (not picked up) are used by the use key.
- Enemies of the formations that turn them round now face the way they do in the original.
- Doors open from where the original's do: wide doors open from further off, and a door made to open from one side no longer opens from the other.
- Many sounds close to you (hits, steps, enemies) no longer swing from ear to ear, and a sound whose range is shorter than its full-volume radius is heard out to that radius (T06-066).
- Enemies' melee blows now throw you as hard as in the original (about five times harder than before).
- Ambient sounds behave as in the original: near ones no longer swing from ear to ear, the ones without a place are heard everywhere, music-like ones follow the music volume, the few with a direction are quieter off it, and the fire or smoke (and its sound) on something you destroy stops.
- The game stands still while the developer console is open in single player, as in the original.
- Enemies that circle you or weave towards you go to the side the original sends them to; ours went to the other one.
- A short hitch near swaying plants and trees: their models are now read while the level loads (T06-009).
- The game no longer waits while the music's thread unpacks a track from the archives, which could stall a frame as the music started or changed (T06-009).
- A boss's health bar flashes while the boss cannot be hurt, and keeps a sliver while it lives, as in the original.
- Enemy aircraft fly by the speeds and accelerations of their own files: fighters no longer slide sideways but fly along their nose and turn, and flying enemies climb and strafe slower than they fly ahead (T09-100).
- Hits on the dead skeleton, the mutilated Gnaar and a rope follow the original's hulls (the skeleton is still drawn in its rest pose), and a prop set to be active falls at level start if nothing holds it. The props whose models are stored in the level itself (`dm_metropolis`) are now drawn and can be hit (T09-154).
- Whether a crate, a barrel or a broken piece floats now depends on what it is made of, as in the original, and it bobs in the water before it lies still.
- Launch pads now throw the pickups and loose objects that touch them, not only you and the enemies.
- Enemies find their way round corners, posts and walls better: they walk along what they bumped into, as in the original, and no longer stop at each turn of their route.
- Patrolling enemies follow their routes as in the original: on six levels some patrol points were read in the wrong place, and an enemy now stands still before it sets off on its patrol.
- How heavy a crate or barrel you can shove now depends on what it and the floor are made of, so many heavier ones give way; thrown enemies no longer bounce off walls.
- Kleerofski's arena: the bone hands round the crystals open as you shoot them, so you see how far each one is, and the crystals are glass. In co-op everybody sees the hands and the beams between them, not only the host. Host and players need the same version.
- With the enemy multiplier at 2 or more, enemies come at the original's pace: weak ones quickly and in numbers, strong ones slowly and fewer at a time, thrown apart so they do not stand in one another. Friends are no longer multiplied.
- Bones, statues, polished wood and other shiny things stand in the light and shadow of their place, instead of glowing at full brightness, and so does the water of the swamps; gaps between far rocks are dark, not light blue.
- Glass is clean again: jars, bottles and domes no longer show their far side over the near one, and glows, light cones and other see-through surfaces are no longer drawn twice.
- Glass and water far off in haze or under water fade out softly, instead of standing there as flat sheets in the haze's colour.
- The spotlights over the last fight on Kronor fade out on their way down; they filled the whole hall with white. Light strips and other glows no longer repeat where they should end.
- The ivy hanging from the platforms and fences of Branchester and Woodstock is green, not black.
- The walls of some houses in M'digbo's suburbs are stone with a window where it belongs; they were solid black or covered in rows of windows.
- The flags in Prince Chan's arena show their cloth and pattern, and lamps, light panels and bouncers their own colour, instead of plain grey.
- Co-op: things that fall or are thrown move smoothly for the players who join, and enemies on a moving lift stand on it.
- No more hitch when something shiny or glowing of a new kind comes into view for the first time: its shaders are prepared while the level loads.
- Co-op: the game no longer hitches each time an enemy appears or dies, nor when somebody joins, and a fallen teammate stays down instead of falling over again.
- Enemies need a moment to get up to speed, and skid on when they run past you or stop, each by its own numbers. They used to start and stop dead.
- The relief on shiny things (weapons, armour, machines, waterfalls) is lit from the right side and smoothly: bumps looked like dents.
- Debris tumbles, slides and comes to lie on a side; beams and planks used to stop dead standing on end or at a slant. Lower detail keeps fewer pieces.
- The voices of characters and enemies move with them, and stop when they die. What a character says no longer overlaps its own last line.
- Android: "isn't responding" no longer comes up every few seconds while a level starts. The loading screen stays up, with its bar moving,
  until everything is ready.
- Footsteps come at the pace of the original's animations (about five a second at a run, not eight), slower when you crouch.
- Enemies carry on after a load exactly as they would have without it; they all used to look around again at once.
- `--chapter NAME` puts the player where that chapter starts, not at the start of the level.
- Y on a gamepad no longer makes you fly. Flying is on L, and can be bound to a button in the controls.
- Co-op: joined players keep their weapons and ammunition when the next level starts, when the host loads a saved game, and when they
  come back after a lost connection. They used to lose everything but the level's starting weapons.
- Co-op: only the host can save, load or restart the level. The quick load key used to take a joined player out of the game.
- A saved co-op game can be continued alone without enemies made for two and a second player who is not there.
- Pits, lava and other deadly places kill where they are: most of them stood somewhere else, so a player could be left alive at the
  bottom of the pit of the temple level (`1_6`), or die beside the flying platform of the sky islands (`5_6`).
- Co-op: at a level's end a joined player waits for the host instead of loading the next level alone, follows at once when the host
  goes on, and no longer has the automatic save of their own campaign replaced by the host's game.
- Co-op: a joined player rides lifts smoothly instead of being shaken by corrections, and doors, thrown props and other people's and
  enemies' projectiles move evenly instead of in jerks.
- A damaged save is loaded from a backup of the one before it, a save that could not be written is reported on screen, and a new save
  no longer takes the place of a damaged one.
- Levels full of animated props (swaying plants and the like) take less of each frame: props that move the same way share one pose.
- Big fights with many enemies in view cost less: their animation poses are sent to the graphics card only for the parts that are really drawn (about 3 ms of a frame less with 200 enemies in view).

## [0.1.0] - 2026-12-22

The first release, a **beta**: the campaign and co-op can be played, and rough edges are expected. You need your own copy of
*Serious Sam 2*; no game files are included.

### Added

- **The single-player campaign**: levels, enemies, bosses, weapons, vehicles, pickups, secrets, scoring, lives, saving and loading,
  and an automatic save at each chapter start.
- **Co-op over the network** for 2 to 8 players: one hosts, the others join from the list of games on the network or by address, also
  into a level that already runs. Difficulty and the number of players are chosen before the game starts.
- **The original's menus**, HUD and Netricsa, drawn from your own game files, with options for video, audio, controls, gamepad
  and accessibility.
- **The original's look and sound**: lightmapped worlds, normal-mapped and shiny surfaces, water, skies, particles, shaped shadows, story movies, music, effects and voices.
- **Packages** for Windows, Linux and macOS, and an experimental Android build with touch controls.

### Known issues

- Some levels have not been finished by a tester in this build, `3_3`, `5_6` and the end of `1_6` among them. A chapter may stall or an
  event fire late; loading the last save or restarting the chapter can help.
- Co-op is young. Your position can jump slightly when enemies hit you on a slow connection, and all players need the same build.
- Playing co-op over the internet needs a forwarded UDP port or a tunnel on the host's side. Joining through a tunnel is untested.
- Wide bosses can pass through scenery. Glass and some special surfaces look different from the original.
- Mods and a dedicated server are not supported yet.
- Android has been tried on one phone only. A new APK may have to be installed after removing the old one, which deletes its saves.
- On purpose, unlike the original: your own weapons do not destroy houses, towers and walls.
