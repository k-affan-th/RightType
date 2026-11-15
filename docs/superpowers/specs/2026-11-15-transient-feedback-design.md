# One look for everything that pops up (transient feedback)

Date: 2026-11-15. Status: approved by the user the same day (direction A,
with the clearance rule below). Applies to 2.7.0, before Wave 3 Task 3.

## Intent

RightType puts small things on the screen next to what the user types: a
language tag, a preview of what a word will become, the effect of a
correction, an offer waiting for Tab. They were written separately
(`overlay.rs`, `liquid_ink.rs`, `marks.rs`, `caretlist.rs`) and look, move
and time themselves differently, so they read as noise ("everything pops up
around the caret") and, in Chrome and Electron apps, the correction effect
does not show at all (the cursor is looked up through the system caret, which
those apps do not have).

The user's wish: a consistent, modern look in which the keyboard understands
the typist without crowding what they write.

## Decisions

- **Direction A, a capsule family** (chosen from three mockups on 2026-11-15):
  every short text is the same capsule, Glow by default or Glass (Task 1 of
  the Wave 3 plan), in two sizes: *small* (language tag) and *normal* (preview,
  offer with its `Tab` key cap). The correction effect uses the same accent
  colour and the same timing vocabulary.
- **Feedback level**, one setting replacing a handful of switches:
  *Minimal* (correction effect and offers only), *Normal* (the default: adds
  the language tag when RightType switches the layout), *Detailed* (adds the
  preview of the word being typed). Config key `feedback_level`
  (`minimal` / `normal` / `detailed`; absent = normal). The old "Hints at the
  text cursor" setting maps to Normal when on and Minimal when off.

## Rules

1. **Placement.** The capsule's left edge is at the start of the word it is
   about (fall back: its right edge at the cursor), above the line. If there
   is no room above, below the line with the same gap, inside the work area.
2. **Clearance (the user's note: the Tab edge must not touch the caret).**
   Between the capsule and the line box (the cursor's rectangle and the text
   next to it) there is a gap of at least **8 px at 96 dpi** (scaled by the
   monitor's dpi), vertically. The capsule never overlaps the cursor's
   rectangle grown by 4 px on every side, whatever the anchor. Inside the
   capsule the `Tab` key cap keeps at least 6 px between its edge and the
   capsule's edge and 4 px between it and the text. These are pure functions
   with unit tests and are also measured in the real-app capture.
3. **One at a time.** One capsule shows at once; a new one replaces the old
   one in the order: snippet, symbol offer, wrong-layout suggestion or
   alternative-reading offer, remembered line, long word, language tag,
   preview. An offer is never replaced by a tag or a preview.
4. **Motion.** A capsule fades in over 120 ms and out over 120 ms and moves
   at most 2 px; nothing bounces or slides. When Windows' "Show animations"
   is off, no animation: the capsule and the effect appear and disappear.
5. **Timing.** Language tag 450 ms; preview while the word is typed, gone with
   the word; offer until taken or ended (Wave 3, 6.2); correction effect per
   its style (`InkStyle::duration_ms`).
6. **The cursor is found in Chrome and Electron apps too.** Where the system
   caret is missing, ask UI Automation (`focus::uia_caret_rect_within`, at
   most 60 ms) on a worker thread, never on the keyboard hook. Where neither
   answers, no tag and no effect are drawn (never a corner message for
   something that belongs at the cursor).
7. **No pop while typing fast.** A tag or preview is not shown, or is taken
   down at once, when the next key arrives within 150 ms; the correction
   effect and offers are not affected.

## How it is verified

- Unit tests of the pure functions: clearance, level gating, priority.
- Real apps: a capture of a typing session in Chrome and in an Electron app
  (the Claude desktop app) with every overlay kind on, checked by looking at
  the frames and by a script that reads each overlay window's rectangle and
  the cursor's and asserts the 8 px gap and no overlap.
- The count of overlay windows shown per 100 keys, by kind, before and after,
  reported.

## Not in this task

The look of the Settings pages and the rest of the visual redesign (after the
features settle), and the offers' content (Wave 3 Tasks 3 to 7).
