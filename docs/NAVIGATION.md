# Navigation: focus for mouse, keyboard, gamepad and touch

Each screen of `ss2_ui` keeps its own focus and takes the same `UiInput`s from every device: a keyboard and a gamepad give `NavInput`, a mouse and a touch screen give the pointer inputs. The separate focus graph of T10-005 (`ss2_ui::focus`) was removed by T10-005b: no screen used it, and the one rule it was needed for is a small function.

## The menu screens (`Menu`)

- **A direction** moves by the screen's geometry, as the original does (`docs/re/gui.md`, `crates/ss2-ui/src/nav.rs`): ahead of the focused item and no more than twice that far to the side, the nearest wins; with nothing ahead it wraps to the items behind (taking only those, so left and right do nothing in a column, is our choice; the original's second search was read only as starting beyond the opposite side of the screen). A slider takes left and right itself.
- **The pointer:** hovering focuses, a press on a slider's bar sets it, anything else acts on release over the item the press was on.
- **A question** takes every input while it is open, so the focus cannot leave it, and Back does not close it.
- **Where the focus starts:** the first item (Normal on the difficulty screen). The original takes the last gadget of its list, but how that list is ordered against what is on screen is not known, so this stays ours.

The list screens (saves, profiles, levels, lobby) and the options pages step through their rows in order and scroll with the focus.

## With one device alone (T10-166)

Every screen is reached, used and left with a pad alone, with the keyboard alone and with the mouse alone. The walk is a test
(`crates/ss2-app/src/input_walk_tests.rs`): three players, each sending only the events of his device, go through the same screens and back. A new
screen goes into that walk.

| | Pad | Keyboard | Mouse |
|---|---|---|---|
| Move the focus, held: again and again | D-pad or left stick | arrows or WASD | point |
| Choose | A | Enter or Space | left button |
| Go back, in every screen | B or Start | Esc or Backspace | right button, the Back side button, or "back" in the button bar |
| Leave a level that loads (B and the right button are those of play there, pressed by a player who is still at it) | Start | Esc | the Back side button |
| Leave the co-op game while its statistics wait for the host | B or Start | Esc | "leave the game" in the button bar, the Back side button |
| Change a value | left and right | left and right | the arrows or the bar of the row |
| Scroll a list | the focus takes it along; left and right a page in the level list | the same | wheel |
| The other actions of a screen, shown in its button bar: new and delete (profiles), specify IP and create match (games), the set-up (difficulty) | X, Y | Ins, Del, F2, F1 | click them in the bar; "delete" then asks for the profile to click |
| Take a binding away (options) | X on its row | Del while the row waits | the page's Defaults |
| A yes or no question | left and right, A | left and right, Enter | click |
| Write a name | the keyboard on the screen: A types, X deletes, Y is Shift, Start is done, B drops it | type, Enter | the name on offer, OK |
| A level that is ready and waits | any button | any key | any button |
| Pause | Start | Esc | the Back side button, where it is not bound |
| Skip a cutscene, come back to life | a trigger | the fire key (Right Ctrl) | fire |
| Skip a movie | A, B, Start, Back or a trigger | Enter, Space or Esc | left or right button |
| Netricsa | Back opens and closes it, B closes; X turns the left box; up and down scroll the objectives, left and right the description | Tab, Esc; E; arrows, Page Up and Page Down | left button turns the box, the wheel scrolls what is shown, right button closes; opening it needs a binding |
| Statistics, credits | A or B | Enter or Esc | left or right button |
| Chat (co-op) | D-pad right, then the keyboard on the screen; the sticks, triggers and shoulder buttons go on playing | T, Enter, Esc | needs a keyboard |
| Watch another player after death (co-op) | left trigger the next, A the one before | the secondary fire key, Space | right button; the one before needs a binding |
| A demo | A pauses, LB and RB set the speed, D-pad left and right scrub, Y frees the camera, B leaves | Space, `[` `]`, arrows, F, Esc | the bar scrubs, right button leaves |

The mouse alone walks nowhere before "Move forward" is bound to one of its buttons; no default does that.

**Which device it is** the app follows itself (`ss2_app::app::device`): see [Gamepads](GAMEPADS.md). `MenuSkin::set_pad` turns the pictures and the
words of the button bar and the hints.

**No press falls through.** A direction held in play is not the next menu's, a stick pushed when a menu opens has to come back to the middle once, a
press that skips a movie or goes back to the level does nothing in what follows, and a held Esc acts once.

## Not covered

- Text fields with an IME (T10-022).
- Screen readers: not provided by any part of this.
