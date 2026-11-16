# 2.7.0 Wave 3: offers that survive fast typing

Date: 2026-11-14. Status: approved by the user on 2026-11-15 (they answered
"OK ทั้งหมดนั่นแหละ" to a plan that named Wave 3 and the offer system; I read
that as approval of this design, with 6.5 added the same day). Replaces section 7 of
`2026-11-11-righttype-nextgen-wow-innovations-design.md`.

## 1. Intent

RightType should understand what the typist wants well enough that typing
without it feels like the problem. Wave 3 closes 2.7.0 with three features
that build on code already in the repo. None of them answers a reported bug;
they are there to raise the product towards that goal.

One finding from the design conversation shapes all three: **a fast typist
does not see a hint that pops up.** An offer that can only be taken while it
is on screen does not exist for that person. So every offer in this wave
either can be taken after the fact or costs nothing when ignored.

## 2. Scope

In 2.7.0 Wave 3:

1. **Names typed on the Thai keyboard, anywhere** (was "Developer Smart
   Identifier").
2. **Fix the field, then give back single words** (was "Text Time-Machine").
3. **Completions**: the rest of a long word, and the rest of a line the
   typist writes again and again (was "Ghost-Text Copilot").

Moved to 2.8, decided by the user on 2026-11-14:

- **Any installed language** (Arabic, Hebrew and others; Japanese and Chinese
  as a separate experiment). The engine is tied to the Thai/English pair
  (`policy.rs` and `hook.rs` name Thai directly in several hundred places), so
  this is a rework of the core and starts from a released, measured 2.7.0.
- **The language model ("Tiny-NPU Semantic Engine")**. Its job is to tell
  which language is meant; it earns its place with more than two languages.
  Next-word prediction from meaning waits for it too.

Dropped from 2.7.0 (my call; the user said it need not be done if hard):

- **Local Mesh P2P Sync.** Learned words already sync through a folder the
  user picks (`learn.rs`), and it would be RightType's first network code.
  The related idea, the phone as a pen for the PC, is noted in
  `docs/IDEAS.md`.

## 3. Goals, non-goals, anti-goals

Goals

- A name such as `user_profile_id` typed on the Thai keyboard in a chat box,
  a search field or a terminal comes out as English, with its capitals and
  separators as typed.
- After "Fix this field", one wrong fix can be given back without undoing the
  others.
- A long word or a line typed many times before can be finished with Tab.
- An offer the typist did not see can still be taken, or is harmless.

Non-goals

- No change to what RightType does inside code editors (`code.rs`).
- No next-word prediction, no model, no network.
- No new look for hints. They use the existing `overlay` offer style; the
  visual redesign comes after Wave 3 and will restyle them once.
- Remembered lines are not synced between PCs in 2.7.0.

Anti-goals (a failure even if it works)

- Thai prose changed into English because it happened to have the shape of a
  name.
- Tab completing a word when the typist meant to move to the next field.
- Text the typist wrote kept on disk without them having turned that on, or
  kept from a password field, terminal or wallet at all.
- The keyboard hook getting slower in a way the end-of-2.7.0 timing run shows.

## 4. What exists today (checked in the code on 2026-11-14)

| Piece | Where | What it does |
|---|---|---|
| Name shape | `code::is_name`, `looks_like_identifier`, `thai_keys_look_like_code` | Recognises `snake_case`, `camelCase`, `CONSTANT`, dotted names. Used only when the app is a code editor. |
| Hint for a word | `hook.rs` `SuggestionRecord`, `SUGGEST_TAB_WINDOW` = 4 s | Tab takes the corrected word, in the same window and field, within 4 s. |
| Accept hotkey | `hotkeys::Action::Accept` | Takes a suggestion. |
| Text before the caret | `ghost::Tail`, 48 characters, in memory, zeroized | Follows typing, backspaces and RightType's own edits. |
| Fix this field | `manual::fix_field` → `apply_review` | Already fixes every word at once, each word found by its text and typed over on its own (`focus::select_in_field`, `TextBox::replace_range`). Ctrl+Z in the app undoes all of it. |
| Pick words | `repair::Repaired::with_only`, `places_in`, `starts_in` | Which changes to keep. |
| Where a word is on screen | `focus.rs` `boxes_before_caret` (UI Automation `GetBoundingRectangles`) | Rectangles of spans before the caret, when the app shares them. |
| Thai completion | `hook.rs` `offer_completion`, `COMPLETION_OPEN` = 5 s, `Dictionary::sure_completion` | Opt-in. A Thai word of 3+ letters with exactly one way on shows `→ word · Tab`. |
| Symbol offers | `ghost.rs` | `->` offers →, Tab takes it. |
| Snippets | `snippets.rs` | A trigger the user defined expands to text. |
| Learned words | `learn.rs` | Opt-in, after 3 sightings, in memory until then, guarded against secrets. |
| Sounds | `audio.rs` `FeedbackSound` | Correction, LanguageSwitch, SecretQuarantine. |

So the spec's "in-place diff overlay" and "ghost copilot" modules are mostly
not needed: the work is to extend these paths.

## 5. Approaches

**A. One offer system.** Replace `SuggestionRecord`, `Completion` and
`GhostOffer` with one offer type, one renderer and one accept path; the three
features become providers. Cleanest end state. It rewrites working code in a
4,000-line hook file just before the 2.8 core rework rewrites the same code
again.

**B. Three new modules as the old spec named them** (`ghost_copilot.rs`,
`identifier_shield.rs`, a DirectComposition diff overlay). Duplicates what
section 4 lists and adds a second overlay stack.

**C. Extend the existing paths, add only what is missing.** Names go through
the existing suggestion path, completions through the existing completion
path, field review through `manual.rs`. New code is limited to: the rule for
names outside editors, held offers, giving back one word, and remembered
lines.

**Picked: C** (my call; the user left the how to me). It is the least code,
keeps the tested paths, and leaves unifying them to 2.8, which has to open
that code anyway.

## 6. Design

### 6.1 Names typed on the Thai keyboard, anywhere

Applies when the app is **not** a code editor (`code::is_code_editor` false),
the layout is Thai, the mode is Auto or Suggest, a word has just ended, and
none of the existing guards (password field, secret-shaped token, app or
field switched off) is active. Code editors keep `code::verdict` unchanged.

Let `english = layout::th_to_en(word)` (computed on the stack; no allocation).
Split `english` into letter parts at every character that is not a letter and
at each lower-to-upper case step.

The word is a **name candidate** when all hold:

1. `english` is made of letters, digits, `_`, `-` and `.` only (3 to 48 keys),
   starts with a letter or `_`, has `-` and `.` only between a letter or digit
   and a letter, and has a clear shape: a `_` or `-` between parts, a
   lower-to-upper step, or a `.` between two parts. A name marked only by a
   capital needs 6 keys or more.
2. There are at least two letter parts.
3. The Thai as typed is not Thai text: `segment::is_fully_known` is false, and
   Thai words of three letters or more cover at most 30% of it.

Then:

- **Sure -> fix now**, like any correction (same undo, same learning from
  undo: none, see below): every letter part is known. A part is known when it
  is a developer short form (`assets/dev_short_forms.txt`, about 130 entries),
  or three letters or more and one of the 30,000 most frequent English words
  (`english::is_common`), a compound of them, a technical term, a word of five
  letters or more of the full list, or (with a `_ - .` separator) an affixed or
  derived form; a part of two letters is known only when a short form or one of
  the 1,000 most frequent words, and only with a separator, in a name of 9 keys
  or more, or in first place; a single letter is never known, except in
  `a.b.c` (three or more single letters joined by dots).
- **Not sure -> held offer** (6.2): at least one part is known, the unknown
  parts have two letters or more (`usr_cfg2`). A shape whose parts are all
  unknown is not offered.
- In Suggest mode the sure case is an offer too, as that mode promises.
- Only at a Space, never at Enter or Tab.
- Undoing a name fix (Shift+Backspace) puts the Thai back as typed and teaches
  neither dictionary; that Thai is only remembered for the session as "not a
  name". The edit is made only on text the screen is verified to hold (an app
  that drops a Thai vowel mark must not have the character before the word
  eaten); if the box cannot be confirmed the name stays as typed.

**Recorded ruling by the controller (2026-11-16):** this rule is stricter than
the first draft of 6.1 (which asked for `english::is_word` parts and only
`is_fully_known`). A scan of 5.9 million one-key mutations of every Thai
dictionary word (`examples/name_scan.rs`) read 4,000 or more typos as names
with the first draft and 21 with this rule (2,344 offers). Names left as typed
that the first draft would have fixed are accepted: the stricter direction
protects against Thai text turned into English, which costs the typist more
than a name left for the manual flip or an offer.

Capitals and separators come out exactly as the keys typed them; nothing is
re-cased.

### 6.2 Held offers

A held offer is a `SuggestionRecord` that outlives its 4-second Tab window.

- Tab still takes it within the window, as today.
- After the window, the record is kept (up to 3, newest first) with the text
  typed since. `Action::Accept` takes the newest one.
- **Taking it after more typing**, in this order:
  1. The word and everything after it are still inside `ghost::Tail` (48
     characters): delete back to the word and retype the corrected word and
     what followed. Works in every app; it is how corrections already write.
  2. Otherwise, on the manual worker thread: find the last place the word
     appears in the field (`focus::field_text`, `select_in_field`), type over
     it, and put the caret back at the end of what was typed. Only in apps
     that share their text.
  3. Otherwise the offer is dropped, silently.
- A held offer ends when focus leaves the field, the caret is moved (the
  existing `caret_may_have_moved` signal), the word is edited, or after 2
  minutes.
- When an offer becomes held, a short sound plays (new
  `FeedbackSound::Offer`, quieter than Correction). It follows the existing
  sound setting and has its own switch.
- Held offers are zeroized on drop, like `SuggestionRecord` today.

Held offers apply to every Suggest hint, not only to names: the reason for
them is the same.

**How an offer looks** (decided with the user on 2026-11-14). An offer has to
be read at a glance, so it is a pill, not an effect on the text:

- The pill sits just above the line, its left edge at the start of the word
  it is about and its text left-aligned. Where the app does not say where the
  word starts, its right edge is at the cursor instead.
- It shows the offered text and a `Tab` key cap after it, nothing else.
- Two looks, picked by the user in Settings ("Offer style"): **Glow**, a dark
  capsule with a thin lit edge (the default: readable on any background),
  and **Glass**, a translucent light capsule. Both are drawn by the same
  code; only fill, edge and shadow differ.
- Corrections RightType is sure of are not shown as pills. They use the
  Liquid-Ink effect on the word itself (`liquid_ink::InkStyle`, seven styles,
  the user's choice), which is already built.

### 6.3 Fix the field, then give back single words

`fix_field` keeps fixing everything at once. What is added happens after it:

- The fixed words are tinted in the field for 6 seconds, using their
  rectangles when the app shares them. When it does not, a small list at the
  caret shows `typed → fixed` for each (at most 8, then "+N").
- While the tint or list is showing:
  - **Left / Right** move a marker between the fixed words (each press
    restarts the 6 seconds).
  - **Shift+Backspace** gives the marked word back to what was typed. With no
    marker moved yet, it gives back the last fixed word.
  - **Esc** ends the review. Any other key ends it and goes to the app.
  - Shift+Backspace already means "take back RightType's last correction"
    (`learn.rs` learns from it); here it means the same thing for one word of
    a field fix. A word given back this way is not learned: the fix was asked
    for by hand (`UndoKind::Manual`).
- Giving a word back uses the same per-word replace as fixing it, in reverse,
  and checks first that the field still holds the fixed word there.
- Ctrl+Z in the app still undoes the whole fix; that is the app's own undo
  and is not changed.
- The review record (window, field generation, pairs, places) lives in
  `manual.rs` next to `PENDING`, zeroized on drop, and ends with focus.

Left and Right are taken from the app for those few seconds. That is the
cost of doing this without a second hotkey; see section 9.

### 6.4 Completions

**The rest of a long word** (extends `offer_completion`):

- Thai and English, from the bundled dictionaries and learned words.
- Offered only when there is exactly one way on (`sure_completion`), at least
  5 characters are left, and **what is typed so far is not itself a word**.
  The last rule keeps Tab meaning Tab after a finished word in a form.
- Never in a code editor or terminal, and never while a guard is active.
- Shown with the existing offer hint; Tab within 5 s takes it; typing on does
  nothing.
- The existing "Complete Thai words" switch becomes "Finish long words" and
  is **on for new installs**; an existing install keeps what it had.

**The rest of a line typed before** (new `src/phrases.rs`, off by default):

- A *line* is what was typed in one field from its start, or from the last
  Enter, up to Enter, with no caret move in between; 10 to 120 characters.
- A line typed 3 times becomes a remembered line. Until then it is held in
  memory only (at most 500 candidates, zeroized, gone when RightType exits).
- Remembered lines are kept in `%APPDATA%\RightType\phrases.txt`, at most
  200. Settings shows them, lets the user delete one or all, and has the
  switch.
- Never learned: anything from a password field, terminal or wallet (the
  existing `safety`/`focus` guards), a line with a secret-shaped token
  (`secret::is_secret_token`), or a line with a run of 4 or more digits.
- **Offer**: at the start of a line, once 6 or more characters are typed and
  exactly one remembered line starts with them, the rest is offered. Tab
  within 5 s takes it.
- The hook needs the line so far: a buffer like `ghost::Tail`, 120
  characters, zeroized, reset on Enter, focus change or caret move.
- `docs/PRIVACY.md` gains a paragraph for this before release.

**One offer at a time.** When several could show, the order is: snippet,
symbol offer, wrong-layout suggestion, remembered line, long word.

### 6.5 Offers for what no automatic rule may decide (added 2026-11-15)

Wave 2.7.0's slip work (`examples/data/slip_cases.tsv`, `examples/slip_audit.rs`)
found cases that are ambiguous by key: the same keys are a real English word
and a real Thai word (`ok` and นา, `sd` and หก, a lone `3` key and `-`). No
rule may choose; the answer is an **alternative-reading offer**: the text stays
as typed and the pill shows the other reading (`นา → ok  Tab`, `sd → หก  Tab`).
It is a held offer (6.2), taken by Tab or the Accept hotkey. The slip corpus
category `needs-offer` (43 cases) is the acceptance test: a case passes when
the engine leaves the typed text on screen **and** holds an offer whose
acceptance produces the expected text. Offers are created by the look-back
rule, the after-number rule and the digit rule when they stop short for
ambiguity (keep-list word, frequent English word, a lone digit key), never
instead of a rule that is sure.

## 7. Quality gates

- Every existing `--check` audit and `cargo test` passes unchanged.
- New tests: a Thai prose corpus produces zero name fixes and zero name
  offers; each case style round-trips with capitals and separators kept;
  a held offer taken after 1, 10 and 60 more characters leaves the later text
  as typed; giving back one word leaves the other fixes; a remembered line is
  never built from a guarded field, a secret or a long digit run.
- The policy decision limit (6.5 µs, `policy_latency`) is not touched: none
  of this runs inside `policy::detect_token`.
- Whole-callback timing is measured once, at the end of 2.7.0, against Wave 2
  with the relative gate in `docs/HOOK_TIMING.md`. Not per feature.

## 8. Left to the builder

- The developer short-form list.
- How the tint is drawn (reuse of the palette review's tint if it fits).
- Whether the line buffer extends `ghost::Tail` or sits beside it.
- Exact wording of the two new settings and the toast texts, in both
  languages.
- When Wave 3 is done: tag `2.7.0-a-wave3` as the benchmark pin. No preview
  build per feature.
- Build order. Suggested: 6.2 held offers, 6.1 names, 6.3 review, 6.4 words,
  6.4 lines.

## 9. Not verified, and calls of mine to check

- **Not verified:** that typing over a word found by text (6.2 step 2) and
  returning the caret works in browsers and Electron apps. If it does not,
  those apps get steps 1 and 3 only.
- **Not verified:** which apps share word rectangles. The list fallback
  covers the rest.
- **My call:** names are fixed outright when sure. The user chose
  offer-and-Tab for the unsure case; the sure case follows my earlier
  proposal, which they did not object to.
- **My call:** "Finish long words" on for new installs.
- **My call:** Left/Right and Shift+Backspace for the review, for 6 seconds.
- **My call:** held offers last 2 minutes and at most 3 are kept.
- **My call:** remembered lines are whole lines from the start of a line, not
  phrases inside a sentence. Simpler, exact, and it covers the replies people
  type over and over.
