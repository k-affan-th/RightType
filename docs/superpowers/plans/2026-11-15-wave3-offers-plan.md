# 2.7.0 Wave 3 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Offers that survive fast typing: held offers with a readable pill, names typed on the Thai keyboard anywhere, alternative-reading offers for what no rule may decide, giving back single words after "Fix this field", and completions of long words and of lines the typist repeats.

**Architecture:** Extend the existing paths (suggestion record, completion, `manual::fix_field`, the look-back/after-number rules in `policy.rs` and `sim.rs`) instead of adding modules, except two small ones with no OS calls (`offers.rs`, `phrases.rs`) so their logic is unit-tested. Every decision lives in `policy`/`sim` first (replay + slip corpus), then the hook, then a real-app script.

**Tech Stack:** Rust (library `righttype` + Windows bin, feature `winos`), GDI layered windows (`overlay.rs`), UI Automation (`focus.rs`), Python + pywinauto e2e scripts in `e2e/`.

**Spec:** `docs/superpowers/specs/2026-11-14-wave3-offers-design.md` (sections 6.1 to 6.5). Slip tooling: `examples/slip_audit.rs`, `examples/data/slip_cases.tsv`.

## Global Constraints

- Hook: the policy decision stays at most 6.5 µs on average (`policy_latency`); nothing in this wave runs inside `policy::detect_token`. Whole-callback timing is measured once, at the end of 2.7.0, not per task.
- Auto mode only unless a task says otherwise; never at Enter or Tab (a chat message may send before anyone sees a change); never in a field that completes inline (`focus::completes_inline()`), under the seed guard, in a password field, terminal or wallet.
- Text kept on disk only when the user turned it on; remembered lines are off by default; every kept text can be listed and deleted in Settings.
- Defaults: offer style **Glow**; "Finish long words" on for new installs, an existing install keeps its setting; remembered lines off.
- Thai and English labels for every setting in `src/i18n.rs`; sentence case; no "successfully", no "please".
- Code is written by Sonnet 5.5 (subagent or the Sonnet main session). Commit messages carry no attribution lines.
- Plans and specs for unreleased features stay in this private repo.

**The Gate** (run after every task, report command, exit code, key line; never weaken a check):
1. `cargo test --features winos` (677 passed before this wave, 0 failed)
2. `cargo run --release --example false_positive_audit -- --check`, `sim_audit -- --check`, `mixed_typing_audit -- --cross-discipline --check`, `adversarial_reality_audit -- --check`
3. `cargo run --release --example slip_audit -- --check` (exit 0; categories english-guard 54/54, english-then-thai 63/63, abbrev-then-thai 45/45, after-number 55/55 stay 100%; short-thai-first 13/42, short-thai-mid 27/32, digits-thai-layout 24/24, joined-typo 1/22 not lower)
4. `recall_misses` first line at most `370 misses`; `typing_benchmark` row "never switches" Fixed by RightType at least 128.0 of 131.0 and changed-a-correct-word 0.0; `policy_latency` passes (rerun up to 3 times if it fails once right after a build, report each)
5. Real apps, from `e2e/` with `.venv\Scripts\python.exe` and `PYTHONIOENCODING=utf-8`, against `cargo build --features winos`: `lookback_repro.py` (8/8), `number_repro.py` (14/14), `ci_sweep.py notepad11` (45/45), `ci_sweep.py page` (only the known "problem report has no typed text" may fail; a one-off "CapsLock on by accident, Thai layout" flake is rerun once). Each takes the keyboard; never two at once.
Tasks that touch the hook or Settings add their own real-app case to a script and run it.

## Review Focus

1. Thai prose with hyphens, underscores or capitals must never be read as a name (`names-guard` corpus, Task 3).
2. An offer taken after the typist kept typing must leave the later text as typed, in a browser, Notepad and a native Edit box (Task 2).
3. Tab must stay Tab: a finished word, or a field the typist is leaving, must not be completed (Task 6).
4. Nothing from a password field, terminal, wallet, a secret-shaped token or a long digit run may reach `phrases.txt` (Task 7).
5. After "Fix this field", Left/Right/Shift+Backspace belong to the app again after 6 seconds, on Esc, on any other key and on focus change (Task 5).

## File Structure

- `src/offers.rs` (new, no OS): `OfferQueue`, `Offer`, `retype_plan`. `src/hook.rs`: owns the queue, takes offers, sound.
- `src/overlay.rs`: the pill (`Style::Offer`), `OfferStyle`.
- `src/policy.rs`: `name_reading`, alternative-reading decisions next to `lookback_reading`/`after_number_reading`. `src/sim.rs`: replay of offers.
- `src/review.rs` (new, no OS): `FixReview` state for 6.3; `src/manual.rs`, `src/marks.rs`: tint and list.
- `src/phrases.rs` (new, no OS): `LineTracker`, `Phrases`. `src/hook.rs`: completion offers.
- `src/config.rs`, `src/settings.rs`, `src/i18n.rs`: settings. `docs/PRIVACY.md`.

---

### Task 1: The offer pill, left-aligned, Glow and Glass

**Files:** Modify `src/overlay.rs`, `src/config.rs`, `src/i18n.rs`; Test `tests/test_offer_pill.rs` (new, pure functions only).

**Interfaces:**
- Produces: `pub enum OfferStyle { Glow, Glass }` with `name()`/`parse(&str) -> OfferStyle` (default Glow), `pub fn set_offer_style(OfferStyle)`, `pub fn offer_style() -> OfferStyle`; `Anchor::WordStart(RECT)` (the pill's left edge at `rect.left`, above the line, below it when there is no room, inside the work area); `pub fn offer_origin(word_left: i32, caret_top: i32, pill: (i32, i32), work: RECT) -> (i32, i32)` (pure); `offer_at(text, anchor)` unchanged and now draws a `Tab` key cap after `text`.
- Config key `offer_style = "glass"` (absent = glow).

- [ ] **Step 1:** Tests `offer_origin_keeps_the_left_edge_at_the_word`, `offer_origin_flips_below_when_there_is_no_room_above`, `offer_origin_stays_inside_the_work_area`, `offer_style_parses_and_defaults_to_glow`.
- [ ] **Step 2:** Run them, see them fail. Implement the pure functions and `OfferStyle` in `overlay.rs`.
- [ ] **Step 3:** Draw `Style::Offer`: Glow = dark capsule (`#14151a`), 1 px lit edge in RightType's accent for the box luminance (`liquid_ink::accent_for`), soft shadow; Glass = translucent light capsule, thin light edge. Text left-aligned, a rounded `Tab` key cap after it. Same layout code for both; only fill, edge and shadow differ. Text colour follows dark/light mode and High Contrast (use the system colours).
- [ ] **Step 4:** Add the `offer_style` config key and load/save in `config.rs`.
- [ ] **Step 5:** Capture a screenshot of both styles on a light and a dark text box with a small script (`PIL.ImageGrab`, as in `e2e/grab_run.py` patterns) and send it for review with `SendUserFile`; run the Gate; commit `feat(overlay): offers as a left-aligned pill, Glow and Glass`.

### Task 2: Held offers

**Files:** Create `src/offers.rs`; Modify `src/lib.rs`, `src/hook.rs` (`SuggestionRecord`, `SUGGEST_TAB_WINDOW`, the accept path at the Tab and `Action::Accept` handlers), `src/audio.rs`, `src/feedback.rs`, `src/config.rs`; Test `tests/test_offers.rs`; real app `e2e/offer_repro.py` (new).

**Interfaces:**
- Produces in `offers.rs`: `pub struct Offer { pub original: String, pub corrected: String, pub at: Instant, pub hwnd: isize, pub generation: u64 }` (zeroized on drop); `pub struct OfferQueue`; `OfferQueue::push(&mut self, Offer)` (keeps the 3 newest), `newest(&self) -> Option<&Offer>`, `take_newest(&mut self) -> Option<Offer>`, `clear(&mut self)`, `expire(&mut self, now: Instant)` (drops offers older than 120 s); `pub fn retype_plan(offer: &Offer, typed_after: &str) -> Option<(usize, String)>`: backspaces = chars of `original` + chars of `typed_after`, text = `corrected` + `typed_after`; `None` when `typed_after` is longer than `ghost::TAIL` minus the original.
- `FeedbackSound::Offer` (quieter than Correction, 2.0 ms), config `offer_sound` (default on when `enable_audio_click` is).

- [ ] **Step 1:** Tests: `queue_keeps_the_three_newest`, `expired_offers_are_dropped`, `retype_plan_after_1_10_and_60_more_characters` (the 60 case returns `None`), `retype_plan_leaves_the_text_typed_after_untouched`.
- [ ] **Step 2:** Implement `offers.rs`; run tests.
- [ ] **Step 3:** In the hook, replace the single `SuggestionRecord` slot by an `OfferQueue`. Tab within 4 s takes the newest as today; `Action::Accept` takes the newest later. Taking order: (1) the word and what followed are still in `ghost::Tail`: `inject::apply_live` with `retype_plan`; (2) otherwise the manual worker finds the last place of `original` in the field (`focus::field_text`, `focus::select_in_field`), types over it, and puts the caret back at the end; (3) otherwise the offer is dropped silently. An offer ends on focus change, a caret move (`caret_may_have_moved`), an edit of the word, or after 120 s. Play `FeedbackSound::Offer` when an offer is held.
- [ ] **Step 3b:** `e2e/offer_repro.py`: type a Suggest-mode hint word, keep typing 1, 10 and 40 more characters, press the Accept hotkey; the field must hold the corrected word and the later text unchanged. Run it in a Chrome text box and Notepad 11; a case where it cannot work must end with the text untouched.
- [ ] **Step 4:** Run the Gate; commit `feat(hook): offers stay takeable after more typing`.

### Task 2b: One look for everything that pops up

**Spec:** `docs/superpowers/specs/2026-11-15-transient-feedback-design.md` (binding; read it all).

**Files:** Modify `src/overlay.rs`, `src/offer_pill.rs`, `src/liquid_ink.rs`, `src/caret.rs`, `src/hook.rs` (feedback thread, `layout_switched`, `show_preview`), `src/config.rs`, `src/settings.rs`, `src/i18n.rs`; Test `tests/test_feedback_look.rs` (new, pure); real app `e2e/overlay_capture.py` (new).

**Interfaces:**
- Produces: `pub enum FeedbackLevel { Minimal, Normal, Detailed }` (`parse`, `name`, default Normal) with `pub fn shows(self, kind: OverlayKind) -> bool` and `pub enum OverlayKind { Effect, Offer, LanguageTag, Preview }`; `pub fn clearance_ok(pill: Rect, caret: Rect, dpi: u32) -> bool` and `pub fn place_pill(word_left: i32, caret: Rect, pill: (i32, i32), work: Rect, dpi: u32) -> Rect` (pure, in `offer_pill.rs`, enforcing spec rule 2: 8 px vertical gap at 96 dpi, no overlap with the caret grown by 4 px, key cap padding 6 px/4 px); `pub fn overlay_priority(kinds: &[PillKind]) -> Option<usize>` (the order of spec rule 3; `offers::` priority function from Task 2 is reused, not duplicated); `caret::overlay_anchor() -> Option<RECT>` (system caret, then `focus::uia_caret_rect_within(Duration::from_millis(60))`, off the hook thread).

- [ ] **Step 1:** Tests: `clearance_keeps_eight_pixels_above_the_line`, `pill_never_overlaps_the_caret_grown_by_four`, `pill_moves_below_with_the_same_gap_when_no_room_above`, `gap_scales_with_dpi`, `key_cap_keeps_its_padding`, `level_minimal_shows_only_effect_and_offer`, `level_normal_adds_the_language_tag`, `level_detailed_adds_the_preview`, `old_hint_setting_maps_to_normal_and_minimal`, `a_tag_is_not_shown_when_the_next_key_comes_within_150_ms`.
- [ ] **Step 2:** Implement the pure functions; the pill and the language tag both go through `place_pill`; the tag becomes the small capsule; the preview the normal one; `liquid_ink`'s accent and timing come from the same constants.
- [ ] **Step 3:** The feedback thread and the tag/preview use `caret::overlay_anchor()`; a missing cursor draws nothing. Add `feedback_level` to config and a Settings row ("Feedback level", a button stepping Minimal / Normal / Detailed) replacing the "Hints at the text cursor" switch's role for tags and previews (keep the stored key readable). Respect Windows' "Show animations" (`SystemParametersInfo(SPI_GETCLIENTAREAANIMATION)`).
- [ ] **Step 4:** `e2e/overlay_capture.py`: type a session in Chrome (and, if the Claude desktop app is installed, in it; else any Electron app available, say which) with Detailed level and Glow, capture frames, read each overlay window's rectangle (EnumWindows by RightType's overlay class names) against the cursor's rectangle (UIA), assert gap and no overlap, and count overlay windows shown per 100 keys by kind; run it for Minimal, Normal, Detailed. Send two representative frames per app with `SendUserFile`-style paths in the report for the controller to view.
- [ ] **Step 5:** Run the Gate; commit `feat(overlay): one capsule look, feedback levels, cursor found in Chrome and Electron`.

### Task 3: Names typed on the Thai keyboard, anywhere

**Files:** Modify `src/policy.rs`, `src/sim.rs`, `src/hook.rs` (boundary path for apps that are not code editors), `src/dict.rs`; Create `assets/dev_short_forms.txt` (about 100 forms: id, url, api, cfg, tmp, btn, src, img, db, ui, ...); corpus `examples/data/slip_cases.tsv` + `examples/slip_audit.rs`; Test unit tests in `policy.rs`.

**Interfaces:**
- Produces: `pub enum NameVerdict { Fix(String), Offer(String), No }`; `pub fn name_reading(word: &str, en: &Dictionary, th: &Dictionary) -> NameVerdict`. A candidate has a clear shape (at least one `_` or `-` between letter parts, or a lower-to-upper step, or a `.` between two parts), at least two letter parts, and the Thai as typed is not Thai text (`segment::is_fully_known` false). `Fix` when every letter part is known: in `dev_short_forms.txt`, or three letters or more and one of the 30,000 most frequent English words (`english::is_common`), a compound of them, a tech term, a word of five letters or more of the full list (an affixed or derived form too, with a separator); two letters only when a short form or a top-1,000 word and only with a separator, in a name of 9 keys or more, or in first place; a single letter never (except `a.b.c`). `Offer` when at least one part is known and the unknown parts have two letters or more. Further guards: Thai words of three letters or more cover at most 30% of the Thai; a name marked only by a capital needs 6 keys or more. Space only (never Enter or Tab). Capitals and separators come out exactly as the keys typed them. In Suggest mode the `Fix` case is an offer too. Undo of a name fix teaches neither dictionary (`UndoKind::Name`, `Evidence::Name`). The edit is made only on screen-verified text. **Recorded ruling by the controller (2026-11-16):** stricter than the first spec is accepted; the stricter direction protects against Thai text turned into English (`examples/name_scan.rs`: 4,000+ typos read as names with the first draft, 21 with this rule).
- Corpus categories (add to `MUST_BE_PERFECT`): `names-anywhere` (at least 30: `user_profile_id`, `getUserName`, `max-width`, `MAX_RETRIES`, `a.b.c`, typed on the Thai layout, start `th`, expected the English name) and `names-guard` (at least 60 Thai prose cases that have a hyphen, underscore, digit or capital: must stay unchanged).

- [ ] **Step 1:** Add the corpus cases first; `slip_audit` shows `names-anywhere` failing and `names-guard` passing.
- [ ] **Step 2:** Tests: `name_reading_fixes_snake_camel_kebab_screaming_and_dotted`, `name_reading_offers_when_a_part_is_unknown` (`usr_cfg2`), `name_reading_is_no_for_thai_prose`, `capitals_and_separators_are_kept_exactly`.
- [ ] **Step 3:** Implement `name_reading`; wire into `sim.rs` boundary; `names-anywhere` passes, `names-guard` stays 100%.
- [ ] **Step 4:** Hook: at the boundary in apps that are not code editors (`code::is_code_editor` false; code editors keep `code::verdict`), Auto, Thai layout: `Fix` converts through the normal correction path (same undo, same learning from undo); `Offer` creates a held offer (Task 2).
- [ ] **Step 5:** Real app: extend `e2e/lookback_repro.py` (or `e2e/names_repro.py`) with three names typed on the Thai layout into a Chrome text box and Notepad 11, plus two Thai prose guards. Run the Gate; commit `feat(policy,hook): names typed on the Thai keyboard come back anywhere`.

### Task 4: Alternative-reading offers for `needs-offer`

**Files:** Modify `src/policy.rs`, `src/sim.rs`, `src/hook.rs`, `examples/slip_audit.rs`; Test unit tests in `policy.rs` and `sim.rs`.

**Interfaces:**
- Consumes: `OfferQueue` (Task 2), `lookback_reading`, `after_number_reading`.
- Produces: `policy::alternative_reading(previous: Option<&str>, current: &str, context: OfferContext, en, th) -> Option<ContextEdit>` where `OfferContext { AfterThaiWord, AfterNumber, LoneDigit, FirstWord }` names which rule stopped short; `sim::Engine::offer(&self) -> Option<(String /*as typed*/, String /*offered*/)>` and `Engine::accept_offer(&mut self)`. `slip_audit`: a `needs-offer` case passes when, after typing, the screen equals the typed text with an offer held and `accept_offer()` makes the screen equal `expected`.

- [ ] **Step 1:** Change the `needs-offer` metric in `slip_audit.rs` and see it stay at 0/43; the baseline records it.
- [ ] **Step 2:** Tests: `a_keep_list_word_before_thai_is_offered_not_converted` (`sd`), `ok_typed_on_the_thai_layout_after_thai_is_offered_back_as_english`, `a_lone_digit_key_between_words_is_offered_as_the_digit`, `no_offer_for_a_frequent_english_word_before_english`.
- [ ] **Step 3:** Implement in `policy.rs` (the same English-side tests that made the rule stop, inverted: offer only when the Thai or English reading is a real word), replay in `sim.rs`; goal `needs-offer` at least 35/43; list every case left and why.
- [ ] **Step 4:** Hook: create held offers (Task 2) where the rules stop short; Auto and Suggest; the typed text is never changed. Add two real-app cases (`ok` after Thai on the Thai layout; a lone digit before a unit) that accept with the Accept hotkey. Run the Gate; commit `feat(policy,hook): alternative-reading offers for ambiguous keys`.

### Task 5: Fix this field, then give back single words

**Files:** Create `src/review.rs`; Modify `src/manual.rs` (`fix_field`, `apply_review`), `src/marks.rs`, `src/hook.rs` (key handling while a review is up), `src/overlay.rs` (list fallback); Test `tests/test_review.rs`; real app `e2e/review_repro.py` (new).

**Interfaces:**
- Produces: `pub struct FixReview { pairs: Vec<(String, String)>, marker: usize, started: Instant, hwnd: isize, generation: u64 }` (zeroized); `FixReview::new(pairs, hwnd, generation)`, `move_marker(&mut self, delta: i32)` (restarts the 6 s), `give_back(&mut self) -> Option<(usize, String, String)>` (index, fixed, original) marking the word given back, `is_open(&self, now: Instant) -> bool`, `list_lines(&self) -> Vec<String>` (`typed → fixed`, at most 8 then `+N`).
- Keys while open: Left/Right move the marker, Shift+Backspace gives back the marked word (the last fixed word when the marker was not moved), Esc ends, any other key ends and goes to the app. A given-back word is not learned.

- [ ] **Step 1:** Tests: `marker_moves_and_wraps`, `give_back_returns_the_pair_and_keeps_the_others`, `review_closes_after_six_seconds`, `list_lines_cuts_at_eight`.
- [ ] **Step 2:** Implement `review.rs`; tint through `marks::show(&[RECT])` using `focus::boxes_before_caret_within` when the app shares rectangles, else the list at the caret.
- [ ] **Step 3:** After `fix_field`'s fix, open the review; giving back uses the per-word replace of `apply_review` in reverse after checking the field still holds the fixed word there. Left/Right/Shift+Backspace pass to the app when no review is open.
- [ ] **Step 4:** `e2e/review_repro.py`: field of three wrong words, run Fix field, give back the middle word with Left and Shift+Backspace in a Chrome text box and a native Edit box; the others stay fixed; after 7 s Left moves the caret. Run the Gate; commit `feat(manual): give back single words after Fix this field`.

### Task 6: Completions of long words

**Files:** Modify `src/hook.rs` (`offer_completion`, `completes_thai`, `COMPLETION_OPEN`), `src/dict.rs`, `src/config.rs`, `src/settings.rs`, `src/i18n.rs`; Test unit tests next to `offer_completion`'s pure part (extract `pub fn completion_for(run: &str, en, th) -> Option<String>` in `src/dict.rs` or `policy.rs`).

**Interfaces:**
- Produces: `completion_for(run: &str, en: &Dictionary, th: &Dictionary) -> Option<String>` returning the rest of the word: exactly one way on (`Dictionary::sure_completion`), at least 5 characters left, and `run` is not itself a word; Thai and English; `None` in code editors and terminals, under any guard. Setting renamed "Finish long words", config key unchanged (`complete_thai`), default on for new installs only.

- [ ] **Step 1:** Tests: `a_long_thai_prefix_is_completed`, `a_finished_word_is_not_completed` (Tab stays Tab), `fewer_than_five_left_gives_nothing`, `english_prefix_with_one_way_on_is_completed`, `two_ways_on_gives_nothing`.
- [ ] **Step 2:** Implement, wire into the hook; the offer is a Task 1 pill, Tab within 5 s takes it, typing on cancels it.
- [ ] **Step 3:** Real app: `e2e/offer_repro.py` gets a case that types `ประชาสัมพั` and presses Tab; and one that types a finished word then Tab, which must stay Tab. Run the Gate; commit `feat(hook): finish long words in Thai and English, on for new installs`.

### Task 7: Remembered lines (off by default)

**Files:** Create `src/phrases.rs`; Modify `src/hook.rs`, `src/settings.rs`, `src/i18n.rs`, `src/config.rs`, `docs/PRIVACY.md`; Test `tests/test_phrases.rs`.

**Interfaces:**
- Produces: `LineTracker` (zeroized buffer, at most 120 characters, `typed(c)`, `backspace()`, `reset()`, `finish() -> Option<String>` on Enter when 10 to 120 characters); `Phrases { fn observe(&mut self, line: &str) -> bool, fn complete(&self, typed: &str) -> Option<String>, fn list(&self) -> Vec<String>, fn remove(&mut self, i: usize), fn clear(&mut self), fn save(&self, path), fn load(path) }`. A line becomes remembered after 3 sightings (candidates in memory only, at most 500, gone at exit); at most 200 kept in `%APPDATA%\RightType\phrases.txt`; offered when 6 or more characters are typed at the start of a line and exactly one remembered line starts with them. Never observed: a guarded field (password, terminal, wallet, `focus::is_password_field`), `secret::is_secret_token` anywhere in the line, a run of 4 or more digits.

- [ ] **Step 1:** Tests: `a_line_is_remembered_after_three_sightings`, `a_line_with_a_secret_token_is_never_kept`, `a_line_with_four_digits_in_a_row_is_never_kept`, `a_guarded_field_never_feeds_the_tracker`, `offer_needs_six_characters_and_one_match`, `at_most_two_hundred_lines_are_kept`, `phrases_round_trip_through_the_file`.
- [ ] **Step 2:** Implement; hook feeds the tracker only when the setting is on; the offer is a Task 1 pill.
- [ ] **Step 3:** Settings: "Remember lines I type often" (off), a list with delete one / delete all. `docs/PRIVACY.md`: a paragraph saying what is kept, where, how to delete it. Real app: type one line three times in Notepad 11, then its first 8 characters; the pill must appear and Tab must complete it; with the setting off nothing is written. Run the Gate; commit `feat(phrases): remember lines typed often, off by default`.

### Task 8: Settings rows and close of the wave

**Files:** Modify `src/settings.rs`, `src/i18n.rs`, `tests/test_settings_wave1.rs`; `examples/parity_sim.rs` data; `docs`.

- [ ] **Step 1:** Settings rows (General page, the existing "Sensory feedback" card and a new "Offers" card): Offer style (button stepping Glow / Glass, plays a sample pill), Offer sound, Finish long words, Remember lines (+ list). Labels in both languages; extend the label test.
- [ ] **Step 2:** Regenerate `examples/data/parity_sequences.txt` (`cargo run --release --example parity_sim -- --gen > examples/data/parity_sequences.txt`) and run `e2e/parity.py` against a debug build; report differences, do not hide them.
- [ ] **Step 3:** Run the Gate once more on the whole branch plus a real-app screenshot of Settings (`e2e` style, `SendUserFile`); tag `2.7.0-a-wave3` as a pin; no benchmark and no per-wave preview build (the user decided benchmarking happens once, after every wave).
- [ ] **Step 4:** Commit `chore(wave3): settings, parity data`, push nothing.

## Self-Review

Spec coverage: 6.1 Task 3; 6.2 Task 2; 6.3 Task 5; 6.4 long words Task 6, lines Task 7; 6.5 Task 4; pill and styles Task 1; settings Task 8. Offer order ("snippet, symbol, wrong-layout suggestion, remembered line, long word") is enforced in the hook where Tasks 2, 4, 6, 7 create offers: one pill at a time, the highest in that order wins (Task 2 owns the queue; add a test `one_offer_shows_at_a_time_in_the_agreed_order` there). Names used across tasks: `OfferQueue`, `Offer`, `retype_plan`, `OfferStyle`, `alternative_reading`, `FixReview`, `completion_for`, `LineTracker`, `Phrases` are each defined once. Proportion: the plan is about 1.3 times the spec's length and carries signatures, test names and values, not bodies.
