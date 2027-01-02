# Changelog

All notable changes to SS2RS are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html); how both work in this project is
described in [`docs/RELEASING.md`](docs/RELEASING.md).

Add your entry under **Unreleased** in the same pull request, one line, written for a player or
mod author.

## [Unreleased]

### Added
- The main menu has WEBSITE: it opens serioussam2rs.duckdns.org, with the newest version, how to start, and co-op servers for when nobody can host.
- Dedicated server: its console also takes `restart` (the chapter again), `say` (a line in the chat) and `report` (the level and the players, for a program that runs servers).

### Fixed

- Co-op, "Open port on router": when the router restarts while you host, or is not connected yet when you start, the game finds it again and opens the port within a minute or so of trying. It gave up, or went on showing an address that no longer worked.
- Co-op: the list of found games no longer jumps to its top when one of them is missing for a moment.
- Co-op: a visitor with a changed game could leave empty seats behind on a server, so that others were refused or did not get their own place back after a lost connection.
- With a mod on, such as Renovation, the keys, the mouse settings, the crosshair and the picture settings are those the player had with that mod in the original game, not those of the plain game.
- The cloth of flags no longer hangs in the air when its pole is too far away to be drawn, and the water of wells, fountains and pools and the glass of a building go with the rest of it.
- Android: a phone that plays straight from the shared folder no longer takes over the amount of grass and particles that was set on the PC, which could make it slow.

## [0.1.9] - 2027-01-02

### Fixed
- At Low and Medium the flash of a weapon and the glow of rockets and plasma are as sharp as the other effects.
- "Reduce motion" also stops the shaking of the view while the circular saw cuts, and its sway in the water.
- On a slow disk a crash report could miss the last lines of the log, the ones that tell most.
- Mac and Linux: a swipe on a trackpad no longer changes weapons and scrolls lists twice as fast on a screen with a high resolution.
- Many effects were missing at Low, and with the game's usual amount of particles at Medium and High too: the flash of many explosions, some muzzle fire and sparks, and the glow of items. They are drawn at every setting now.
- In levels with haze the glare of a lamp no longer shines through a wall in front of it.
- Mac: Command+Q keeps where you stood, as the red button does; clicks no longer go to a window behind the game; the delete key takes a control's keys away in the options; and a folder dragged into the Terminal can be pasted as the game's folder.
- Text fields: after pasting with Ctrl+V and pressing Enter before letting go of Ctrl, typing a "v" in the next field no longer pastes again.
- German and Russian: why a game could not be saved or loaded, and what the game did when the graphics card ran short of memory, is told in your language. Advice about options and keys names them as they are labelled.
- Linux and macOS: closing the terminal the game was started from, or ending the game with Ctrl+C or `kill`, now keeps where you stood, as closing its window does.
- Menus: a long mod name on the mods page no longer runs into the list, and an options page scrolled by its edge stays where the finger left it.
- Android: Cancel works at once while the app is still looking through the folder you chose, before the copy begins.
- Phone guide: copy your whole Serious Sam 2 folder to the phone, not only the `.gro` files. The `Content` folder holds your mods and the language of a Russian or other language copy.
- Grass follows the view distance option: on Low and Medium it thins out softly where it ends, and whole squares of it no longer come and go as you walk; on Ultra it reaches farther.
- On very wide screens (32:9) the beam gun is drawn again when you hold it, and the other weapons are less stretched there.
- Mods whose name has a capital letter outside the English alphabet (Ü, З) can be turned on; the list of mods said that they had no files.
- A co-op character that came with a mod is no longer forgotten when you host, join or look at the page of characters while that mod is off.
- A single-player game, or one you host, after a co-op game you joined in the same run: an enemy you hit from behind turns on you again, and the level's scripts know that it was you who hit something.

- Copying the game's files: after a copy that was stopped and then a whole one from another folder, the game no longer asks at every start to finish the copy, and the piece that was left no longer takes up space.
- Android: the game remembers the list of the files in its archives between starts, as on a PC, instead of reading it anew each time.
- Menus without a mouse: the Enter key of the number pad, held a little too long, no longer chooses on the next screen too; left and right in the lists of saved games and profiles stop at the ends instead of jumping about; and back from "Single Player" the main menu stands on that row again.
- Co-op: the shots of a player who has joined hit enemies on a moving lift where they are seen, and go through a door as soon as it is seen open.
- Co-op: the rockets, grenades, plasma and flames of a player who has joined no longer fly through shut doors and lifts.
- Co-op: the shots of a player with a slow connection (from about 250 ms) hit what they see again, and a quick shot while turning goes where they aimed, also when the host's game runs at under 60 frames a second.
- Co-op, for who joined: a rocket or grenade of their own that burst on an enemy near them no longer flies on behind the enemy for a moment on a slow connection.
- Long subtitles in the largest sizes (extra large subtitles together with a large text size) no longer run off the screen, in movies and in the levels.
- The sniper scope of a player who holds it ("Sniper scope: hold") no longer stays on after switching to another window, opening the chat or a movie, where the release of the button is not heard.
- The game's log goes on, and keeps its older files, when another program has it open at the moment a new file is begun. It stopped then, so a report sent after a crash lacked the last minutes.
- Linux: the keys and the crosshair of the original game's profile are taken over also from a copy of the game whose folder names are in small letters.
- After a player chose another profile, the name and character for co-op, the other co-op settings and the places and sizes of the touch buttons went on being kept in the profile the game had started with. Each profile keeps its own now.
- The quick save of a co-op game you host no longer replaces the quick save of your own campaign, and "Continue" no longer opens it. It is in the load list as "CO-OP QUICK SAVE", and F9 loads it while you host.
- On a server, whoever had loaded a level first could pass a vote alone (start the chapter again, go to another level) while the others were still loading. Players who are still loading count now.
- While a recorded co-op game is watched, the reload key and the hand grenade key no longer do anything in the picture.
- Co-op: a player whose copy of the game has other patches than the host's is told so when a level is not the same in both. They used to play on with things missing or in the wrong place.
- A copy of the game without its patches, or with only the early ones, has its real menus, lettering, pictures and crosshair. It had a bare list of buttons for a menu.
- A report sent after a crash says more about it: the log no longer has a line for every single shot.
- A level that starts while the game's window is in the background has its music when the player comes back. Its music was given up after two seconds and the level stayed without.
- On Windows, the sound comes back at once after headphones connect or leave. It could stay away for minutes.
- With a copy of the game that has none of its patches, "Choose left weapon" and "Sprint always: ON" are written on the screen again, with letters that turn. The file of that effect was not understood and nothing was shown.
- On a phone, the screen goes dark again when the game is left in a menu or on pause for a few minutes, instead of staying on until the battery is empty.
- Touch controls: a button under two fingers stays pressed until both are lifted.
- On a phone whose graphics driver crashes the game at every start or every level, the game tries OpenGL by itself after the second crash.
- A phone or PC whose Vulkan driver is there but fails to start gets the game with OpenGL instead of the message that the renderer cannot start.
- On Android 10 the first page offers only "Choose game folder", which works there. Its big button asked for access to all files, which that Android does not have, and the game's folder was then "not found".
- On a phone, a second import of the game's files (for a language, a mod or a patch) that is stopped half way no longer locks the player out: the game that was there starts as before, and the import can be continued later.
- A co-op guest who is hurt or dies under water hears the underwater sound for it, as the host does, instead of the cry on land.
- A part of a level that starts while the player lies dead, such as when their last rocket also killed the last enemy, is where they come back; they used to be sent back to the part before, with its enemies alive again.
- With more enemies than the level has (the co-op option), each group arrives in its whole formation, as in the original.
- On a fast ride, a stutter or a low frame rate could carry the player over the place that starts the next part of a level, which then never came. What is passed between two frames counts now.
- Enemies that charge and kick, such as the Neanderthals, turn back at the player at once instead of standing idle for up to a second after each kick. Kleerofski charges at where the player stood, so that one can step aside.
- Exploding barrels and other things, lava, and an enemy's own rockets hurt enemies as much as in the original; they did six times that.
- An enemy whose gun sticks through a wall or a door hits that with its rocket, as in the original, instead of sending it on from there.
- Grenades and cannon balls bounce off crates, barrels and other things, as in the original, and burst on characters only; one that comes back to the player who fired it bursts on them.
- On Tourist and Easy the player's own rockets, grenades and cannon balls no longer hurt them, as in the original.
- Enemies of one kind hurt each other with the blasts of their rockets, as in the original; only a direct hit among them does nothing.
- An enemy that dies burning burns on as it falls and lies there; the fire used to go out at the moment of death.
- The kills at the end of a level count every dead enemy, also one that another enemy, a trap or lava killed, so that all of them can be reached; the score is still only for the player's own.
- Big enemy projectiles (a tank's rockets, cannon balls, thrown axes and rocks) hit a player whom they visibly touch; they used to fly past unless their very middle came close.
- The red flash tells which side a rocket or another projectile that hit a player directly came from.
- Enemies who run into a light crate or barrel knock it aside instead of bouncing off it as off a wall; a heavy one still stops them.
- Enemies come straight to a player who stands under a walkway, a balcony or stairs: they looked for a way to the floor overhead, went a long way round or stood still. The same goes for your allies, and for those who fight them.

## [0.1.8] - 2027-01-01

### Fixed

- Co-op: when a guest's connection stood still for some seconds, the sounds and sparks of that time no longer come all at once when it is back.
- A swipe on a laptop's touchpad, or a wheel that turns without notches, no longer runs through all your weapons or to the end of Netricsa's page. The number pad's arrows work in the menus.
- Turrets, mounted guns and vehicles have their sight, as in the original: a ring that grows with what is near and takes the colour of an enemy's health.
- Enemies hop over rocks and other scenery that can be destroyed, also from an invisible ramp: in the hollow log of `2_5` the dogs and the bulls with rockets come down to you instead of pushing at the rocks or wandering off.
- Co-op over a slow or crowded connection: joining a big level no longer hangs on "waiting for the host". The host sends the level's state as fast as the guest's connection takes it, and who needed more than ten seconds for it then sees the game go on.
- Linux: "exclusive" fullscreen on a Wayland desktop fills the screen instead of leaving the game in its window, a link that no browser opens shows its address, and the first start lists the game of your Steam once, not twice.
- When the game cannot start, loses the graphics card or crashes, it says so in German or Russian too if you play in that language, and so does the phone's question about sending a report.
- On a phone, the arrow on the page that starts a co-op game no longer covers the line about playing over the internet.
- German and Russian: on the screen at the end of a co-op level the players' numbers no longer run over the rest, and the movies page and the host's list of players are translated in full.
- More of the sky is there: the horizon in `1_4`, the whirl of clouds over `4_2` to `4_4`, the haze in `6_5` and the city's skyline in `7_1` and `7_2`. Old devices that have only OpenGL show them too.
- In German and Russian, the controls page and the on-screen hints name the keys, the mouse buttons and the controller's buttons in that language.
- On a phone, the long lines of the German and Russian in-game menu no longer run into each other. The field of view no longer shows a question mark after its number, and an action without a key says so in both languages.
- Clouds move across the sky in fourteen levels, as in the original; they were missing. Rays of light fall through them in Kwongo's arena, and lightning shows in the sky of `4_3`.
- Co-op: you see and hear a teammate's slower gun again while they fire a fast one in the other hand.
- Co-op guests: you are no longer pulled back when Serious Speed or Serious Jump runs out, and the view sways smoothly under water.
- The number of enemies at the end of a level counts those that come out of others or out of crates, as in the original.
- On German, French and similar keyboards, the controls page and the on-screen hints now show the letter printed on a key once you have pressed it (Y instead of Z, for example).
- Android: an accidental Back swipe no longer cancels a level while it loads, or throws you out of a co-op game.
- The loading bar no longer jumps back shortly before the level starts.
- Pressing the quick save key while a level loads no longer replaces your quick save with the start of that level.
- With a beam gun in one hand and another weapon in the other, the beam no longer flickers on your teammates' screens, and the third-person view shows it from the left hand too.
- Co-op host: on a fast screen, teammates no longer shake under their names, or in front of the camera when you watch them after dying.
- A door that closes on you while you stand still moves you aside instead of going through you, and a quick tap on crouch no longer makes the view jump.
- On a phone, a co-op game has a SCORE button that shows everyone's kills, deaths and ping. Lists also follow a quick flick at its full speed.
- Co-op: games that could not be joined no longer push the recorded ones out of the list, a click while you write in the chat no longer shoots, and a server counts a vote again when somebody leaves.
- Co-op: a scene no longer lags behind its voices after a menu was open, and skipping it stops the talking for every player. A mouse button or trigger that opens Netricsa closes it too.
- An update no longer fails because a virus scanner is still looking at the new program, and one that does fail says where to get the new version.
- Co-op: whoever comes back in the middle of a level has at least the weapons and ammunition that a new player gets there, and the host starts the next level with as much ammunition as the guests.
- What you carry comes with you through a co-op portal instead of flying after you through the walls, and you let go of it when the game puts you into a vehicle.
- When a chapter starts again, the smoke, sparks and blasts its scripts start at once play again, for co-op guests too.
- Co-op: a teammate's mark stands on its place on phones and wide monitors too, the score table shows who is dead, and on a phone the deaths are no longer written over the chat.
- Co-op: when a chapter starts again after the team died, its first enemies come in the number for all players, not for one.
- Weapons: a cannon or grenade launcher you were charging no longer goes off when you die, a Serious Bomb thrown just before you get into a vehicle explodes, and with "only if stronger" a weaker weapon taken right after a stronger one no longer replaces it.
- Co-op: while you lie dead and watch a teammate, you hear what happens around them, not around your own body. A saw's engine and the sound of diving stop when you die.
- A boss or another enemy no longer throws you about during a cutscene or while you are invulnerable, and a boss that falls out of the level dies, so that the fight can end.

## [0.1.7] - 2026-12-31

### Added

- On a phone, the import reads the game out of a ZIP file: copy the packed game to the phone as one file. With access to all files the game finds it by itself, also in Download; without, put it into a folder of its own and choose that folder.
- With a gamepad you can choose the weapon in your left hand: hold D-pad left and press a shoulder button. A tap still switches the second weapon on or off.
- A PlayStation controller's buttons are called by their own names (Cross, Circle, L1) and shown in the menus' bars, no longer as A, B and LB.

### Changed

- While you watch a co-op game you recorded, the jump key plays it 2, 4 or 8 times as fast, and opening the menu pauses it.
- On a server whose owner allows it (`--vote-level`), Change Level in the pause menu shows the levels with their pictures, and the players vote for one there. Before, it took `!map` in the chat.
- The co-op games you recorded (Options, Network, Record joined games) are in the list of PLAY DEMOS in the main menu and play from there, also on a phone.

### Fixed

- A co-op game with a password: wrong passwords are counted by the address, so trying again from another port no longer gives new tries, and the host's log says when somebody guesses.
- Getting off a vehicle or a ball that stands against a wall puts you on the side with room, not behind the wall.
- Dedicated server: a level that cannot be loaded no longer ends the server and everybody's game with it; it goes on in another level and says so in the chat. Its console has `ban NUMBER`. Votes no longer wait for a player whose connection is dead, and two players of the same name are told apart by a number.
- A quick tap counts at a low frame rate: crouch and sprint set to "toggle" switch even when the tap is shorter than a frame, and in co-op a guest's quick shot is no longer lost when the host's game runs slowly or the shot arrives late in a burst.
- Mods: a mod with one damaged level description no longer leaves the game without any level at every start; a mod that was put into the wrong folder or lacks a file is listed on the SELECT MOD page with the reason instead of not at all; a mod that needs a missing mod by way of another one says so before it is turned on.
- In Russian and German: a server's questions about votes in the chat, and the keys of the keyboard on the screen, are translated (a German player also gets the ä first when holding the a); the page for mods and the automatic language are called as in the menu; "1 day ago", the shadows and the size of the subtitles read right; the first-run pages keep to the language you chose.
- On a phone, when a game file is missing or damaged, the first page now says which one, and a whole copy elsewhere on the phone is used instead; before, it spoke of an option nobody had typed, and another folder that was chosen was forgotten at the next start. On a PC, a typed folder may start with `~`, and one that is not a full path is remembered too.
- A window stretched over several monitors (more than 8192 pixels wide) no longer ends the game with a message about the graphics card, and the picture no longer gets blurrier for a while after the window was dragged or the PC slept.
- A file of settings, controls or level records that cannot be read is no longer replaced by an empty one: it is kept beside it and you are told. A save is no longer lost when a virus scanner looks at the old one at that moment, and "New Game" also asks before it takes the place of a newer version's automatic save.
- Dedicated server: a player who does nothing for 20 minutes is also sent away when their connection was lost at that very moment.
- Co-op: a player who is still loading or has lost the connection no longer holds up the vote to skip a cutscene.
- Closing the game during the campaign's ending (or a phone doing so) no longer puts CONTINUE back before the last fight.
- When CONTINUE cannot load your newest save (its mod is off, for example), it now says so, and that save is kept in the load list instead of being replaced by the next automatic one.
- A level reached by CONTINUE right after the one before it was finished plays its opening films.
- On a phone, the game no longer keeps a processor core busy while it is in the background or under another app's page: less heat, and less battery used.
- On a phone, the NETRICSA page no longer names keyboard keys: its bottom line says what to tap and drag, and a tap on "exit" closes the page. While an old demo plays, a tap pauses it.
- "Default settings" goes back to the graphics quality the game chose for your device at the first start. Before, it set High everywhere, too much for most phones and laptops. The rules a co-op guest cannot change now say so.
- Long subtitles of the films stay on the screen, with a bar as wide as the line, and two Russian buttons of the setup screen fit their text.
- A thing you carry no longer goes through the end of a wall when you turn quickly; one thrown at that moment was lost behind the wall.
- In co-op, the minigun, saw or beam of the only other player no longer goes on sounding after they left while firing.
- When the players of a server vote somebody out, others who play from the same address (two phones on one Wi-Fi) can still come back after a lost connection.

## [0.1.6] - 2026-12-31

### Changed

- Sprinting (Shift, or RUN on a phone) and combo weapons (a different weapon in each hand: Z, or the button between the weapon arrows) are now on from the start, also for you who played before. To play without them, switch them off once more in Options, Game. In co-op the host still decides whether anybody sprints; a guest of a host that does not allow it is no longer pulled back at every step.

### Fixed

- In co-op every player can take the Serious Bombs that lie in the secrets, once each, like the other weapons; the first one to find a bomb took it from everybody else.
- Co-op guests see what an enemy does when it strikes, shoots or acts: the right animation, from its start, and the weapon it draws or throws. Before, many enemies attacked a guest without moving. Host and guest both need this version for it; with 0.1.5 it stays as it was.
- Co-op: a guest's game sends less than half as many packets as before, which helps on a slow upload and a phone's mobile network. Host and guest both need this version for it.
- Co-op guests see the other players crouch, swim, dive, jump and fall, with the dust or the splash of their steps; before, they always stood or ran. And what a guest picks up is heard, by them and by the players near them: only the host's own pick-ups had a sound for everybody.
- Co-op guests see enemies turn their upper body and head to the player they aim at, the Pyramid open its doors, and new enemies rise out of the ground or appear with their animation; and the health bars of bosses are right also when the host plays at another difficulty.
- Co-op: the guns of the other players sound and flash when they fire. Guests heard and saw every gun go off five times a second while its trigger was held, a shotgun too and an empty one; and the minigun, the circular saw and the beam gun of another player made no sound at all, for the host neither.
- Co-op: whoever cannot join because the mods differ now reads which mods the host plays with, or of which mod they have another version, instead of having to ask.
- Co-op guests go by the host's rules: with infinite ammunition their guns no longer count down, no lives show when the host turned lives off, and with more enemies they can carry the extra ammunition and see the right totals at the end of a level.
- Sprinting also makes a swimmer and a diver faster, as in the original. In co-op both the host and the guest need this version for it.
- On a dedicated server the players can throw somebody out: Players in the pause menu, or `!kick NAME` in the chat, is a vote, and more than half of the others decide. A server started with `--vote-level` also lets them choose the level with `!map 2_1`.
- New option on the Network page: Record joined games. It keeps the co-op games you join as files (names and chat included) beside the log, and `ss2-app --replay FILE` plays one again on a PC.
- Co-op guests can switch their auto jump off (when the host has this version too), and with "Auto weapon change" on, a weapon they pick up again comes to their hand as in single player.
- Co-op guests no longer see enemies and players slide on past the spot where they stopped and jump back when they move again.
- Co-op: movies and cut-scenes are skipped by a vote. Before, one player could skip a movie and play on while another still watched it, and a single press ended a cut-scene for everybody. Now more than half of the players have to press skip, the count is on the screen, and the level waits until the movie is over for all. Everybody needs the new version for this; a player with 0.1.x still skips movies alone.
- The narrator of a movie stops when the movie is skipped; the line being spoken went on over what came next.
- Player profiles no longer vanish from the list when the file that lists them is damaged or empty (a power cut, a flat battery, a slip in an editor): the game used to start as the first player, and the next profile made or renamed then dropped the others for good. The list is now mended from its backup and from the profiles' own folders. Settings, key bindings, options, the chosen mods and the game's folder are also written so that a power cut cannot leave an empty file.
- Co-op: a guest no longer throws a grenade or fires into a cut-scene, and with friendly fire on, a teammate's explosion now also hurts on Tourist and Easy (only a player's own blast is harmless there).
- Leaving the game during a movie (the Home button, a locked phone, a call) now stops the movie's sound at once, and the movie goes on where it was when you are back; the ticking of the level statistics stops too. On a phone the sound used to play on over the home screen, and the movie jumped ahead or was over on return.
- Co-op: a game you join is guarded better against a faulty or ill-meaning host: made-up file names can no longer fill the memory, a level name of any length is not taken, and a body with impossible numbers is not drawn.
- "Continue" loads the save you made last, also when the clock of the computer was wrong for a while: it went by the clock, so a save from a day with the date ahead stayed "the newest" and the progress after it was passed over. The save list calls a save of another version that, not damaged, and a save that could not be loaded no longer leaves a word about its mods for the next game.
- First start: whoever picks a packed copy of the game (`.zip`, `.rar`, `.7z`) is told to unpack it first, and one who has not installed the game to install it; what the check of the folder found, and what to do about it, is in German and Russian too. A PC without a graphics driver is told at the main menu why the game is so slow.
- On a dedicated server the players can start a stuck chapter again: "Restart Chapter" in the pause menu, or `!restart` in the chat, is a vote, and more than half of the players decide. A server whose port is taken now ends and says so, instead of running where nobody can reach it, and one failed write no longer makes it forget where the game is.
- A dedicated server gives the seat of a player who did nothing for 20 minutes to somebody else; they read why and can join again.
- Phone: a letter held on the on-screen keyboard shows its other forms (`é è ê`, `ä`, `ñ`, `ł`, `ё є`, `ї`): slide to one and lift. Names with them could not be typed before.
- The numbers of the players in the statistics of a co-op level are fully in German and Russian, and the language option shows French, Spanish, Italian, Polish and Czech by name.
- The barrels of the minigun and the beam gun and the blade of the circular saw spin after a long time in a level too: they flickered between a few positions after some minutes and stood still after 18. Looping sounds of a level are stopped at the end of their round after hours as well.
- With a weapon in each hand the grenades no longer lie over the left weapon's ammunition: they stand beside it.
- Co-op: every player can carry something at the same time. While one held a thing, nobody else could pick anything up.
- With a weapon of its own in each hand, a left weapon that runs out of ammunition gives way to one that can fire, as the right one does. It stayed in the hand before, and the key for the left hand could not change it either.
- `2_5 Land of Giants`: a match no longer breaks in your hand 15 seconds after you took it, so it can be carried to the dynamite, and it burns now; so does the burning rabbit of `7_2 City Part II`.
- Co-op: a guest with a fast screen no longer sends several times the packets of one with a slow screen (about a fifth of the traffic is left at 240 frames a second), the host sends less than half as many small packets, and what happens in the world gets through a line with short drop-outs, as Wi-Fi has them, sooner. Works with hosts and guests of 0.1.x.
- Co-op: fights need far less of the line (2 to 4 times smaller updates in the levels measured), and on a line that loses packets the others move more smoothly: an enemy who appears or dies no longer makes the host send most of the level's state again. Needs this version on both sides; with 0.1.x it plays as before.
- Co-op: a guest's vehicle (ball, hovercraft, helicopter, dinosaur, gun turret) answers their keys at once, as their own feet do. It used to wait for the host's answer, a whole trip there and back. Works with hosts of 0.1.x.
- Co-op: a guest checks what they see against the host's list, many times a second: an enemy or item that is missing on their screen appears at once, and one that the host no longer has goes away. Before, a lost packet could leave an enemy invisible for a third of a second, and a fault for longer. Works with hosts of 0.1.x.
- Co-op: every player has a vehicle of their own where a level puts one ball or one hovercraft for all (the ball of "Approaching the City", `1_4`, and the hovercraft of `1_4`, `1_7`, `5_1`, `5_2` and `7_7`), also who joins later. Hovercraft that hung in the air out of reach (`5_2`, the last fight of `7_7`) come down to the floor, in single player too.

## [0.1.5] - 2026-12-30

### Added

- `1_6 Inside Temple`: the wooden swing over the pit now swings: it hangs on a hinge that lets it go 30 degrees to each side, a jump onto it sets it swinging (a heavy swing, so a landing sways it a little and a walk to and fro more), and you go with it and can walk off either side. In a co-op game it hangs still, as before.
- Touch screens: on MOVE AND RESIZE BUTTONS there are now two ready-made layouts, COMPACT (buttons closer to the corners and a little smaller, for small hands and small phones) and LARGE (bigger and farther apart), made to fit your screen and clear of the health, ammunition and crosshair, also when you change the overall size or the hand later; you can move and resize single buttons from either, UNDO takes the last choice (or RESET) back, and CANCEL leaves all as it was. On a phone a button now gives a short tick under the finger when you press it (Options, Controls, Touch button vibration turns it off; it is also off when the phone's own touch vibration is).
- Android: when you choose the game's folder again over an older copy, the copy now ends up with what the new folder holds: an old patch, another edition's language files or a mod you uninstalled are taken away at the end, but only after the new copy is whole and checked, and never your saves or settings. The first page shows the patch level of your copy, the copy page shows the folder's too, mods that could not be copied are named when it ends, and the first page says that mods are copied too.

### Fixed

- Co-op, as a guest: an enemy that your own shot had brought down on your screen, while the host's enemy lived on, no longer disappears for good (it kept shooting you and could be hit, but you could not see it); the host alone decides who dies, and an enemy that a script shows or hides is drawn or dropped at once.
- Co-op, as a guest: a crate or a wall that only your own shot had broken on your screen, while the host's still stood, no longer stays broken for you; you walked into something you could not see and were set back.
- Co-op, as a guest: an enemy that your own shot would have knocked down stays in your way until the host says that it is down; before, you could walk into it on your screen for the rest of its life and were set back each time. One that the host has knocked down no longer stops you.
- Co-op: a guest is set back much less in a fight. On a slow screen (60 frames a second, a phone) the host stood a tick behind the guest's inputs over and over, so the guest was set back a step at most snapshots; and an enemy that moves its body while it idles or walks is now in the same place for the guest's walking as for the host's, so standing against one no longer sets you back at every snapshot.
- Co-op, when you host and play: your picture no longer shakes while a guest rides a lift or a vehicle, and is smooth again on a lift of your own.
- The picture no longer freezes while the game writes its log: a busy disk or a virus scanner could hold it up for a moment, and marking text in the black console window on Windows stopped the whole game until you let go.
- Co-op, as a guest: at the end of a level you see its statistics, with every player's score, while the host gets ready for the next level; before, you often stood in the finished level under "Waiting for the host..." (on a dedicated server for about 15 seconds).
- A custom level no longer costs you your campaign: if you closed the game (or left it, on a phone) in a level of "Custom Level", "Continue" went on there as if it were the campaign, and its next checkpoint was written over the campaign's automatic save. A custom level now has a save of its own ("CUSTOM LEVEL: WHERE YOU LEFT OFF" in the load list) and stays one after a load. "Continue" still loads the save written last.
- A saved game loaded while the options are set to another difficulty no longer brings its enemies back with the wrong health after you die (twice as much or half, between Tourist and the others).
- Co-op, as a guest: an effect that a level plays more than once (an explosion, dust) is seen every time, not only the first, and joining in the middle of a level no longer plays all the earlier ones at once.
- Co-op, when you host: a chat line that was still open when the level ended no longer takes your keys in the next level.

## [0.1.4] - 2026-12-30

### Added

- Touch screens: each button and the move stick can be made smaller or bigger on its own. Options, Game options, Controls, MOVE AND RESIZE BUTTONS (it was MOVE TOUCH BUTTONS): tap a control, then tap - or +, or pinch it with two fingers; DONE keeps the sizes and RESET puts everything back.
- A Russian (or other language) edition of the game now plays in its language: the files it keeps loose beside the `.gro` archives (the folders of `Content/SeriousSam2/Locales/`, its texts, subtitles, fonts, voices and movies, and loose replacements of those at their usual places) are read over the archives, which before were all the game looked at, so such a game came up English. Russian texts saved in Windows-1251 are read right. A file that cannot be read is skipped, the archive's is used. Levels and models are never taken from loose files, so co-op with a game that has none is unchanged.
- Android: copying the game's files also copies the mods of your install (the `.mod` and `.nfo` files and the mod's own folder in `Content`), so a mod can be turned on on the phone; a mod that needs program code of its own, like InSamnity! 2, cannot run here and is not copied. If you copied before, choose the game's folder again: only what is missing is copied. The empty MODS page now says where a mod goes, on a phone and on a PC.
- Android: copying the game's files also copies those language files of an edition. If you copied before, choose the game's folder again: only the missing files are copied, not the archives. Playing from the shared folder needs nothing.

### Fixed

- `1_6 Inside Temple`: the wooden swing that hangs over the pit holds you when you jump on it; you fell through it before. The same goes for everything else that hangs on ropes or hinges: the hanging ledges of `1_1`, `1_5`, `2_3` and `2_4`, the raft of `1_2`, the training bags and spiked posts of `3_4`.
- On the Medium and Low graphics levels enemies and other characters no longer vanish long before they do on High (a Kleer at about 85 m on Medium and 45 m on Low instead of 150 m, a small one at under 20 m on Low), so nobody invisible shoots at a player any more. High and Ultra draw as before.
- Mods: a mod that only the game's own patches describe, with none of its files in your folder (a patched game without InSamnity! 2 or Renovation listed both, "off", and could switch them on), is no longer listed on the MODS page, so the empty page now says how a mod gets in. It can no longer be started, count as a mod in co-op (where a host or guest with it switched on was refused for "other mods") or make a loaded save complain about other mods. A choice saved by an older version that holds one is quietly left out.
- Mods: when one mod a player chose is no longer in the game's folder, the others they chose still start (before, none did) and the game names the missing one. A damaged `mods.toml` is now said on screen instead of being skipped quietly, and a server says in its log which mods it plays and where that choice came from (`--mod` is in its `--help`).
- On the Medium and Low graphics levels (the automatic ones for built-in graphics and most phones) whole buildings, big trees and tower blocks no longer vanish far too near, leaving holes to the sky (the back of the hall in the temple, the palace roofs, the city's building ring, the swamp's tree trunks): only small things are still dropped sooner, and big ones keep the distance the level gives them. The High and Ultra levels draw as before.

## [0.1.3] - 2026-12-29

### Added

- Android: the on-screen keyboard types Russian (a second page of letters, "абв", with Ё and Ъ left out; a Russian game starts on it), has a "paste" key that pastes what you copied, and its "cancel" key is now in the top corner, away from the page key. Its keys are at least 7 mm on your phone and kept off the screen's edge, and a name box moves up above it so you see what you type.
- Android: on the loading screen of a level a tap starts the game when your finger lifts, and dragging up or down scrolls the description.
- Palms, trees, mushrooms and the big cage shake when a shot breaks them, and what is left of a tree sways on, as in the original.
- Klodovik the parrot beats his wings and looks about where he waits to be picked up, as in the original (before, he hung there stiff).
- The cans a vending machine throws rattle as they fly, and go quiet where they land (also for a co-op guest).
- The level list (Single Player, Custom Level) and the single player settings look like the game's other list pages, with the logo, the caption and the Back button, and the level list names the planets properly (M'Digbo, Chi Fang and so on) instead of folder names.
- Russian: the game's own texts (the first-run wizard, the words our menus add, the options and their hints, the co-op messages, the save and mod pages, the phone's touch hints) are now in Russian. A system set to Russian picks it on its own, and the Language row on the Game page lists "rus" for a player who wants to choose it. What the original's own menus, levels and subtitles say stays English unless the install brings its Russian text tables. German gains three lines it lacked: the phone's "Tap to continue" and the scoreboard's "Ping" and "Loss".
- Russian and German: a screen now reads in one language. The labels the original game keeps in its own texts (the main menu, the options pages and their rows and words, the pause and game-over menus, the co-op pages, statistics, pickup and HUD messages) and the phone's pages that copy the game's files have a line in both, and the Language row shows each language by its own name (Deutsch, Русский, English). The names of levels, characters and weapons stay as the game writes them; where a player's install has tables of its own for a language, those still win.
- Android: the game finds your Serious Sam 2 folder wherever you put it: under any name, in Download, inside another folder or on a memory card. Before, it had to be called `SeriousSam2` and lie at the top of the phone's storage.
- Android: after a crash the game offers, the next time you open it, to send a report. You choose who gets it (our Telegram group, for example); it is also saved in Download, in the folder SS2RS. Nothing is ever sent by itself, and IP addresses are left out.
- Android: "Telegram Group" in the main menu can also send such a report at any time, for a picture that is black, wrong or slow.
- Android: the page that copies the game's files says how fast it goes and about how long it still takes.
- Android: when the phone says it is running short of memory, the game gives back what it can do without (for now the loading screen's pictures, a few megabytes at most), and logs how much, so that the phone has a little less reason to close the game in the middle of play.
- Android: when copying the game's files was cut off (the phone closed the app, say), the first page says so and offers "Continue copying".
- With Vulkan (nearly every phone): what the graphics driver prepares for the game is kept, so that it need not be done again after every start. Meant to shorten the first loading screen on a phone; on a PC most drivers do this themselves, so expect no difference there.
- Co-op, for a guest on a poor line (a phone on a cell, wifi that drops packets): a press or a shot that reaches the host a moment late is no longer thrown away, and the host and the guest agree on where the guest's body is after their game stuttered (before, a stutter of a fifth of a second left it about three quarters of a metre off and they were pulled back). Enemies cannot kill a guest whose connection is silent for more than a second (up to 20 seconds, then not again for 40). A guest whose events pile up (a big fight) no longer loses the ones past the first 256 of a frame. Still missing: the host cannot tell the guest that infinite ammunition or "lives off" is on, so their gun counts down while they fire and their lives figure shows.
- Android: the game is saved when you leave it for another app or the screen goes dark, and "Continue" goes on from there. Before, a phone that closed the game meanwhile put you back to the start of the level. The save list shows this save as "Where you left off".

### Fixed

- Android: the Back swipe from the side of the screen no longer fires while you type on the on-screen keyboard, and no longer throws you out of the next level's loading screen or out of a co-op game while its statistics wait for the host (the "leave the game" button still does).
- Android: a popup over the profile or save list no longer counts as a list you scroll, so a thumb that rolls on YES or OK still presses it, and a tap may stray 8 dp (a size that follows the screen's density) and still be a tap.
- Android: on the options page a tap on the name of a volume or count row only selects the row (the arrows and the track change it), and the row under a finger shows it is the one.
- On the screens drawn plainly (the first-run page where you type the game's folder, and menus before the game's files are found) the words of the screen behind were drawn on top of the on-screen keyboard's keys, and the developer console had the same fault. The keyboard (and console) now cover them, and the keyboard's panel is opaque.
- Android: a held "delete" on the on-screen keyboard stops when the keyboard goes away or the game loses focus, instead of going on.
- Android: a swipe or the Back button during the copy of the game's files no longer throws the copy away: the screen asks "Stop the copy?" first (Stop or Go on), and Escape on a PC does the same.
- Android: a folder that holds only a zip, rar or 7z copy of the game now says so ("Unpack it first with a file manager, then choose the unpacked folder"), and the first page says the game's folder must be unpacked.
- The sound waits with the game: in the pause menu, on Netricsa's page, in the console, with the window out of focus or the phone in the background, a line of speech or a sound that was playing is held where it was and goes on when you come back, instead of ending unheard while its subtitle stays on.
- Co-op: while you read Netricsa or have the pause menu up, a line a character says is no longer left waiting to show one after another, long after the speech is over, and an old damage flash or pickup line no longer shows when you come back. With the window out of focus a line waits with its voice.
- Co-op: Netricsa's page follows the game while it is open: kills, score, secrets, playing time and the objectives are brought up to date every second, and the page keeps where you scrolled.
- A note of the game itself ("Game loaded", "The game was not saved: ...") shows at once in a place of its own, no longer after a running conversation, and no longer pushes a conversation's lines out.
- "Choose left weapon", "Sprint always: ON/OFF" and the chat's "Not sent: the host does not answer." read in German and Russian.
- Co-op: the lines that tell who died no longer lie over the power-up bars or under a phone's camera cut-out, and no co-op overlay (names, pings, chat, "Watching", score table) is drawn over the statistics screen. A teammate's name tag shows health above 100 (a second white bar), as your own bars do.
- Movie subtitles wrap by the width of the letters, so a long line of capitals or Russian is no longer cut at the screen's edges.
- A dead player cannot open Netricsa's page any more (the respawn prompt was drawn over it); the crosshair you chose, when its picture is missing, is replaced by the default one, or a plain cross, instead of none; and skipping a cutscene stops the line and the voice that were still going.
- On a phone, a level that loads slowly no longer leaves every sound a third of a second late for the rest of the session: the sound's head start grows only when the sound really stutters, and it shrinks back after half a minute without a stutter.
- In a story movie the picture follows what you hear, not what the sound system has already played, so voices and lips no longer part by a few hundredths of a second.
- A boss's and a big enemy's cries are no longer dropped behind footsteps when the Sound count option is low; a music track that cannot be read is tried once more and logged; leaving a level no longer cuts the click of the menu command that left it.
- An output device you chose in the options, which was not there when the game started (a headset you plugged in later), is used as soon as it appears, and the options screen no longer stops while the system lists the sound devices.
- Android: the game is also saved when something takes the screen from it without closing it (the notification shade, a call, on Android 8 a dark screen), so "Continue" loses less if the phone closes the game afterwards.
- A new window mode or resolution is kept in your settings files only when you answer "Keep these settings?" with Yes. Before, it was written at once, so a black or out-of-range picture and a game closed from outside started in the same mode the next time.
- Borderless and exclusive fullscreen go to the monitor the game is on (before, always the main one), the Resolution list is that monitor's, and the game opens on that monitor the next time. A window size as large as the screen is made to fit, so that Apply and Back stay in view. In Borderless the Resolution row asks nothing, since the picture has the screen's own size.
- In a co-op game a guest's Difficulty row says it is for their own next game, since the host's difficulty holds.
- Dragging a slider on the options screen no longer writes the settings files at every step: they are written when you let go (and when the game closes or goes to the background).
- A `--set` value of the command line (`--set vsync=off`, a rule) is for that run only: another option you change no longer saves it into your settings.
- Changing the language redraws the open options screen in it at once, on the same page and row.
- Android: a gamepad that the phone does not list as one (some do not) keeps working after its first button; before, the game stopped hearing it at once. A held stick, trigger or button also stays held when the game's window takes one button press first.
- Android: a gamepad whose right stick and triggers are laid out the generic way (many cheap pads, and Xbox pads on a cable) now turns the camera with its right stick, and its triggers no longer turn the camera.
- Android 8: a game in play waits in its pause menu after the screen went dark, also on a phone without a lock screen (it went on by itself before).
- "New Game" asks "Start a new game? Your automatic save will be replaced." when you have an automatic save of the campaign, and starts only on Yes (it opens on No). Before, a tap on a difficulty took your "Continue" place away without a word.
- A level started from "Custom Level" no longer writes over the campaign's automatic save: "Continue" still goes on where your campaign was.
- A game you host for co-op keeps its automatic saves in files of its own ("CO-OP AUTOSAVE" in the load list) and no longer takes the place of your single player's; finishing a hosted campaign removes only those. "Continue" does not offer them.
- Closing the game's window on a PC (Alt+F4, the X, logging off) saves where you stood, as the phone does when you leave, and "Continue" goes on from there.
- Co-op: when the team reaches the level's exit (or the campaign's end comes) while the host has the pause menu or Netricsa open, the level now ends for everybody at once, and the host's menu gives way to the statistics. Before, nothing happened until the host closed the menu, and the others waited.
- Escape on the loading screen of the campaign's next level, and a next level that cannot be loaded, now take you to the main menu, where "Continue" has what you carried (the list of levels dropped it, and picking the level from there was a run of its own with no automatic save).
- "Restart Chapter" now stops a spoken line or conversation that is going on, so that the old voice and its text do not run on over the chapter's own, and a save made then no longer keeps them.
- When a level's exit leads to a level that is not installed (mods, a partial copy), the game says "The next level (...) is not installed." at the main menu. Before, you were left standing in the frozen exit room with no way on.
- The statistics screen ignores a key, button or click for its first half second, and a key held down from the fight (its repeats) never leaves it, so it is no longer skipped unread by a key you were already pressing.
- "Restart Chapter" says "Only the host can restart the chapter" to a co-op guest, and "This level has no chapter to restart" in a level without one, where it used to do nothing without a word.
- Co-op: a player who is killed while Netricsa's page is open gets the page closed, so that they can respawn at once (before, only after closing it).
- "Restart Level" on the game-over screen asks "Are you sure you want to restart this level?" first, as the original does for its restarts.
- After the end of the campaign "Continue" no longer drops you into the last level's arena from a save you made there before the end (the save stays in the load list).
- "Continue" goes to the next newest save when the newest one cannot be loaded, and tells you only when none can.
- Android: the game starts on phones with memory pages of 16 KB, which some new models with Android 15 or later have. Before, it closed at once there.
- Android 8 to 10: "Allow access to all files" opens the app's page in the phone's settings when the phone no longer shows its own question (you had chosen "Don't ask again"). Before, the button seemed to do nothing.
- Android: with the touch controls, a thumb that lands near the edge of the screen or the camera notch no longer makes you run towards the edge at once: the stick answers only to how far the thumb moves from where it landed.
- Android: while you play a level, the phone's swipe-back from the left and right edges no longer takes a thumb that is steering or looking and opens the pause menu in the middle of a fight (the menus keep it).
- Android: Netricsa's page can be switched between the level's description and its figures with a tap on the page (it was the Use key, Enter or a click, which a finger does not have); a drag still scrolls.
- Android: after you had played with a gamepad, the first finger put back on the screen now works at once; before, it did nothing until you lifted it and put it down again. A finger lifting from the touch stick no longer stops a stick of the gamepad that is still held.
- Android: a finger whose lift the phone lost no longer leaves the stick dead for the next touch.
- Android: in a co-op game, CHAT and MARK are pressed by a tap on them (lands and lifts) and no longer by a thumb that lands there on its way to steering: a drag from them is the move stick, or the look pad.
- Android: the question that offers a new version says that you then open the downloaded file to install it over the game, and that your saves and settings are kept.
- Android: the Back button at the main menu goes to "Quit", and from there asks "Are you serious?". Before, it did nothing.
- A co-op host with several guests does less work in each tick (the snapshots of a level-sized world took about 40 per cent less time in a test with four guests), and a server that runs for days no longer collects a note for every grab and throw of its players. Nothing the players see or the network carries changes.
- Co-op: hosting from the menu on a port that cannot be opened now says so at once ("Cannot host on port N: it is in use or not allowed. Choose another port.") and keeps you on the settings. Before, you were put into a game that looked hosted but that nobody could join.
- Co-op: joining a host by name no longer freezes the game while the name is looked up (on a phone it could freeze it for many seconds). The screen says "Connecting to ..." and has a Cancel button to tap, which brings you back to the Join form with the address you typed. A name nobody knows says "Cannot find NAME. Check the address.".
- Co-op: a host name that has both an IPv6 and an IPv4 address (`localhost` on Windows, for example) is joined by its IPv4 address, the one hosts listen on. Before, it could wait ten seconds and then say "No answer".
- Co-op: the strip that says "Reconnecting to the host..." or "Lost the host" is also drawn over the pause menu, which a phone opens by itself when you leave the game for a moment.
- Co-op: when a host locks you out after too many wrong passwords, the game says "Too many wrong passwords. Try again in N seconds." and no longer asks for the password again as if you had mistyped it.
- The warning on the single player settings page stays between the buttons and the line under it on a phone or a high-resolution screen, where its letters cannot get smaller: a long text now ends in an ellipsis instead of running over that line.
- Android: the game starts on phones without Vulkan (it then draws with OpenGL). Before, it closed at once there.
- Android: when the game cannot start or has to stop, it says why. Before, it just closed, and after some errors it had to be opened twice.
- Android: a quick tap of a gamepad's cross or trigger always counts. Before, one that was shorter than a frame was lost.
- Android: the page where you choose the game's folder is no longer empty now and then (seen on Android 15).
- Android: the game stays open when the phone changes its look while you play: the dark theme in the evening, another wallpaper, bigger or bold text, another language. Before, it closed.
- Android: the game's textures take about half the memory on nearly every phone, and a level's are ready sooner. The picture stays the same, and in the biggest levels your hands and weapons are no longer made blurry to save memory.
- Android: a copy of the game's files that was cut off (the app closed, the phone ran out of space) is no longer taken for a whole one: the app says "The copy of the game's files was not finished. Continue?" and goes on with it, instead of starting without the movies and patches. A damaged archive in the copy is copied again when they tap Try again, and a copy that fails the check shows why, instead of the welcome page with no word.
- Android: copying the game's files goes on in the middle of a file when it was stopped (cancelled, the phone closed the app, a read error). Before, a half-copied file of up to 650 MB started over.
- Android 8 and 9: the page on which you choose the game's folder begins with the phone's storage. Before, it was an empty page, and the storage was hidden in its menu.
- Android: when the phone closes the game for its memory while you choose the folder, it comes back on its first page. Before, it crashed.
- Android: the picture moves evenly. The game starts with 60 frames a second and asks the phone to show 60 pictures too; before, it drew as many as it could, which looked uneven on screens with 90 or 120 and warmed the phone. Options, Video, "Maximum FPS" has 30, 90, 120 and no limit.
- In the four levels where the haze limits how far you see (`1_7_city_metropolis`, `2_5_land_of_giants`, `3_1_chifang_suburbs`, `3_2_chifang_city`), scenery past that distance is no longer drawn, as in the original; it costs less, and a far balloon or tower can end where the haze does.
- With vertical sync on, the game answers the mouse, the gamepad and the fingers a little sooner: it now waits for the screen before it looks at them, not after.
- The little trees (bonsai) of `3_4` and `3_5` have their baked shade now, like the plants around them. Before, they were drawn without it and looked flat beside them.
- A stray grey triangle under the ground of `7_7` is no longer seen from beneath the level; the one other like it, in `dm_deserttemple`, is drawn as the original draws it, on its front only.
- With "Maximum FPS" at 30 the picture stays sharp. Before, the game took the wait between two frames for a slow graphics chip and drew a coarser picture.
- Android: the game needs less of the phone's processor (4 to 11 % less in heavy fights, measured on a PC): it is now compiled with the same care as the PC version.
- The sounds of a level take half the memory (some 30 to 40 MB less), and sound just the same.
- Drawing a fight with many enemies costs the processor 10 to 13 % less (measured on a PC). The picture is the same.
- Big fights are smoother: the moment in which an enemy appears, falls or is cleared away costs the processor up to 30 % less, and every other moment up to 14 % less (measured on a PC). The picture is the same.
- Co-op: hosting a game in a level with many lifts costs far less. In the last level every shot of a guest kept the host's computer busy for more than 3 thousandths of a second, enough to make the game stutter when several fire; now it is a fifth of one (measured on a PC).
- Shots, enemies and shadows find the walls and floors of a level in 20 to 55 % less time, which makes a frame of a heavy fight up to 7 % cheaper for the processor (measured on a PC). Levels load as fast as before.
- The hovering enemy (the `Levitator`, met in one level) now turns to face you at its own turn speed, easing as it comes round, and builds up and brakes its speed with its jets. Before, it kept the way it was placed and slid sideways at you.
- Levels with many lifts and much scenery that can break run faster: in heavy fights the last level needs 29 % less of the processor and Branchester 10 % less (measured on a PC). Levels without them are as fast as before.
- The pages for saving and loading say which mods a game was played with, before you load it. In German, the lines under the picture are German too.
- Two people in the town of Ellenier (level `5_3`), a woman and a man, look as they should. Before, two men of the jungle stood there.

## [0.1.2] - 2026-12-28

The game comes closer to the original: how enemies aim, leap and guide their shots, options and keys that were missing, faces and hands that move, and many sounds, in co-op above all. **It plays together with 0.1.0 and 0.1.1**; only with mods on does everybody need this version. Two habits change, as in the original: every weapon you pick up comes to your hand, and with combo weapons and a mouse the left button fires the left hand. Both can be switched back under Options, Game ("Auto weapon change", "Flip fire buttons"). On a host that still has 0.1.0 or 0.1.1, let the Colts reload by themselves: such a host does not know the new reload key, and some of your shots after it may do no damage until you change the weapon. The known issues listed under 0.1.0 still apply.

### Added

- Four more of the original's options, on the Game page: "Auto weapon change", "View bobbing", "Use auto jump" and "Flip fire buttons". They start as in the original, which changes two things: every new weapon you pick up now comes to your hand (it was only a stronger one; choose "only if stronger" to have that back), and with combo weapons and a mouse the left button now fires the left hand.
- Two keys of the original: **R** reloads the Colts before they are empty, and **X** switches sprinting on and off without holding a key (when "Enable sprinting" is on). Both can be changed under Controls. If you already use R or X for something else, it stays that, and you choose the new keys yourself.
- A power-up shows on the player who has it, as in the original: shiny blue while invulnerable, a few glints while invisible, glowing magma and sparks with serious damage, sparks with serious speed. You see it on the weapons in your hands, on your own body in the view from behind and on the other players in co-op.
- The screens on the rocket and the grenade launcher work: they show the rocket or the grenade and count it down after a shot. A grenade waits in the launcher's tube, and the Serious Bomb's lighter has a flame and its fuse a spark.
- Faces and hands move as in the original: Prince Chan sings with his mouth, a co-op partner's hands close around the weapon, the fuse of the Serious Bomb burns down as you light it, and Klodovik blinks.
- Small movements that were missing: the rotors of helicopters and saucers turn, the villagers blink, the key in the wind-up rhino's back goes round, the flying commander's rotor spins and ZumZum beats its wings. A line of the co-op chat has the original's sound.
- The character chosen on the page of characters in the pause menu is worn at once in the game that is running, in single player and in co-op (the others see it too); single player wears the choice from the start of every level.
- Co-op with mods: the host and the guest must have the same mods, in the same version and order, not only the same names. A guest with other mods is told which mods it has on and what to do, and a game on the LAN list that plays with other mods says "OTHER MODS" before you try to join it. Players without mods are not affected. With mods on, 0.1.1 and this version refuse each other; without mods they play together.

### Fixed

- Enemies aim at your chest, not at your eyes: fewer shots pass over your head while you stand, and crouching gets you out of the way of most of a volley, as in the original game. Ducking behind something low no longer makes them lose sight of you.
- Guided shots of the enemies look for their target themselves, within their range and what is ahead of them, as in the original game: they no longer turn after you from the moment they are fired at any distance, and in co-op they may choose any player or ally. When you ride, they aim ahead of the ride by its speed.
- Enemies that leap (kleers, cavemen, spiders, dogs) hurt the first one they land on, another player or another enemy too, and still hurt when they run into you after the landing. The giant bosses do not count: everybody in their arena stands inside their body.
- Trees, bushes and houses that are shot to pieces keep their own colours when you look at them from further away: broken palms no longer turn white.
- Getting on and off a ride looks as in the original: the view glides to the ride's camera and back instead of jumping, and off again you look the way you climbed down. The vehicle's health and shots show only while you sit in it.
- The hover craft (fighter and saucer) brakes as hard as in the original: from full speed it stands after half the way it needed before. It also goes where you look while it is still turning, as in the original, and the forward and side keys together no longer add up to more than its top speed.
- The hover craft, the helicopter and the rolling ball sound as they move while you drive them. The helicopter and the ball were silent, and the hover craft only hummed as they do standing still.
- Co-op: a guest hears enemies move, as the host does: the scream of a Kamikaze that runs at them, the hoofs of a Kleer, the engines of tanks and planes. The host needs no new version for it.
- An enemy no longer cries out twice at the same time when its animation has a cry of its own (centaurs, rhinos and bosses when they die), and the shots of a fast craft are heard where the craft is, not where it was.
- The balloons that collect power over ChiFang crackle with electricity, as in the original game. The rocket launchers that shoot by themselves no longer leave one more plume of smoke at their exhaust with every shot, and the smoke of some bosses ends with the move it belongs to.
- See-through objects with two sides, such as the glass walls of the last city, are drawn far side first, as in the original. Before, the far side could be painted over the near one.
- Netricsa and Sam stop talking when you die, there is no crosshair while you carry something, and Sam does not look bored right after he threw a hand grenade.
- With the camera behind Sam you can look up 70 degrees at most, as in the original, and a mod's own cameras are used, for Sam and for what they ride (Serious Sam 2 Renovation has one that comes nearer as you look up).
- Long messages are shown whole and inside their box, such as the one that says the host plays with other mods. That one is in German too.
- Netricsa's page follows the text size set under Accessibility, and is no longer too small to read on a small screen.
- German: what was still English is now German: the save, mod and profile lists and their messages, the whole mod page, the co-op found games' marks (PASSWORD, OLDER VERSION) and address hints, the banners and notes while you play, the update notices, the single player settings, the level list and about a hundred and twenty options rows and hints (keys, accessibility, controller, touch, co-op rules).
- Gamepads: the first pull of a trigger after the pad is connected fires on pads whose triggers are on or off, with nothing in between.
- Co-op: a player who sends chat messages without end can no longer make a host that is loading a level or showing the statistics use more and more memory.
- Linux (X11): the mouse no longer turns the view twice as fast as it should. If you turned the mouse sensitivity down for that, turn it up again.
- Linux (X11): when a level is ready while you are in another window, the game no longer catches the mouse pointer, and a click into the game always gives it the mouse.
- Linux (Wayland): a co-op game no longer stops for everybody while the host's window is on another workspace or behind another window. A game of your own pauses then, as when the window is minimised.
- macOS: the game no longer uses a whole processor core while its window is hidden, and a game of your own pauses.
- Linux and macOS: a mod's `ReplaceHistory.txt` that lies loose in its folder is found whatever the case of its name, as on Windows.

## [0.1.1] - 2026-12-27

Fixes for 0.1.0, most of them for co-op, for Linux and for people who host a server. **0.1.0 and 0.1.1 play together.** If 0.1.0 does not update itself, download this version by hand once: it cannot update in a folder with Cyrillic, Chinese or other letters that are not those of the system's language, and its Linux package starts on very new systems only. The known issues listed under 0.1.0 still apply.

### Added

- `--max-players N` sets how many can play in a game that `--host`, `--dedicated` or `ss2-server` hosts.
- A server started with `--level last` goes on in the level and chapter its game had reached, after a restart or an update.
- `map LEVEL` typed on a server's console takes everybody to another level.
- A server's owner chooses the difficulty and the co-op rules on the command line (`--set difficulty=hard --set friendly_fire=on`) or in the server's settings file.

### Changed

- A server with nobody on it uses about a quarter of the processor time it did, and no longer fills its log.

### Fixed

- Co-op: friends who never typed a name can play together. Everybody was called "Sam", and a host turns away a second player of the same name; now each starts as "Sam" with a number.
- Co-op: a dedicated server for four players lets four in. It counted a player of its own machine, who is not there, and refused the fourth.
- Co-op: on a slow connection, or with a host whose upload is slow, a big fight no longer runs seconds behind. The host notices that a player's line is full and sends fewer updates instead of late ones.
- Co-op: with a far away friend on a bad line, the sounds, kills and messages of a busy fight no longer come more than a second late, and a host sends a far away player far less data.
- Co-op: when a player's connection drops for a moment, the host no longer sends many times the usual amount of data into it.
- Co-op: a player whose network address changes in the middle of the game (a phone that goes from Wi-Fi to mobile data, a router that hands out another port) goes on at once. Until now the game stood still for about seven seconds.
- Co-op through a tunnel (ngrok): when the connection hangs, the game connects again by itself after five seconds. Until now it waited until the player's seat was lost.
- Co-op: a forged request to join can no longer make a host or server send its whole game to somebody who never asked for it, and a player who never got in does not keep a seat taken for a minute.
- `ss2-server` is a server. The program of that name in 0.1.0 opened an empty world that nobody could join; now it hosts a co-op game without a window, as `ss2-app --dedicated` does, and takes its settings from a file if you like (`ss2-server --print-config` shows one).
- Windows: the game can update itself in a folder with Cyrillic, Chinese or other letters that are not those of the system's language.
- Windows: the screen no longer goes dark while you play with a gamepad, watch a long cutscene or wait for the other players.
- Linux: the game starts on Ubuntu 22.04 and 24.04, Debian 12 and other systems with glibc 2.35 or newer. The package of 0.1.0 started only on a system as new as Ubuntu 26.04.
- Linux: the sound no longer crackles as soon as the processor is busy, and no longer breaks up all the time where PipeWire is set to longer steps.
- Linux: when the game cannot start or stops with an error, a message window says why. Started with a double click it used to end without a word.
- Linux: on a desktop without the library `libxkbcommon-x11` the game says which package to install. Until now it only crashed.
- Linux and macOS: the game finds your Serious Sam 2 in more places by itself: Steam from Ubuntu's store, the Heroic launcher, and CrossOver on a Mac.
- Linux and macOS: Ctrl+V (on a Mac also Command+V) pastes a copied folder path or server address (on Linux with `wl-clipboard`, `xclip` or `xsel` installed). Until now it did nothing there.
- Android: the game starts in the phone's language when your copy of Serious Sam 2 has it (Options can still choose another). Until now it was always English.
- Linux, macOS and Android: the dates in the save list are in your own time zone.
- A sound or movie file in a mod that is damaged on purpose can no longer close the game.

## [0.1.0] - 2026-12-27

The first release, a **beta**: the campaign and co-op can be played, and rough edges are expected. You need your own copy of *Serious Sam 2*; no game files are included.

### Added

- **The single-player campaign**: levels, enemies, bosses, weapons, vehicles, pickups, secrets, scoring, lives and difficulty. The game saves by itself at each chapter; you can save and load at any time.
- **Co-op for 2 to 8 players**: one hosts, the others join from the list of games on the network or by address, also in the middle of a level. Passwords, a text chat, marks for the team, eight characters to choose from, and rules for lives, enemies and items.
- **A dedicated server** without a window, for a PC or a Linux machine that stays on (`ss2-app --dedicated`).
- **The original's menus**, HUD, Netricsa, loading screens and story movies, drawn from your own game files. Every menu works with the mouse, the keyboard or a gamepad alone.
- **The original's look and sound**, with quality presets for slower and faster graphics cards, wide screens, and options for colour blindness, text size and flashing.
- **Updates from inside the game**: when a new version is out, the game asks, downloads it and restarts. On a phone the browser opens the new APK. You can switch this off under Options, Network.
- **Telegram group**: the main menu leads to it, for questions and reports.
- **Mods**: the MODS page switches data mods such as Sam 2 Renovation on and off.
- **Packages** for Windows, Linux and macOS, and an experimental Android version with touch controls and gamepad support.

### Known issues

- Nobody has played the whole campaign to its end in this version yet. `1_6`, `3_3` and `5_6` have been tried least. If a chapter stops going on, load the last save, and please tell us the level and what you did.
- Co-op is young. It has mostly been tested by bots and by two players. Everybody needs the same version.
- Co-op over the internet needs a forwarded UDP port on the host's side, or a server of your own. The connection is not encrypted, so play with people you know.
- On a slow connection your position can jump a little when an enemy hits you.
- The Linux and macOS versions are built and tested automatically, but we know of nobody who has played them.
- Android has been tried on one phone only.
- Updating from inside the game is new in this version, so nobody has gone from one release to the next with it yet. If it does not work, download the new version from the release page by hand.
- On Windows a second window with text opens beside the game. It shows the log; closing it closes the game.
- Mods with program code of their own, such as InSamnity 2, do not run.
- On purpose, unlike the original: your own weapons do not destroy houses, towers and walls.

## [Before 0.1.0]

What changed in the nightly builds on the way to the first release, in detail.

### Added

- First start on Windows: if the game was not found by itself, drag its folder (or `Sam2.exe`, or any file in it) onto the window instead of typing the path; a folder one level too high or too low, or the `Sam2.exe` itself, is corrected and the screen says what it did (T10-037).
- The game looks for new versions when it starts and can update itself: it asks first, downloads in the background and offers a restart. On a phone the browser opens the new APK. Switch it off under Options, Network (T12-029).
- The main menu has TELEGRAM GROUP: it opens the project's group, for questions and reports (T10-171).
- Co-op over a bad connection: joining asks the host about once a second instead of only five times in ten seconds, so "no answer from the host" comes up less often (T08-128).
- Other languages and alphabets: a Steam library in a folder with Cyrillic, Polish or Chinese letters is found, translation files and texts saved as UTF-16, with a byte-order mark or in Windows-1252 are read, a letter the menu font lacks is drawn as its plain letter instead of a gap, the console opens on German and other keyboards where the back-quote key is a dead key, and a long name of Chinese or Korean letters joins a co-op game (T10-169).
- Co-op: the host's net graph shows which parts of a snapshot (enemies, props, items, effects and so on) take the most bytes, so a laggy game can be explained at a glance (T08-018b).
- Saves survive updates of the game: a save made by an older beta still loads, and one that a version cannot read (made by a newer or by a much older version) is refused with a plain sentence in the load list instead of crashing, and is never touched; the quick save and the automatic save also cost less time in the middle of play (T08-022c).
- Co-op for four: a host and three guests were tried in every level of the campaign, by bots and not yet by people: each guest sees what a single guest sees and joins within a moment, a guest's bad connection does not slow the others, a fifth player is told the host is full, and the host prepares what it sends once for all the guests instead of once for each (over a third less work for three guests). A home line of 5 Mbit/s upload carries four players, 10 Mbit/s the biggest waves (T08-119).
- Co-op: the host's pause menu shows, under Players, the address the others join at, so you can invite somebody at any time (T08-099).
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
- **Play with what you hold:** every menu and screen now works with a gamepad alone, the keyboard alone or the mouse alone. The bar at the bottom shows the pad's buttons as soon as you touch it and the mouse pointer goes away; X and Y make and delete profiles and find or create a match; the right mouse button goes back everywhere. New on the pad: Y looks from behind, D-pad left toggles combo weapons, D-pad right opens the chat, the right stick's click shows the scoreboard (controls you have changed stay; the new buttons join them where they are free). Pulling the pad out pauses the game, and choosing a demo in PLAY DEMOS plays it (T10-166, T10-167).
- **Phone menus:** with the touch controls on, every row and button of the menus is at least 7 mm tall and lists scroll by dragging (the title, set-up, options pages, level, profile, save and host lists, the first-start screen), so a thumb hits what it aims at; a drag never moves a slider on its way; the pause and game-over menus use two columns. On a PC nothing changes (T03-106).
- Items that enemies and friends throw are as big as in the original (the double shotgun a Simba throws you is 1.75 times its size) (T09-818).
- The Texture size option now really saves graphics memory: Medium sends a quarter and Low a sixteenth of the textures to the card, and the menu no longer keeps the last level's picture buffers. A card with little memory starts on a lower quality, and a level that does not fit sends you back to the list of levels with a sentence instead of closing the game (T04-157). `docs/QUALITY.md` says what to set on a card with 1 or 2 GB.
- The game takes 150 to 170 MB less main memory in a level (T03-110).
- A tipped vehicle rights itself twice as fast, leaning towards you while it turns (T09-817).
- Levels load faster: the models of the enemies, weapons, items and pieces a fight needs are read and prepared on several threads of your processor while the loading screen runs, not one after another. On a 4-core PC the second half of the wait is about half as long (the jungle 2.9 s to 1.2 s, the village 3.3 s to 1.5 s); the picture, the sound and the game are the same (T02-047).
- Levels, saved games, restarts and a co-op guest's levels load faster once more: the level itself (models, textures, grass and pebbles, enemies, effects) is now read on several threads of your processor too, and no file is worked through twice. On a 4-core PC the whole wait is about 40 % shorter (the jungle 3.6 s to 2.1 s, the last level 5.5 s to 3 s), a saved game no longer stops for half a second as it appears, and leaving the loading screen really stops the load (T02-048).
- Loading a saved game of the level you are in (F9, "Load Game" after a death) and "Restart Level" take about half a second instead of two or three, for a co-op host and his guests too: the level stays in memory and on the graphics card, and only the game in it begins anew. A saved game also appears without the short standstill it had (T02-049).
- Console cheats `slowmotion`, `timeslower` and `timefaster` change the speed of a single-player game (T09-817).
- **For mod authors:** `asset-export png2tex` makes a `.tex` from a PNG, `gro-tool pack` makes a mod's `.gro` and refuses what a mod may not hold, and a second example mod (`examples/mods/HelloSound`) replaces a menu sound (T13-010b).
- **For mod authors:** start the game with the environment variable `SS2_LOG=ss2_game::macros=debug` and the log tells what the scripts of a level do: each function that starts and each action, with its time, whom it was for and what came of it (T09-864).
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
- Phones: a gamepad (such as an Xbox one) now works in the menus and in play, with the same buttons as on a PC. The on-screen buttons hide
  while you use it and come back when you touch the screen, and the screen no longer goes dark while the game is open.
- Touch screens: every on-screen button and the move stick have their own colourful picture, sharp at every size, that lights up under the
  thumb. In the left-handed layout the previous and next weapon buttons no longer swap sides.
- Touch screens: drag every button and the move stick to where you like them (Options, Game options, Controls, MOVE TOUCH BUTTONS;
  RESET puts them all back). RUN is a switch now: one tap to sprint, another to stop; it sits beside FIRE, where the second fire
  button was, and that one shows up only when it does something (the sniper rifle's scope, a second gun). With "Combo weapons" on
  there is a button for them between the weapon arrows: tap it for a second weapon, choose that one with the arrows, tap it again
  to put it away (T03-105).
- The app has an icon of its own: a lit bomb, on Android's home screen and in the window's title bar on a PC.
- Dedicated server: `ss2-app --log-level LEVEL` sets how much a run logs, and `cargo build -p ss2-app --no-default-features` makes a build for a Linux server that needs no sound or gamepad libraries.

### Fixed

- Jumping on a moving lift or platform works as in the original: you fly along with it and come down where you jumped, instead of being left behind or falling through a lift that goes up fast, and whoever jumps or walks off one keeps its speed (T07-100).
- Co-op over a slow connection: whom a portal, a respawn or a late moment of the connection puts on a fast lift stands on it at once, instead of hanging over it until it stops (T07-100).
- Co-op host: at high frame rates lifts and platforms moved with every second or third frame and the view of a player riding one stood still between steps; they now move with every frame (T09-882).
- Characters no longer stop for a moment at the end of every step: every walk, run and idle held its last pose for a thirtieth of a second and then jumped to the first (up to 66 degrees on a leg, for every enemy and friend); the loop now goes on from its end to its start. At 144 frames a second, bodies that stood and turned no longer flicker between two poses, and in co-op the host's enemies move with every frame instead of every second or third (T09-881).
- Co-op with four to eight players, seen in pictures: the names over the heads of players who stand together no longer lie on each other (they move apart, a long one is cut), the chat ends above the lines of the level's scripts and no longer shows the end of a message without its beginning, "Watching ..." stands on a dark strip clear of the script lines, the death lines are not drawn under the score table, and a very wide name is cut to its column of the table (T08-120).
- Co-op, the Pyramid fight: a player who came in late was put into a fighter that stood inside another player's; now it stands 5 m aside, where there is room (it stays where it is when a wall or another craft is in the way), and craft that merely stand near each other are never moved. On a dedicated server the empty host seat no longer gets a fighter of its own that nobody rides. Names over the heads of players at nearly the same distance no longer swap places from one frame to the next (T08-121).
- Co-op: a player who comes in during the Transformer's fight, or in a chapter of the city levels (`7_1`, `7_4`) that hands out aircraft, turrets or balls by the number of players, gets one too, like the players who were there at the start (T08-126).
- Items, props and doors that the level draws only near are no longer drawn far away, as in the original, which also spares the graphics card; a hidden door still blocks you (T04-145).
- Walking through a level, fires no longer blink between bright and dim, and a house, tower or wall that a level tints no longer changes colour in one step where it changes to its simpler model (T04-158).
- Computers whose graphics card has only OpenGL (no Vulkan or DirectX 12) can play: the game stopped as soon as a level opened. Anti-aliasing there is FXAA (T04-149).
- A mod or damaged file can no longer close or freeze the game from a few places: models that break into each other, a looped sound of a few frames played fast, a throw with its speed limits the wrong way round, a shot of a billion bullets; and the touch controls no longer stop the game in a window much taller than wide (T12-025).
- The view no longer stutters on a screen that does not run at 60: at 75, 90, 100, 144, 165, 240 Hz and above, walking and running stood still for a frame now and then and jumped on the next (smooth only at exactly 60 and 120 a second); it moves evenly now at any rate, in the third person too. A click or a jump tap shorter than one frame is no longer lost, which happened on a slow computer (about 20 frames a second or fewer, a tap is some 40 ms) and for a jump above 120 frames a second; in a co-op game the use key, the grenade and the mark pressed in a frame that ran no step of the game are no longer lost either (T03-107).
- A graphics driver that refuses one thing no longer blanks the picture: a shader it will not compile, a texture too large or of a format it does not take, a post effect (bloom, FXAA, the display ramp) it cannot make is left out or drawn plain, and the rest is drawn as before; what failed is named once in the log (T04-153).
- A game left running for many hours stays right: the enemies' clock and the time played no longer drift by minutes in a level left running overnight, and the folder of crash reports keeps the newest 50 instead of every one ever written (T03-108).
- Less stutter in play: the body of a character other than Sam (third person, co-op) is read while the level loads or in the background, not in the frame it first shows (46 to 129 ms before), a quick save and a screenshot are written in the background, and a slow frame's log line now names the file the game had to read in it (T03-098).
- On a phone: the menus no longer show keys a phone does not have (Esc, Enter, INS, DEL), "back" and the other words at the bottom are buttons to press, the level list and the game settings have a "back" too, and the prompts name the button on the screen ("Press USE to use"). A cutscene is skipped by two taps anywhere. A tap while the Controls page waits for a key no longer makes a button on the screen fire as well (T03-112).
- Portals: in single player they no longer stand about without doing anything (the original has none there), and in co-op one is seen from the moment it takes you to your team (T08-125).
- Co-op: ammunition, health and weapons a guest takes disappear from his screen after the team has died or the chapter was restarted, too, and one who joins or comes back over a bad connection no longer sees coins and other items that were taken before (T08-125).
- The ground of the snow base and of four other levels has its second texture at the original's angle (T04-148).
- Co-op: on a dedicated server you no longer see a second player called "Player" who is not there, and somebody who left the game is no longer kept in the other guests' list of players (T08-127).
- Co-op: after your connection was gone for about two seconds, or your game froze for a while, enemies that died and items that were taken meanwhile no longer stay on your screen for good (T09-029b).
- Big fights run lighter: with 100 or more enemies on screen a frame takes about a sixth less time on the same PC (kicks between characters, the floor under each enemy and the models' positions no longer cost time for every enemy each frame); nothing in the game changes (T03-100).
- Faster and sharper on a laptop's built-in graphics (Intel, AMD): until you choose an anti-aliasing yourself, the game takes the cheaper FXAA there instead of the original's 4x multisampling, which made it lower the picture's resolution (T04-150).
- Faster on a laptop's built-in graphics: the game smooths the picture (FXAA) at the size it draws it at instead of after stretching it, lowers its resolution by what your graphics chip really takes, raises it again where a level is lighter, and no longer stays small for good after one slow moment (T04-151).
- The same picture for less work of your graphics card: walls, models, grass and ground are drawn with only the steps each of them needs. On a laptop's built-in graphics that is a fifth to a third less, so the game can keep a sharper picture at the same frame rate, and on a gaming card a tenth to a quarter less; nothing is left out and no setting is lowered (T04-155).
- A little more for a laptop's built-in graphics: the bloom glow no longer makes a full-screen copy of the picture, and grass and models are drawn nearest first. A picture costs such a chip 0 to 6 % less (3 % on average in eight levels), so the game settles at a slightly higher resolution; the picture is the same (T04-156).
- On a computer whose processor is the slow part, the picture no longer loses resolution in a big fight, which did not make it any faster (T04-152).
- Co-op: when a player's connection breaks without a goodbye, his character no longer keeps running or firing for the minute the host holds his seat; it stands still after half a second (T09-029b).
- Windows: the downloaded game starts on a PC without Microsoft's Visual C++ package, instead of saying that `VCRUNTIME140.dll` was not found (T12-022).
- Co-op: with a slow connection, the saw, the beam gun, auto-aimed shots and the guns of turrets and vehicles now hit the enemy you see, as bullets mostly did, and this holds up to about 400 ms of ping (T08-010b).
- Co-op: what the second player meets is what the host meets: enemies and pickups no longer turn up on his screen seconds late or not at all, the riders of mounts (the Commanders on the lizards of the approach to the city) are there, in the saddle and after they fell off it, a pickup that stays for others is there for somebody who joins later, and a mushroom breaks no further on his screen than on the host's; all players need this version (T08-116).
- Co-op: the Use key of the player who joined shows the markers of the way (beacon and objectives) on his screen too (T08-111).
- Less stutter in play: the weapons that a later chapter of a level hands out are read while the level loads, not in the frame they are first held (T08-112).
- Co-op: when the player who joined dies, his view sinks over the body as the host's does, and after a fall out of the level it stays where he fell and watches the body fall (T08-111).
- Fights no longer stutter when an enemy is blown apart for the first time or a weapon, ammunition or armour first drops: what they need is read behind the loading screen, which takes a moment longer (T03-099).
- Kleerofski's arena (`4_4`): if the last circle closes while his hand is closing a diamond, he now keeps seeing through walls for the second part of the fight, as in the original, instead of being set back to normal sight a moment later (T09-857).
- Enemies hit what they aim at: tanks, walkers with a gun that turns and other machines that shoot while they drive or turn past you no longer miss by the angle of their body (a driving tank now hits many times as often), and the giant tank of `5_2` reaches you with its arm. The harpies of `5_5` and `5_6` swoop down at you instead of passing over your head, jetpack soldiers, helicopters and floating spawners no longer tremble in the air, and an enemy killed by another enemy's shot gives you no score, as in the original (T09-868).
- Co-op: the others no longer hear and see a gun fired while a player throws a prop or fires the guns of a vehicle (T08-111).
- Co-op: a game goes on well after its first level. A player whose connection came back after the host had gone on follows him to the new level instead of staying behind in the old one, the others can move at once when the host has loaded (their keys could be dead for up to ten seconds), whoever takes the seat of a player who left is not mistaken for him, and a second co-op game does not begin with the chat of the first (T08-113).
- Co-op: joining, leaving and coming back at a bad moment. A player whose connection breaks is waited for as long as his seat is held, a minute instead of half of one, with the seconds left on his screen; one whose game crashed gets his seat back as soon as he starts it again, with his kills; whoever leaves or goes silent lets go of the vehicle or the thing he holds; "Game over" ends when somebody with lives joins; the others are no longer drawn late in the first second of a level; and a game to host that you backed out of no longer turns your next single player game into a hosted one (T08-114, T08-115).
- Co-op: the other player sees every enemy that a spawner of several kinds sends; some of them were missing from his game while they shot at him (T08-110).
- More of the levels is drawn as the original draws it: flames lick along the lava shores of Kleer's levels and the lava stadium, the windows of the night city's towers are lit, the swamp ripples, conveyor belts run, a switch that waits for you fades in and out, and the cave door of the first level, two moving bridges and a tunnel no longer wear one stretched texture (T04-154).
- Camera scenes show Sam where he stands, his weapon in his hands, as in the original: at the arrival in `5_3 Town City` and at the rocket launcher of `4_1 Wasteland`, for example. The pink wire boxes that marked gates, lifts and rocks that move, in the scenes and in play, are gone. Co-op: the names and marks of your team no longer float over a scene, where they pointed at the wrong places (T09-869).
- Minimising the window holds the level behind the pause menu instead of letting enemies shoot you unseen, and a co-op host with its window minimised no longer keeps a processor core busy (T03-101).
- Coming back to the game with Alt+Tab gives the mouse back to the game at once; a pause of many seconds (the computer slept, a program held the game) no longer counts as playing time or lets enemies and shots jump ahead (T03-101).
- If the graphics card stops working in the middle of a level (a driver reset or update), the game saves, says so in plain words and ends, and no longer ends with a crash report (T03-101).
- After a reset of the graphics driver the game waits a few seconds for the card and goes on, instead of ending at the first try (T03-102).
- A level that cannot be loaded says why over the level list (T03-102).
- The game no longer stops for a moment when you change weapons with the camera behind Sam (T03-046).
- Co-op: launch pads throw the other players the moment they step on one, without a jerk (T08-097).
- Co-op: after a respawn, a teleport or getting on a ride, the other players face the right way, and so does who joins in the middle of a level (T08-096, T08-098).
- Co-op: gates, closed arenas, launch pads and hidden scenery now change for every player when the level's scripts change them. A gate that had opened could go on stopping the other players (T08-095).
- Co-op: river currents and updraughts carry the other players smoothly, explosions shake their view, and they see the right boss bar and the bars over mini-bosses (T08-095).
- Co-op: in a busy fight, sounds, explosions and messages no longer reach the other players up to two seconds late, or not at all (T08-094).
- Co-op: every player now sees the flash an enemy appears in, bullet tracers, the sparks of the others' saw and beam, bubbles, splashes and thrown-away weapons, and no longer sees and hears the hits of their own bullets twice (T08-093).
- Co-op: the pieces of what explodes, bursts or breaks fly on with its speed for every player, not only for the host (T09-829).
- `2_2 Deserted Base`: the gate at the start is there and closed, and the Bulldroid behind it hammers on it and breaks it down once its guards are dead. Level scripts that wait for another scene to end now do so everywhere: the bridge of `4_1` ends the chapter when it has fallen, and scenes that came too early come in their turn (T09-862).
- The dropships of `1_1` and `1_4` open their doors before the troops come out, ZumZum of `2_6` no longer stays away from his healing flower for ever when something is in his way, and the phone booth of `7_6` counts as a secret (T09-863).
- Things you do in a level now answer where they did not: the trumpets that hide secrets in `2_1` and `2_2` and the shotgun of `3_1` count when you pick them up, every key of the big piano in `2_5` plays when you stand or land on it (one of them needs a jump), and the arm in `5_1` can be taken. A trigger that stands turned no longer goes off before you, or the ball you throw at the hoops of `1_1` and `1_7`, are really in it, and nothing goes off for a player who is dead (T09-867).
- The secret lift of `2_3 Branchester` goes up and down as often as you use it (it stopped for good after one trip each way), the stall of `5_6` where you throw balls at cans gives its reward in every round and not only the first, the press of `6_3` works each time, and the tank general of `7_2` comes 220 seconds after you enter his area and not at once (T09-866).
- An error of the graphics card in the middle of a game costs a picture instead of ending the game, and the log says what it was (T04-001b).
- A crash when some copies of a shiny piece of scenery were near and others too far away to be drawn (T03-046).
- Icicles and other cut-out surfaces with a soft second layer keep their soft edges in front of walls too, not only against the sky; what is outside the view costs the graphics card nothing (T03-046).
- The game does less work in every frame of play: the weapon in view and the level's scenery are no longer built anew each time, and the shadows of large enemies such as Kwongo cost less (T03-046).
- Co-op: a player the host throws out stays out; when the one message that told him was lost on the way, his game came back by itself (T10-018b).
- The picture no longer stands still the first time something happens: taking out a weapon that the level does not have itself (50 to 100 ms), the bomb, a cut-scene that shows your body, the first shot of a gun, now and then a chapter that begins or the first enemy, burst or pickup of a kind read their files in the very frame you saw them in. They are read while the level loads now, or in the background; what breaks in a large level and a chapter's own save hold the frame for less, too (T03-109).
- Smoother fights on a slow processor: a frame of the busiest fights takes a quarter to a third less of the processor's time, the game no longer stutters each time an enemy appears or dies, and after you died the next enemies that burst apart no longer hold the picture for a moment. In the last level of the campaign, where every enemy cost the processor many times what it costs elsewhere, a crowd no longer slows the game down (T03-104).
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
- Enemies get to you: those a level makes inside a tent, a hut, a closet or a rock walk out of it instead of standing in it for good, those on a balcony or a roof jump down to you, and flying ones go round what is in their way instead of hanging at it. Far fewer waves wait for an enemy that nobody can reach, most of all in Chi Fang City, the military compound (`6_1`) and the third part of the city (`7_6`), where the big spiders of the last fight now climb over the houses to the street (T09-870).
- An enemy that a blast or a launcher throws onto a roof or a ledge outside the level no longer lives there for ever while the fight waits for its death: it falls and dies, as in the original. Enemies also no longer slip through a wall when they are half in another one, no longer stand for good with their head in a roof, and a giant of Kwongo's arena that gets in under the edge of its floor comes up through it much sooner (T09-876).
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
- Android: from now on a newer version installs over the older one and keeps your saves. A test build from before has to be removed one last time (T03-103).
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
- When something breaks inside the game it goes on and says so: a damaged sound or music file costs only that sound, a sound system that crashes is started again with the music going, a damaged cutscene is skipped and the story goes on, and settings or best times that cannot be saved (full disk, folder you cannot write to) show one notice on the screen and no longer wipe the file that was there (T07-096).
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
- Co-op: on every level after the first, a guest's shots again hit a running enemy where he sees it (he had to aim ahead of it by his ping); a guest whose connection drops for a moment is no longer turned round, and sees every enemy if the host restarted the chapter meanwhile. And in a loaded game, a thing you had carried or thrown far no longer vanishes while you stand near it (T12-027).
- After loading a saved game, enemy rockets and other missiles can be shot out of the air again, and they push and pierce as they should (T09-852).
- Enemies react sooner and keep acting as in the original: they strike as soon as you step into reach instead of waiting out a slower pause, go on deciding what to do while you are out of sight, and act right after their first "spotted you" animation (T09-840).
- Hopping off lava or deadly swamp and back on no longer burns you again at once; the ticks keep their own beat (T04-144).
- Floors that drag your feet do so as in the original: lava slows you to 75 %, swamp to 70 %, deadly swamp to 35 % and some wooden floors to 60 % (T04-144).
- Menus behave as the original's: the difficulty screen starts on your stored difficulty, the main menu remembers the row you left it on, "Load Game" is always on the single player screen, "Select Mod" stands above "Extras", overwriting a save starts on "yes", going on after the last life asks first, clicking a menu button or a question's answer now always makes its sound, and the number boxes (network limits, radar offset) wrap around (T10-163).
- Enemies of one kind no longer hurt each other with their ordinary attacks, only with explosions, as in the original (T09-843).
- A heavy thing you carry hangs from where you took hold of it, not from its middle (T09-829).
- A window without the focus is held to 20 frames a second, as in the original; a co-op host is not (T09-854).
- Co-op: two players who start the last level of the seventh world (the Pyramid) together each get a hover fighter now; before, only the second player did, and the host stood on foot far from the fight with no way to join it (T08-117).
- Co-op: in the biggest fights (the waves of the last levels) an enemy could reach the second player's screen up to half a minute late on a bad connection. In the test it is now 3.5 seconds at worst, and 1.8 seconds near a player (T08-118).
- Co-op over a bad connection (a phone's, a server far away): enemies near you no longer jump a metre or more in one frame when a snapshot is late or lost. The picture runs at an even pace, a runner is no longer put back where it was 0.15 s ago, and one whose last step was lost slides to its place; for a quarter of a second after that a shot can pass up to a metre or two beside it. On a good connection nothing changes (T08-123).
- Co-op: the pause menu and Netricsa's page no longer silence the level while the game goes on (T09-853).
- Co-op: after "Restart Chapter" (or "Continue Playing" from the game-over screen) every player starts at the chapter, not only the host; a friend no longer stays where he stood in the reset level.
- The Transformer, in the air, goes for the place where the player was a few seconds ago and flies on past it, as in the original, instead of following a helicopter that keeps moving, and his touch counts only where his body touches the helicopter: before, it killed the helicopter at full health from about 8 m away (T09-877).
- The keys of the numeric pad, Caps Lock, Num Lock, Scroll Lock, Pause, the menu key and the extra key beside the left Shift of European keyboards can be bound to actions (before, the game did not see them at all), a profile of the original that uses them keeps them, and the Enter of the numeric pad works in menus, chat, the console and Netricsa like the other Enter (T10-170).
- Options: "Maximum decals" and the three connection rows of the Network page (connection type, Max BPS) are gone from the screens, because nothing in the game reads them; F12 (the screenshot key) can no longer be given to an action, where it would never have worked; a window size saved on a bigger screen no longer opens a window larger than yours; and one value in `settings.toml` or one action in `bindings.toml` that cannot be read now costs that setting only, not all your options (T10-168).
- Models change to their coarser shapes at the distances your original game uses: the `ren_fLODBias` of its `Sam2.ini` (a quarter at the highest quality, so detail stays four times as far) is now followed.
- Co-op: a player who joins is no longer put in the air beside the chapter's start when the start is at the edge of a ledge or a platform (he used to fall off at once); he stands on the start's floor (T07-097).
- The mental fighters no longer brake or back up for a goal behind them: they fly on at full speed and come round, as in the original. The dropship and the bomber, turning as hard as they can for long, slow down sooner for a point they cannot turn to.
- Enemies no longer hang in mid-air when the lift or door they stand on goes away, and a script order can no longer leave an enemy that never attacks again (T09-855).
- Enemies on a mount (the Commander on a lizard, a rider on a hover fighter) now turn to face you and shoot at you from their seat, and the upper body of the Neanderthals and of the Transformer boss turns with the model in the hits you land on them; a boss's swing ordered by a level's script reaches from where its arm is turned (T09-871).
- After "Restart Chapter" the view is no longer left zoomed when the sniper scope was up, and in co-op a friend no longer keeps the grip, keys or grenade wait of the world before.
- A game saved while Netricsa or someone else is talking says the rest of the conversation when you load it; the line and everything after it used to be lost (T09-875).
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
- A loose barrel lies on its side and rolls only across it, chairs and other things made of several parts no longer sink into the floor, and a thrown thing does not turn into a wall or the floor (T09-814).
- The loading screen no longer stops for about half a second when a level's files have been read (T02-044).
- Co-op: a death by a script, lava or a wrecked ride comes back at the chapter; a teammate who leaves as the last with a life ends the game for everyone; Restart Chapter after a load keeps the lives of those not back yet.
- Co-op: a saved game keeps every player's lives, kills, score and deaths, each gets his own back under the same name.
- Co-op: when the last living player leaves the game, the level and the players are told that nobody is left.
- Co-op: a player killed by a level's killer zone comes back at the chapter, not inside the zone; a rider who dies leaves the seat at once.
- Co-op: players a script brings to the chapter, or who come back to it after a death, stand around it instead of inside one another.
- With an enemy multiplier, a spawner with a line, V, pie or rectangle formation makes its group to fit it by the enemies' size, as the original does.
- Menus: holding Enter or Escape acts once, as in the original; a held Escape no longer pauses the game again right after resuming it.
- Menus: Back on the main menu and on a yes/no popup makes no sound, as in the original.
- Saves: a one-off effect a script had started and that was over no longer plays again after every load.
- Saves: the pieces of broken things lying about or still flying are there again after a load.
- Menus: a mouse button clicks as it goes down, as in the original, and after a click the button under the resting pointer has the focus at once.
- A character that has no behaviour of its own walks a patrol the level's script orders of it, and no longer only vehicles do.
- A boss's rock and other shots whose model is not centred on its origin are met where the model is: Kwongo's first rock no longer bursts on a turret in front of the player.
- A game saved under water is heard as under water again after it is loaded.
- A breaking object that leaves a wreck behind still hurts what stands around it when it blows up (T09-855).
- A moving platform that can also break, or that a level script watches for hits, carries the player and loose things again (T09-855).
- An enemy that a patrol route kills or removes at its end no longer strikes or shoots in that same moment (T09-855).
- After loading a game, grenades, loose things and shots meet props and doors as what they are made of again, not as a default material (T09-855).
- The blast of an exploding enemy, barrel or crate no longer counts as a shot at the targets and switches that only a direct hit should set off (T09-855).
- A level script that sent a character on a patrol no longer waits for ever when the character dies on the way.
- Enemies now ride a moving platform that can be broken, or that a script watches for hits, as the player does.
- The save list shows each save's date in your own time zone, summer time included (Windows).
- Co-op: a level that ends while the host has the pause menu, Netricsa or the save list open shows its statistics to him too, not behind the menu (T09-855).
- A loaded game keeps the view it was saved in (first or third person); after a death or a chapter restart you are back in the view chosen in the options, as in the original (T09-855).
- A chapter restart while the beam gun or the saw runs no longer leaves its beam or its sound behind (T09-855).
- With two different weapons in the hands, getting into a vehicle while the left one's beam runs no longer leaves that beam on screen (T09-855).
- A game saved in the first moment after you get out of a vehicle keeps your short protection from damage when it is loaded (T09-855).
- In large fights with the finer levels of detail (Ultra), models at the edge of the 64 nearest no longer flicker between two levels.
- Levels load a little faster, by up to about 60 ms for each weapon you carry or can find there, and a dedicated server no longer stops for as long when a player first takes one up.
- Co-op: after Restart Chapter a teammate is no longer hurt by a level killer that had caught him before the restart.
- Co-op: a chapter reached while the first player lies dead is saved too, and Restart Chapter leaves teammates their own lives and puts everyone's kills and score back to the chapter's start.
- Co-op: a driver who dies with no life left leaves the seat, so a teammate can take the vehicle.
- Co-op: an enemy that burns to death scores with the Serious Score of the player who set it alight.
- Co-op: a box carried onto a pressure plate weighs once, under the player who holds it, not once more for every teammate standing there.
- Phones: the menus keep clear of a notch or rounded corners instead of being cut at that edge.
- Touch: a tap that just misses a row of the level, profile or save list picks that row.
- The game does less work in every frame of play: the weapon in view is no longer built anew each time, and the level's scenery is sent to the graphics card faster (T03-046).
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
- The levels sound as they should: the whole last level, the arenas and most boss fights have their music (it was missing), trees rustle, and lamps, machines, windmills, fountains, force fields and lava are heard where they stand; barrels and glass burst with a sound of their own; rockets and fireballs hum as long as they fly; the shaman of the temple is heard and his words are written instead of a file's name; the spiked gate of the canyon grinds; an extra life has its sound; and in a big fight the sounds beside you are no longer cut by those far away (T06-069).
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
- Windows: when the game cannot start or stops with an error, the text window beside it no longer closes at once. It says what happened, where the log is and what to do, and waits for Enter (`SS2_NO_PAUSE=1` turns the waiting off) (T12-023).
- A missing or old graphics driver is now explained in plain words (update the driver from NVIDIA, AMD or Intel) and the log says when the picture is drawn by the processor, which makes the game far too slow (T12-023).
- The first window now fits the screen: on a 1080p laptop with 150 % scaling or on a 1366 x 768 screen it opened bigger than the screen (T12-023).
- The README in the zip says how to get past Windows's warning and where the log is, no longer calls mods "not done", and no longer says that model detail does nothing (T12-023).
