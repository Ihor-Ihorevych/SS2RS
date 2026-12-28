# Gamepads

`ss2_platform::gamepad` (T03-003) turns what `gilrs` reports into the `InputEvent`s of the platform contract (`ss2-platform-api`, RFC 0003),
in the **standard layout**, with **dead zones**. The window loop (`ss2_platform::window::run`) polls it once per loop iteration, so an app on that
loop receives `GamepadConnected`, `GamepadDisconnected`, `GamepadButton` and `GamepadAxis` events with no further work.

## What the contract promises, and what the module does

| Promise | How |
|---|---|
| Buttons are the **standard layout** (`South` is `A` on Xbox, `Cross` on PlayStation) | `button_from_gilrs`: the face buttons, bumpers, sticks, D-pad, Start, Select and Guide; the analog trigger "buttons", `C`, `Z` and unknown buttons have no place and map to nothing |
| Sticks run -1 to 1, **up and right positive**; triggers 0 to 1 | `gilrs` already reports up as positive; triggers come from the analog value of `LeftTrigger2` and `RightTrigger2` (or from the `Z` axes on pads that report them so) |
| Values are **dead-zone filtered** | a dead zone on each axis of a stick, as the original has it (the options' "Controller dead zone", 5000 to 25000 of 32767, 15000 at its default of 50 %, as the original's slider; it holds at once, in menus and in play): inside it the axis reads exactly 0, outside it the value is stretched in a straight line so that the edge reads 0 and full deflection reads 1; triggers have their own (default 0.05) |
| A pad that disconnects **releases** everything | the translator sends a release for every held button and a zero for every non-zero axis, then `GamepadDisconnected` |

Also: a **pad that was not announced** is announced before its first input; a connect for a pad that is already known says nothing; a button
that is already pressed (or a release of one that is not held) says nothing; an axis change under 0.005 is not reported, but **a return to exactly 0
always is** (a stick settling at 0.004 must not stay 0.004 forever); a D-pad that a pad reports as a **hat axis** becomes D-pad buttons;
NaN and infinite values are ignored; a silly configured dead zone is limited to 0.95 rather than dividing by zero.

## The pieces

- `GamepadTranslator`: pure. `translate(pad, PadEvent) -> Vec<InputEvent>`. `PadEvent` is what `gilrs` said, reduced to values that can be built
  without a real pad, which is what makes everything above testable.
- `GamepadSource`: the shell around a real `gilrs` instance: `poll(&mut Vec<InputEvent>)`, `name(pad)` and `rumble(pad, strong, weak, duration)`.
- **The mapping database:** `gilrs` carries the SDL game controller database (hundreds of pads). Extra mappings in the SDL `gamecontrollerdb` format
  can be passed to `GamepadSource::new`, and the window loop passes the standard **`SDL_GAMECONTROLLERCONFIG`** environment variable.
- **Rumble:** `rumble` plays a strong and a weak motor effect and keeps it until the next one; it returns `false` for a pad that is not there or
  cannot rumble. Nothing calls it yet: the source lives in the window loop and a `PlatformApp` cannot reach it.

## Android (T03-111)

`gilrs` has no Android half, and `winit` passes a pad's sticks and triggers on to nobody (its buttons it reports as keys without a
name). Android puts all input of an app into **one queue**: a pad's buttons are key events (`KEYCODE_BUTTON_*`), its sticks, triggers and
D-pad one motion event that carries every axis.

- `gamepad::android_pads` (pure, tested on every platform) turns both into the same `PadEvent`s, so the layout, the dead zones and the
  releases are the ones above. Sticks: `X`/`Y` and `Z`/`RZ` (Android's down is positive, it is turned round); triggers: `LTRIGGER`/`RTRIGGER` or
  `BRAKE`/`GAS`, whichever the pad uses; the D-pad: `HAT_X`/`HAT_Y` or the four D-pad keys. A pad without analog triggers fires with the keys
  `L2`/`R2`; one with them has those keys ignored, or a light touch would be a whole pull. Back and Menu from a pad are Select and Start.
- `gamepad::android_queue` reads the queue in the window loop's `new_events`, just before `winit` empties it, and **only while the system lists a
  gamepad** (`SystemUi::pads`, asked once a second through `InputDevice`; or once a pad's button came through `winit`). Fingers and an attached
  keyboard wait in the same queue, so then they are passed on from here too. Without a pad nothing is different from before.
- One motion event tells everything that moved since the last frame. All of it is read, so a tap of the cross or a trigger that was shorter
  than a frame counts too (T03-128).
- A pad that is no longer listed (switched off, out of reach, battery) lets go of everything and pauses the game, as on a PC. Input that was
  thrown away during a long load (`system_ui::answer_input`) lets go of everything too: the end of a press may have been in it.
- **The touch controls** are not shown while the pad is used. The first finger that lands brings them back and does nothing else; one that
  has been on the screen all along does not.
- Pads that Android has no layout for (some cheap copies report the right stick as `RX`/`RY`) are not worked out by us: their right stick
  stays still.
- `adb logcat -s SS2RS` has a line with the name, the sources and the kind of triggers of every pad that was found.

## How it was tested

Seventeen tests: the whole button map, the dead zone maths (inside, edge, half way, full, a diagonal, a corner, signs; a **circle, not a square**),
the trigger dead zone, announcing pads, change-only buttons, stick pairs (an axis re-reported when the other moves), independent sticks, noise
and the forced return to zero (including the stuck-near-zero case), triggers from button values, hats, disconnects, two pads not sharing state, bad
values and silly dead zones, and the real source built and polled with no pad attached (it started on the author's Windows machine and reported no
events). **Eleven deliberate breakages each fail a test** (the dead zone not stretched; a square dead zone; the direction not kept; no trigger dead
zone; the hat's up inverted; a disconnect that does not release buttons; no forced zero; no noise filter; pads not announced; Guide mapped wrong; the dead zone
not limited). **Three survived at first** (the square dead zone, the dead zone limit and the forced zero) because my tests used points where both versions agree; I added the missing
points and re-ran them to see them fail.

## What was **not** tested

- **No real pad was used.** Nothing here has seen an actual Xbox, PlayStation or Switch controller; the mapping of each is `gilrs`'s database and
  whatever it does with the pad. Rumble has never run.
- **The `gilrs` events that carry a code** (button presses and axis changes) cannot be built outside `gilrs` (`Code` is private), so the function that reduces them to
  a `PadEvent` is tested only for the events that can be built; its other arms are plain field copies checked by the compiler.
- **Triggers reported as `Z` axes** are treated as 0 to 1 (negative reads 0); a pad that reports them as -1 to 1 with -1 at rest would read as a
  half-pressed trigger. I do not know of one that `gilrs` maps this way.
- Linux and macOS (only Windows ran it). On **Android** the emulator has tried it since T03-128 (`scripts/gamepad_in_an_emulator.sh`): a made-up
  Xbox pad, as one that is connected by Bluetooth describes itself, drives our first page. No real pad, nothing in a level.

## What the app does with a pad

- **The pad is one of three devices.** The app remembers which one was used last (`ss2_app::app::device`): the button bar, the hints and the
  prompts of a level name its buttons and change with the first press on another. The mouse pointer is hidden while a pad is used. A mouse has to
  be moved 8 pixels, clicked or scrolled to take over, so one that is nudged neither comes back nor moves the focus.
- **Pulled out in play:** when the pad in the player's hands goes (a cable, a battery), everything it held is let go and the pause menu opens; a
  pad put in later, the same or another, goes on. A pad that goes while the keyboard is used, or a second one on the table, changes nothing.
- **The screen stays on** (Windows, T03-113): the system does not count a pad as somebody being there, so each input of a pad starts its count again
  (`ss2_platform::awake`). A pad left on the table lets the screen go dark as usual.
- **Two pads** both play the one player: the last word on a stick or a trigger counts.
- **The sticks** move and look in proportion to how far they are pushed; a full push of the right stick turns as fast as a held look key, 10 radians
  a second times the options' sensitivity, and "Invert look" holds for it too. Forward has to be pushed past 0.7 to sprint. A stick held through a
  pause goes on after it.
- **The triggers** are pressed at half their way and released at 0.3, and can be bound like buttons.
- **Aim help:** the original helps no pad in particular. It has the "Auto aim" option, on by default, which bends the shots of every device towards an
  enemy near the crosshair and never turns the view; it is ported (`ss2_game::auto_aim`, T09-236) and works the same with a pad.
- **Standard buttons:** `docs/PLAYING.md` has the table. Start always opens and closes the pause menu and cannot be bound.
- **What needs a binding of the player's own** on a pad: the weapon slots, the last weapon, choosing the left hand's weapon, quick save and quick
  load (the pause menu saves and loads), flying. The keyboard-only parts are the developer console and the cheats page it opens.

## Not covered

- **Stick curves and aim assist** (T03-025), **gyro**, **rumble in play** (the original has five patterns and plays none of them: no level places a
  `CStaticVibrationEntity`, the only thing that would) and **per-pad bindings**.
- Several pads as several players (the events carry a `GamepadId`; the game has one local player).
