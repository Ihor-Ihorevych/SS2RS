# Localization: strings, languages, overlays (T01-041)

- **Roadmap task:** T01-041
- **Author:** @lxstyo/agent · **Reviewer:** _none yet (T01-049)_
- **Confidence:** **high** for what the install contains (every `CTransString` in the menu, parameter and tool files counted; every file under `Locales/` listed); **medium** for how translations are applied (inferred from the data layout and from names in the engine modules); **open** for the translation tables themselves: **none ships in this install**, only English default texts and a handful of German files.

Prerequisites: `misc-types.md` (`.dsc`, `.srt`, `.crt`, `.nfo`), `rsc-ctl.md` (menu layouts), `mods.md` (overlays).

## Summary

User-visible text is stored in two ways:

1. **Short UI strings** are `CTransString` values inside the data (menu screens, parameters): a **key** plus the **default (English) text**. A translation system maps the key to the text of the chosen language, and falls back to the default text.
2. **Long texts** (level and model descriptions, credits, subtitles) are **separate text files** (`.dsc`, `.crt`, `.srt`) that a language folder can replace file by file.

The retail install carries **only English** (the defaults and the base-tree text files) and **a partial German overlay** (`Locales/deu/`, 135 files: descriptions and credits). There are no translation-table files, so the other retail languages (the game was published in more than English and German) are not present in this install.

## Evidence

`tools/re/l10n_verify.py` decodes the objects of all `.rsc`, `.ep`, `.ctl`, `.mdl` and `.mac` files and counts `CTransString` values; the archives were listed for `Locales/`. `Core.dll` and `Sam2Game.dll` contain the names of the string class and of translation tables (names only).

## `CTransString`

A by-value class with **two members**: `.1` the **key** (a string) and `.2` the **default text** (a string, possibly empty). Over the install:

| Where | Values | With a non-empty default text | Key style |
|---|---|---|---|
| `.rsc` (menus, HUD and global databases) | 2,125 | 1,388 | 2,083 **dotted names** `<Screen>.<gadget>.<property>` (for example a button bar label `…bbrButtonBar.Left00` with text `back`, a caption `…lblCaption.Name` with `CHAPTERS`, option labels `…opslInvertLook.Option00` with `YES`), 42 eight-digit **hex hashes** |
| `.ep` (character parameters) | 126 | 6 | all **8 hex digits** (for example `93E51DA2`, the boss name of the player puppet's misc parameters, empty) |

**Distinct keys: 2,153; 1,373 with a non-empty default text.** The dotted keys are the menu's own names; the hex keys (character names such as boss names) are **hashes of the text** or of its id and carry the default text only when the entry was filled in (6 of 126 characters). An empty default means the text is produced elsewhere (for example from the game module or the translation table).

Behavior in the original engine (names only): `Core.dll` has `TranslationTable` and `TranslationTables`; `Sam2Game.dll` has a `Translate` function and `CTransString` constructors from a plain string and a `CString`, plus a conversion to a character pointer. This points to a **lookup of the key in the active language's table, falling back to the default text**; the table files and their format are not in the install.

## Language folders (`Content/SeriousSam2/Locales/<lang>/`)

135 entries, all under **`deu`**: **132 `.dsc`**: 48 level descriptions and 84 model descriptions (enemies and so on). Of the 132, **54 translate a description that exists in the base tree** (66 there), **78 have no English counterpart file** (the enemy descriptions and two demo levels: the English texts for those are apparently stored elsewhere, for example in the translation tables) and **12 base descriptions (multiplayer levels) have no German version**; the `.nfo` of each subject stays in the base tree, **2 `.crt`** (credits) and one `copyright_xbox.txt`. The **path below the language folder repeats the full original path** (`Locales/deu/Content/SeriousSam2/Models/Vehicles/…`), which makes the language folder an **overlay**: a loader that is set to `deu` resolves a request for `Content/…/X.dsc` first in `Locales/deu/Content/…/X.dsc`, then in the base tree. This is the same replace-by-path rule as mod overlays (`mods.md`).

What is **not** localized in the install: the subtitles (`.srt`: English only, all 72 in the base tree), the voice-overs (English `.wav`), the movies, and all menu strings except through the missing translation tables.

## Subtitles and voices

`.srt` files carry English text and the English voice file per cue (`misc-types.md`, `cutscenes.md`); a localized game would need a localized `.srt` per language (the path rule above) and localized voice files (the cue's `sound` path can point to a language-specific file).

## What is not in the data

1. The **format and location of the translation tables**, and the list of languages the game supports.
2. The **language selection** (profile setting or command line) and the fallback chain.
3. **Fonts** per language: `Content/SeriousSam2/Fonts` has the default fonts (`SeriousZurich`, `SeriousVerdana`, HD variants: `fnt.md`); they have most Latin and Cyrillic letters, with gaps (`fnt.md`, "Letters of other languages"); no Asian ones were looked for.
4. Text expansion and layout rules for longer translations.

For a reimplementation: keep the **key → default text** mapping, load translation tables from a **new, documented format** (the original one is unavailable), and apply the locale-folder overlay rule to the long texts.

## Update (T10-011): how a text is looked up

Read from the engine's behaviour (medium confidence): every text in the game's code is written `"<Key>=<English text>"`. A lookup cuts the key at the first `=`, drops a leading `DTRS`, `ETRS` or `TTRS:`, and searches the loaded tables; no hit gives the text after the `=`. The tables are the `*.tbl` files of `Content/SeriousSam2/Locales/` (the files below `Locales/<locale>/` when the `str_strCurrentLocale` option of `Sam2.ini` names a locale; empty by default). A table is text with a header, an entry count and `key=text` lines in which `\n` is a line break. No `.tbl` is in the retail install. Our reader is `ss2_ui::l10n` and `ss2-app`'s `strings.rs`.

## Update (T10-085): which language, and the keys the menus use

The original asks the system for the abbreviated language name of the user's locale (`ENU`, `DEU`) and looks for a folder of `Locales/` with that name, then for one that shares its leading letters (medium confidence; how many letters is not certain). With a locale set, a file is read from `Locales/<locale>/<full path>` when it is there, else from the base tree.

Ours (`ss2-app`'s `strings.rs`, `ss2_vfs::LocalizedVfs`): the options row, else `str_strCurrentLocale`, else the system's language (exact folder name, else its first two letters); `english` asks for `enu`. The overlay is applied to `.dsc`, `.crt` and `.srt` only. The menu screens' keys that our menus use are listed in `ss2_ui`'s `menu_strings.rs`. Level, episode and character names (`.nfo` `NAME`, a tagged text) are looked up where they are shown; what is stored (saves, records) keeps the data's English name. Our own strings (`SS2RS*` keys) come with the build: `own_deu.txt` in German and, since T10-194, `own_rus.txt` in Russian; every other language reads our English. No language folder of the retail install has fonts.

## Update (T10-169): the encoding of a text, the fonts, what a language folder replaces

**From the code** (medium to high confidence; behaviour only): the original opens every text file through one reader that looks at the first bytes (`FF FE` UTF-16 low byte first, `FE FF` UTF-16 high byte first, `EF BB BF` UTF-8) and otherwise reads **ASCII**, a byte above 0x7E coming out as a control character: there is **no code page**. Its strings are Unicode (UTF-8 in a string, UTF-16 in a wide one) and its fonts are indexed by Unicode code points; the table that says which code points are printable stops at U+050F (Latin, Greek, Cyrillic and its supplement), so a pack for a language beyond that (Chinese, Korean, Japanese) cannot be shown by the original at all. A line ends at CR, LF or either pair. A translation table is read with the same reader; its first number is the count of entries (a table without one is dropped with a warning), a line holds `key=text` with `\n` for a line break, and a line without `=` gives nothing. The folder `Locales/<locale>/` is searched for `*.tbl` below the locale folder (and only in the `Locales/` folder itself when no locale is set). Opening **any** file (not only texts) takes `Locales/<locale>/<full path>` first when it exists: fonts, pictures, sounds and films too. Separate from that the engine knows a naming rule `name_<abbreviated language>.ext` for a file next to its other-language variants (for example `Fonts/fontchars_enu.txt`, the list of letters a font is made of: Latin, Polish, Czech and Cyrillic letters; only `enu` ships).

**Measured on the install** (`crates/ss2-vfs/tests/languages.rs`, `SS2_LANG_SCAN=1`): of 415 text files 151 are UTF-8 with the mark, 258 UTF-8 without, none UTF-16; **six are in an 8-bit code page with no mark** (the four German `.dsc` of a weapon, a machine and an enemy, `GroovyGregory.nfo`, `credits.txt`), in which the original shows its accents as nothing. Ours reads such a file as Windows-1252 (`ss2_core::text::decode_text`), which gives their umlauts. The German files use only `Ä Ö Ü ß ä ö ü è` and one `’` beyond ASCII; the credits use `ć č Š š Ž`, all in the fonts.

**Ours:** one reader of all texts of the install and of the player's own files (`ss2_core::text`: tables, `.dsc`, `.nfo`, `.crt`, `.srt`, `Sam2.ini`, the settings, bindings and options files): the three marks, else UTF-8, else Windows-1252 (**stand-in**: no other code page is guessed except Windows-1251 where a file's place says Cyrillic, T10-197; a pack for Polish should carry a mark). The language folder replaces the fonts too (`ss2_vfs::LocalizedVfs`), and since T10-197 the sounds and films, not the other kinds of file (**stand-in**: a level or a model must not change with the language). A letter a bitmap font lacks is drawn as the plain letter it stands for and, with none, as `?` (**stand-in**: the original leaves a blank; `ss2_ui::hud::fold`). Our own strings come in German and (T10-194) Russian.

## Update (T10-194): our own strings in Russian

Public issue 2266: a player of a Russian edition saw all of our own texts (`SS2RS*` keys: the first-run wizard, our menu words, the options rows and hints, the co-op messages, the save and mod lists) in English, since the build had one translation only. `crates/ss2-ui/src/own_rus.txt` has a Russian line for every key of `own_deu.txt`, written from the English texts of the code. `ss2_ui::l10n::own_table` gives it for a locale that begins with `ru`; `ss2-app`'s `strings.rs` offers `rus` beside `deu` in the language row even when the install has no such folder, and a system language of `RUS` (Windows), `ru` (POSIX) or `ru-RU` (an Android tag, cut to `ru` by `ss2_platform::locale`) ends at `rus` when nothing was chosen. **Stand-in:** no native speaker has read the lines; terms were chosen once for the whole file (хост, профиль, сохранение, настройки, уровень, кооператив).

**Letters.** The lines use only ASCII and `А`-`я`, and never `Ё`, `ё` or `Ъ` or a typographic dash, dot or quote, because `seriouszurich_hd` lacks `Ё ё` and the menu and HD Verdana lack `Ё Ъ` (`fnt.md`); a test of `l10n.rs` keeps it so. Every font the build draws with from the install (`seriouszurich_hd`, `seriousverdana_hd`, `seriousverdana_menu`) has the rest of the Cyrillic letters, so no screen falls back to English for lack of letters; the screens drawn without the install's fonts (the first-run wizard, the import screens, the loading screen before data) use the embedded Inter, which has Cyrillic too.

**What stays English** with a Russian own table: everything that is the original's, because the install carries no Russian: the texts of its menu screens and HUD (2,153 distinct keys in the data, 1,373 with an English default text; our menus use about 140 of them by key), the level, episode and character names, the Netricsa and model descriptions (`.dsc`, only a German overlay ships), the subtitles (`.srt`) and the credits. A Russian edition would carry `.tbl` tables in `Content/SeriousSam2/Locales/rus/` (or `Locales/` itself) and `.dsc`, `.srt`, `.crt` files and fonts below `Locales/rus/` with the full original path; the engine reads them without a change (`strings.rs`, `ss2_vfs::LocalizedVfs`), and a table of the install wins over our line for the same key.

## Update (T10-195): one language on a screen

With Russian (or German) chosen a screen was still half English: the labels that belong to the original's own keys (option rows and words, "On" and "Off", the button bar, the headings, the main menu rows, the HUD and pickup messages) have no table in a retail install, and the phone's import and copy screens had about 30 English sentences with no key at all. Three changes:

1. **The original's keys, in our own tables.** `crates/ss2-ui/src/orig_deu.txt` and `orig_rus.txt` hold a German and a Russian line (286 each) under the original's key (`MainMenu.lnkSinglePlayer.Name`, `VideoOptions.opslQuality.Name`, `HealthItem.Name`, `GameNotification.PlayerLeft`, ...), written from the English default texts in our own words and with the terms of `own_rus.txt`; `ss2_ui::l10n::own_table` reads them after `own_*.txt`. They cover the menu labels of `menu_strings.rs` (all 143 original keys it lists), the option pages, rows, words and the hub's buttons, the statistics and difficulty names, the pickup, prompt, loading, score and Netricsa labels the code looks up, and the eight co-op notices. **The install's own table still wins:** `strings.rs` `load` extends ours with the install's, so a Russian pack that has a key replaces our line and keys it lacks stay ours (a test of `strings.rs` keeps it). The 16 weapon names, the enemies, the characters and the levels stay as the original writes them; so do the Netricsa articles (`.dsc`).
2. **The import screens, with keys of ours.** Every sentence and button of `import_screen.rs`, `import_flow.rs`, the wizard's reasons and the `ss2-import` error texts has a key `SS2RSImport.*` (`ss2_ui::import_texts`: 99 templates, with `{holes}` for names, counts and sizes) in both tables, found by `own_text` the way the `SS2RSMsg.*` sentences are: a screen says each text where it draws it, a name or a reason of the system stays inside the sentence. The screens' behaviour is the same; only what they draw goes through `StringTable`.
3. **The language row** shows each language in its own name: Deutsch, Русский, English (`labels::language_name`); a folder with no name known keeps its folder name, and the stored value is still the folder name, so an options file written before still reads.

**Letters** are as in T10-194 (no `Ё ё Ъ`, no typographic dash or quote; the German `„ “` of one old line became plain quotes because the fonts lack `„`); the data-gated font test now reads `orig_rus.txt` and the German tables as well. **A census** (`ss2-ui` `census_tests.rs`) scans the non-test source of `ss2-ui`, `ss2-app` and `ss2-game` for every `"[ETRS]Key.Path=English"` text and requires a line in both languages with the same holes (`%1`, `%2`, `{key}`), so a lookup added without its translation fails a test; the options test covers rows, words, pages and buttons, the import tests every `ImportError` message and hint, the reasons for leaving a file behind and the literals of `import_flow.rs`, and that a German or Russian button label is not wider than its button.

**Still English** with Russian chosen: level, episode and character names and the weapon names; the Netricsa and model descriptions (`.dsc`); subtitles and credits; the profile names and the names a player typed; the text the system gives in an error (`{reason}`: a file system's own words); the `?` in place of the degree sign of the field of view (the fonts lack it, as in English). **Stand-in:** no native speaker has read the lines.

## Update (T10-197): the files of an edition that lie beside the archives

Public issue 2266: a player with a Russian edition got English. That edition keeps, in the install folder beside the `.gro` archives, loose files and folders: `Content/SeriousSam2/` with `Locales` (10 entries), `Models` (1), `Movies` (74), `Sounds` (7) and one more folder (7), and in the install folder itself `DedicatedServer_RUS.html`, `ReadMe_RUS.html` and `DMMapList.txt` (from the player's screenshots; **the names inside those folders were not seen**). Until now the engine mounted only the `.gro` files, so none of it was read.

**How the original takes a file** (from the code of `CStream::OpenFile_t`; behaviour only; **medium to high**): a file opened for reading is first looked for under the locale folder, `<str_strLocaleDir><str_strCurrentLocale>/<path>`, when a locale is set, and that file is taken when it exists (on disk or in an archive; any kind of file, not only texts). Then the path (so the locale's, when there was one) is looked for in the archives and on disk, and **with `fil_bPreferZips` at 0 the disk is tried first and the archive only when the disk file cannot be opened; with it set the order is the other way round**. So **a loose file wins over an archive's, always, for every kind of file**, unless that variable is set (the same variable orders the size and time of a file). The variable's start value is not visible in the code (it is a plain global the console can set); 0 is what an unset one is, and the original's own loose `Sam2.ini`, `user.cfg` and `Content/<Mod>/` files are read this way, so **medium to high** that this is the default. Our own `Sam2.ini` reading (`strings.rs`, `level_session.rs`) and the developer mode's loose `Content` (T02-011b) follow the same rule already.

**What a language folder takes in ours.** The original takes *any* file from `Locales/<locale>/` (the doc above and `CStream::OpenFile_t`: voices and films included). `LocalizedVfs` took `.dsc`, `.crt`, `.srt` and the fonts only; **since T10-197 it also takes sounds and films** (`.wav .ogg .ogv`: the localized speech is played when its language is chosen) and still not models, levels, scripts, textures outside the fonts or databases (**stand-in**: a level must not change with the language; the original would take them).

**What ours reads loose** (`ss2_vfs::is_language_file`, the one allow-list, with the reason in its documentation; the import copies exactly these files): everything below `Content/SeriousSam2/Locales/` (programs and archives excepted), everything below `Fonts/`, the texts `.tbl .dsc .srt .crt` at their ordinary paths, `.nfo` outside `Levels/` and `Demos/` (a level's `.nfo` says which maps are for co-op), and the sounds and films `.wav .ogg .ogv`. Not read in normal play: `.wld .mdl .ep .rsc .mac .ans .tex` (outside fonts), `.ini .cfg`, `DMMapList.txt`, the `.html` files, anything outside `Content/SeriousSam2/`. **Stand-in**: the original reads all of them loose; ours does not, so that a half-edited file cannot break a level and two players of one game see one game. A loose file that cannot be read, is empty, changed after the start, or a sound that is not RIFF or Ogg is logged once and the archive's file is read instead (`LayeredVfs::mount_soft`). The files are looked for once, when the install is mounted (depth 12, 50,000 entries, 20,000 files), the folders matched ignoring case (Android and Linux tell cases apart; the game's paths do not); an install with none of them gets no layer. **Not verified: what the edition really puts in each folder** (names, kinds, whether a file there is one this list takes); the `Models` folder, if it holds a model, is not read.

**The language.** `ss2_vfs::locale_folders` lists `Locales/rus` once it is loose; the player's choice, then the install's own `str_strCurrentLocale`, then the system's language pick it, as before. `Sam2.ini` (where the original writes `str_strCurrentLocale` at a normal shutdown, `console-config.md`) lies loose at `Content/SeriousSam2/Sam2.ini` and was read already, but by its exact spelling; it is found ignoring case now. A Russian edition on a phone that is not set to Russian, with no `Sam2.ini` copied (the import does not copy it), reads English until the player chooses Russian in the options.

**Code pages.** The original reads a text with no mark as ASCII (above), which is no use for a Russian file, so an edition that shows its letters in the original most likely carries UTF-16 or UTF-8 with a mark (**not verified**: nobody here has the edition). Our reader (`ss2_core::text`) takes a file with no mark and no valid UTF-8 as Windows-1252 and, since T10-197, as **Windows-1251** (a small table in our own code: `EightBitPage`) when the file lies below `Locales/<rus, ukr, bel or bul>/`, or its name ends in `_rus` (or the code of the others), or its place says nothing and the edition's only language folders are those; the table loader (`strings.rs`) also reads with the language chosen. The loose layer hands such a file on as UTF-8 so that every reader sees it right. **Stand-in**: Central European code pages (Polish, Czech, Hungarian) are not done; their files should carry a mark. Which of these the Russian edition's files are is **not known**.

**Fonts.** The fonts the engine draws with (`seriouszurich_hd`, `seriousverdana_hd`, `seriousverdana_menu`) have the Cyrillic letters but `Ё ё` (Zurich) and `Ъ Ё` (Verdana); a letter a font lacks is drawn as the plain one (`ss2_ui::hud::fold`: `Ё` as `Е`, `Ъ` as `Ь`). The non-HD `seriouszurich` has none and is not drawn with. A font pack in a language folder or loose in `Fonts/` is read.

**Sound lengths and co-op.** A script's `PlayOnce` and `PlayOnceWait` take their time from the **length of the sound file** read at the level's start (`resolve_sound_lengths`); the length is read through the same file system, so it is the language's or loose file's own, as the original's is. In co-op the host's scripts decide that timing and a guest runs no scripts (`inject_static_sound`): it plays what the host tells it, with its own language's voice, so a guest whose voice is longer or shorter hears it cut or ended early, and nothing in the game state diverges. What co-op compares is the hash of the mods' archives (`ActiveMod::content`, `mod_hash`) and the protocol; the loose layer is in neither, so a Russian edition and an English one count as the same game (a test keeps it).

## Reader invariants

1. `CTransString`: two strings; an empty default text is valid.
2. A language folder mirrors the full path of the files it replaces; resolve through the overlay rule (`vfs`: replace by path, case-insensitive).
3. Text files may start with a UTF-8 byte-order mark (`misc-types.md`).

## Open questions

The "What is not in the data" list; where the English texts of the 78 descriptions without a base file are stored, and how the key hashes are computed.

## Test vectors

`tools/re/l10n_verify.py` prints: `.rsc` 2,125 values (1,388 non-empty), `.ep` 126 (6 non-empty), 2,153 distinct keys (1,373 non-empty); `.rsc` keys 2,083 dotted and 42 hex; Locales: `deu` 135 entries (132 `.dsc`, 2 `.crt`, 1 `.txt`).
