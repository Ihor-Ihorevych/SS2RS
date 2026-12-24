# Navigation: focus for mouse, keyboard, gamepad and touch

Each screen of `ss2_ui` keeps its own focus and takes the same `UiInput`s from every device: a keyboard and a gamepad give `NavInput`, a mouse and a touch screen give the pointer inputs. The separate focus graph of T10-005 (`ss2_ui::focus`) was removed by T10-005b: no screen used it, and the one rule it was needed for is a small function.

## The menu screens (`Menu`)

- **A direction** moves by the screen's geometry, as the original does (`docs/re/gui.md`, `crates/ss2-ui/src/nav.rs`): ahead of the focused item and no more than twice that far to the side, the nearest wins; with nothing ahead it wraps to the items behind (taking only those, so left and right do nothing in a column, is our choice; the original's second search was read only as starting beyond the opposite side of the screen). A slider takes left and right itself.
- **The pointer:** hovering focuses, a press on a slider's bar sets it, anything else acts on release over the item the press was on.
- **A question** takes every input while it is open, so the focus cannot leave it, and Back does not close it.
- **Where the focus starts:** the first item (Normal on the difficulty screen). The original takes the last gadget of its list, but how that list is ordered against what is on screen is not known, so this stays ours.

The list screens (saves, profiles, levels, lobby) and the options pages step through their rows in order and scroll with the focus.

## Not covered

- Text fields with an IME (T10-022).
- Screen readers: not provided by any part of this.
