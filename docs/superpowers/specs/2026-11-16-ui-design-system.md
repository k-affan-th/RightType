# RightType interface design system

Date: 2026-11-16. Status: proposal (phase 1), waiting for the owner. Base:
`liquid-ink-draws` at 2e4c831. Prototype source:
`docs/superpowers/prototypes/2026-11-16-ui/` (built to
`target/scratch/ui/prototype/index.html`). This document does not replace
`2026-11-15-transient-feedback-design.md`: direction A (the capsule family,
Glow and Glass, the feedback levels) stands. It refines parameters and adds
what that spec left out (Settings, tokens, copy, layout).

What I ran and saw: the current Settings window (General, light and dark,
96 dpi, `--settings`), the 2.6.1 screenshots, the overlay frames in
`target/scratch/overlay/`, and the prototype in headless Chrome. What I did
not run: the tray build, any real-app typing session, High Contrast on a real
contrast theme, a screen reader, dpi above 96 in the real app. The
human-speed facts in section 2 come from the coordinator's investigation
(`target/scratch/investigate/`), not from my own measurement.

## 1. The idea in one paragraph

RightType is a proofreader sitting beside the typist. Its marks are a
proofreader's: one ink, a thin stroke under the word, a small tag, a key cap.
The main surface is the user's own text, so nearly all of the design is about
what is *not* drawn. The palette is paper and one ink (คราม, Thai indigo);
the typeface is the bundled IBM Plex Sans Thai at its own line height; pages
are rows on paper ruled by hairlines, measured, never placed by hand.

## 2. Research: only what changed a decision

| # | Finding | Source (read 2026-11-16) | Decision it changed |
|---|---|---|---|
| R1 | Windows motion is "fast, direct": entrance `cubic-bezier(0,0,0,1)` at 167/250/333 ms, exit 167 ms, opacity-only "bare minimum" 83 ms linear, point-to-point `cubic-bezier(0.55,0.55,0,1)`. Fluent 2 tokens: 50/100/150/200/250/300/400/500 ms; `curveDecelerateMid (0,0,0,1)`, `curveAccelerateMid (1,0,1,1)`. | https://learn.microsoft.com/en-us/windows/apps/design/signature-experiences/motion (ms.date 2024-07-24); https://github.com/microsoft/fluentui/blob/master/packages/tokens/src/global/durations.ts and `curves.ts` | Three curves and five durations, all from the Windows table, so RightType moves like the system it lives in. No spring, no overshoot. |
| R2 | Material 3: short1–4 = 50–200 ms, standard `(0.2,0,0,1)`, decelerate `(0,0,0,1)`, accelerate `(0.3,0,1,1)`. Small things use the short band. | https://github.com/material-components/material-components-android/blob/master/docs/theming/Motion.md | Confirms the 120 ms capsule fade already shipped; nothing at the cursor takes longer than 167 ms to arrive. |
| R3 | Response limits: 0.1 s feels instant, 1 s keeps the flow of thought. | https://www.nngroup.com/articles/response-times-3-important-limits/ (Nielsen, 1993) | An undo returns the word in the same keystroke; words about it come after. Nothing RightType says at the cursor lasts past ~1.2 s unless it waits for a key. |
| R4 | Calm technology: smallest possible attention, use the periphery, "can communicate, but doesn't need to speak", "should work even when it fails". Weiser and Brown: the periphery is what we are attuned to without attending to. | https://calmtech.com/ (Amber Case); https://calmtech.com/papers/designing-calm-technology (Weiser, Brown, 1995) | The everyday fix has no words. Failure copy first says what state the user's text is in. Tray icon is the periphery channel for pause and error. |
| R5 | WCAG 2.2 (Recommendation, 12 Dec 2024): text 4.5:1, large text and UI parts 3:1 (1.4.3, 1.4.11); targets 24×24 CSS px (2.5.8); status messages exposed without focus (4.1.3); text resizable to 200 % (1.4.4); motion from interaction can be turned off (2.3.3). | https://www.w3.org/TR/WCAG22/ | Every colour pair below carries its ratio. Toggle-off outline was 1.26:1 for card borders and passes only by luck elsewhere; new `border` role is ≥ 3:1. Pages must reflow at 200 % text, which the hand-laid layout cannot do. |
| R6 | Contrast themes: use system colour pairs only, never hard-coded colours, do not use GrayText for secondary text, 2 px borders for transient surfaces. | https://learn.microsoft.com/en-us/windows/apps/design/accessibility/high-contrast-themes (ms.date 2026-08-29) | High Contrast table in 5.1; capsule and toast get a 2 px text-colour border and no shadow; `text2` maps to WindowText, not GrayText (today `text_dim` already does this; keep). |
| R7 | Thai needs more vertical room than Latin (stacked vowel and tone marks; Ishida: about 22 px for readable Thai); Windows' own ramp (14/20) is tuned for Segoe; minimum "12 px Regular, 14 px Semibold" because smaller is "illegible in some languages". The bundled IBM Plex Sans Thai declares ascent 1116 and descent 534 on 1000 units: its natural line is **1.65 em**, which is what GDI's `DrawText` uses. | https://www.w3.org/TR/thai-lreq/ (Group Note draft, 20 Mar 2026: line-height section still open); https://lists.w3.org/Archives/Public/www-di/2005Sep/0009.html; https://learn.microsoft.com/en-us/windows/apps/design/signature-experiences/typography; font metrics read from `assets/fonts/*.ttf` | The type scale uses the font's own line (14 → 23 px), not the Windows ramp. Today's code puts 14 px text in 20 and 22 px boxes: that is where marks clip. Thai is never set below 13 px. |
| R8 | Microsoft voice: warm and relaxed, ready to lend a hand, crisp and clear; an error "doesn't blame the user", says what went wrong, what happens next, and a realistic fix. | https://learn.microsoft.com/en-us/windows/apps/design/style/writing-style (ms.date 2020-09-24) | Copy rules in section 4. "Tactile psychoacoustic micro-click" becomes "Soft click when a word is fixed". |
| R9 | What reads as machine-made: purple or cyan-on-dark glow palettes, glow that says nothing, emoji as icons, cards inside cards, a coloured vertical tab on every block, status dots with no state, thin border plus wide soft shadow, three equal feature cards, uniform spacing. | https://www.thefountaininstitute.com/blog/signs-vibe-coded-ui (J. Humble, 24 Apr, year not shown); https://github.com/Laith0003/ux-skill/wiki/How-to-detect-AI-slop-in-your-design; design-blog sources, not research | Section 2.1. The shipped Glow capsule (cyan `#60CDFF` ring on near-black, shadow at 50 %) is exactly the first tell: the ring becomes ink and is kept for capsules you can act on. |
| R10 | Rounded corners in Windows 11: 8 px for windows, flyouts, dialogs; 4 px for in-page controls; Acrylic only for transient light-dismiss surfaces, Mica for window bases. | https://learn.microsoft.com/en-us/windows/apps/design/signature-experiences/geometry; .../materials (ms.date 2024-09-16) | Two radii (4, 8) plus the capsule. Glass does not pretend to be Acrylic (no blur is available to a layered window; section 9). |

Facts from the human-speed investigation of the shipped build (coordinator,
2026-11-16; I did not re-measure):

| # | Fact | Decision it changed |
|---|---|---|
| F1 | A correction happens once per wrong-layout run: RightType switches the layout, so the rest of the sentence is typed natively. The effect showed for 100+ of 100+ corrections, 85–170 ms after the correction, for 0.6 s. | The effect is a rare event meaning "RightType just acted", not a per-word flourish. It can afford to be clear (an ink underline) and it shares its moment with the tag. |
| F2 | The language tag is dropped when a key follows within 150 ms: seen 1 time in 10 in a sentence. | New tag rule (6.2): shown with the effect, never dropped, anchored to the corrected word, shorter when typing continues. This is the moment the user most needs. |
| F3 | The flicker is the app's text rewrite in Chrome-style boxes (2–3 wrong states over 28–54 ms, a blank of ~40 ms), not an overlay. | Not promised here; an engine problem handled separately. The effect must not add a second flash: it starts after the rewrite has settled and eases in; the styles that cover the word are not recommended (6.3). |
| F4 | Release builds exclude overlays from screen capture. | Recordings of the trial cannot be used to judge overlays; the prototype and the debug build are the evidence. |

### 2.1 What makes an interface feel machine-made, and what RightType does instead

| Tell | Where RightType had it | Counter-move here |
|---|---|---|
| Cyan or purple glow on dark | Glow capsule: `#60CDFF` ring at 0.9, shadow 0.5; three different blues in the code (`0x60CDFF`, `0x0067C0`, `(79,141,253)`) | One ink per theme (5.1). The ring means "you can act on this"; tags and previews wear a grey hairline. Shadow 0.30, tighter. |
| Decoration that carries no state | An icon tile in front of every Settings row; a section icon on every heading | Rows are text and a control. Icons stay only in navigation, where they help find a place. |
| Cards inside cards | Card per section, rows inside, key caps inside | No cards. Rows on the window's paper, ruled by hairlines. |
| Uniform spacing | 64 px rows everywhere | Tight inside a row (2), a clear step between sections (28), page margin 32 left and 28 right. |
| Over-rounded everything | Pills for toast, capsules, segments | Two radii, 4 and 8. Only the capsule and the switch are round. Key caps are 4 with a heavier bottom edge. |
| Vague superlatives, sales words | "Tactile psychoacoustic micro-click", "Instant sentence reversal" | Section 4.2: say what it does to the text. No "seamless", "smart", "supercharge", no exclamation marks. |
| Emoji and check marks as copy | "✓ Fixed.", "↶ Shift+Backspace" | Words and key caps. |
| Motion for its own sake | Seven effect styles, two of which blank the word | Motion only when something changed, once, then still (6.1). |

## 3. Principles

Each one says what it forbids.

1. **The text is the interface.** Forbids: covering the caret or the word
   being typed; dimming, blurring or moving the user's text; anything modal
   while a text field has focus; promising that an overlay hides a rewrite.
2. **Speak once, briefly, where the eyes already are.** Forbids: corner
   messages for things that belong at the cursor; a second capsule while one
   is up; repeating a tip after its third showing; two lines at the cursor.
3. **One ink.** A single accent means "RightType did, or can do, something
   here". Forbids: gradients, glows, a second accent hue, accent used as
   decoration, status dots, coloured side tabs.
4. **Motion explains a change, then stops.** Forbids: loops and pulses,
   bounce and overshoot, more than 2 px of travel at the cursor, more than
   333 ms for anything the user caused, moving a thing that did not change,
   taking a capsule down and putting it up again.
5. **Thai first.** Forbids: fixed-height text boxes, Thai under 13 px,
   letter-spacing, all capitals, ellipsis in the middle of a row title,
   layouts sized for English lengths.
6. **Plain and true.** Forbids: superlatives, exclamation marks, emoji,
   "Oops", blaming, apologising at length, hiding a state. Every message
   about a change says what happened to the text and how to take it back.
7. **Yours to quiet.** Forbids: any visible thing without a level or a
   switch; ignoring Windows' animation, contrast or text-size settings.

## 4. Emotional map

The moments a person meets RightType. Times are how long RightType's own
words or marks stay. Copy is final wording proposed for `src/i18n.rs`.

| # | Moment | What the user feels | What RightType shows | How long | English | Thai |
|---|---|---|---|---|---|---|
| 1 | First run | Curious, a little wary: this sits on my keyboard | One window, three steps; the privacy promise before any feature; a field to try | Until done | **Type without watching the language** / When a word comes out on the wrong keyboard, RightType puts it right. It works on this PC only: nothing you type is saved or sent. / Try it: type l;ylfu, then a space / Fixed. It does this in every app. / Start typing · Show me around, 1 minute | **พิมพ์ไปเลย ไม่ต้องคอยดูภาษา** / ถ้าคำไหนพิมพ์ผิดแป้น RightType จะแก้ให้เอง ทุกอย่างทำงานในเครื่องนี้ ไม่บันทึกและไม่ส่งสิ่งที่คุณพิมพ์ไปที่ไหน / ลองเลย: พิมพ์ l;ylfu แล้วเว้นวรรค / แก้แล้ว RightType ทำแบบนี้ให้ในทุกแอป / เริ่มใช้งาน · พาดูรอบ ๆ 1 นาที |
| 2 | The first fix (first three ever) | Surprise, then relief; "can I get my word back?" | The effect, and one capsule at the word with the way back | 2.4 s | Fixed · Not what you meant? `Shift+Backspace` | แก้ให้แล้ว · ไม่ใช่คำนี้? `Shift+Backspace` |
| 3 | A fix: the keyboard just changed language (once per wrong-layout run, F1) | "Which keyboard am I on now?" | One event: the ink mark on the word and the language tag, starting together | Effect 0.6–0.95 s; tag 0.6 s if typing continues, 1.2 s on a pause; never dropped | ไทย / EN | ไทย / EN |
| 4 | Typing on the right keyboard | Nothing | Nothing | – | – | – |
| 5 | An offer waiting (Suggest, or an unsure case) | In charge | One capsule with an ink edge and a `Tab` cap. It does not move or pulse | Until taken or left behind (Wave 3, 6.2) | สวัสดี `Tab` | สวัสดี `Tab` |
| 6 | A fix taken back | Mild annoyance; wants the word now | The word returns in the same keystroke; a neutral effect; a small grey capsule | 0.9 s | Put back | คืนคำเดิมแล้ว |
| 7 | The same word taken back twice | Irritated: will this keep happening? | An offer to stop, then one confirmation | Offer until taken; confirmation 1.4 s | Leave “{word}” alone from now on `Tab` → Noted · “{word}” stays as typed | ไม่แก้ “{word}” อีก `Tab` → จำไว้แล้ว · “{word}” จะอยู่ตามที่พิมพ์ |
| 8 | Fixes keep being taken back in one app | Losing trust in that app | Corner message with the way to change mode there | 4 s, kept in Recent messages | Fixes keep being taken back in {app} · {keys} switches to Suggest here | ใน {app} มีการย้อนคำที่แก้บ่อย · กด {keys} เพื่อใช้โหมดแนะนำที่นี่ |
| 9 | Paused | "I asked for quiet. Will it come back?" | Corner message with a clock time; tray icon dimmed for as long as it lasts | 2.5 s; icon until resume | Paused for 30 minutes · Back by itself at 14:32 → RightType is back | หยุดชั่วคราว 30 นาที · กลับมาเองตอน 14:32 → RightType กลับมาทำงานแล้ว |
| 10 | A guarded field (password, terminal, wallet) | "Is it reading my password?" | Nothing. Only if the user calls RightType there: one grey capsule with a lock | 1.8 s | Password field · nothing here is read or changed | ช่องรหัสผ่าน · RightType ไม่อ่านและไม่แก้ที่นี่ |
| 11 | After an update (the user updated it) | "Did anything change under my fingers?" | Corner message, once | 4 s | Now on {v} · See what changed | อัปเดตเป็น {v} แล้ว · ดูว่ามีอะไรเปลี่ยน |
| 12 | The keyboard hook is lost | Confused: words are not fixed | Corner message that stays; tray icon dimmed; a second one when it is over | Until over, then 2.5 s | RightType lost the keyboard · Reconnecting. What you type is untouched. → Working again | RightType หลุดจากคีย์บอร์ด · กำลังต่อใหม่ให้ สิ่งที่คุณพิมพ์ไม่ถูกแตะ → กลับมาทำงานแล้ว |
| 13 | A fix could not be typed | Worried about the text | Corner message | 4 s | Couldn't fix this word · it is still as you typed it | แก้คำนี้ไม่สำเร็จ · คำยังอยู่ตามที่คุณพิมพ์ |

### 4.1 Voice

- Thai: plain, spoken register, no ครับ/ค่ะ, no นะคะ sweetness; "คุณ" only
  where needed; verbs first ("แก้ให้แล้ว", "คืนคำเดิมแล้ว"). Technical names
  stay in Latin (`Tab`, `CapsLock`, `Alt+Shift`). "แป้น" for layout,
  "คีย์บอร์ด" for the device.
- English: sentence case, contractions allowed, no "please", no "sorry", no
  exclamation mark. The app is "RightType", never "we" or "I".
- A middle dot separates what happened from what you can do. One dot per
  message at most at the cursor.
- State first, then cause, then the way out. For anything that touched text:
  the state of the text first.

### 4.2 Strings to change in `src/i18n.rs` (phase 2)

| Key | Now (EN) | Proposed EN | Proposed TH |
|---|---|---|---|
| `OptAudioClick` | Tactile psychoacoustic micro-click | Soft click when a word is fixed | เสียงคลิกเบา ๆ เมื่อแก้คำ |
| `HeadSensoryFeedback` | Sensory feedback | At the cursor | ข้างเคอร์เซอร์ |
| `OptLiquidInk` + `OptInkStyle` | Show corrections with an effect (Liquid-Ink) / Effect style | Effect when a word is fixed (one row; "None" is a choice) | เอฟเฟกต์ตอนแก้คำ |
| `RowCaret` | Feedback level | How much to show at the cursor | แสดงข้างเคอร์เซอร์แค่ไหน |
| `SubFeedback*` | "...Press for the next level" | Minimal: Only the correction effect, and offers that wait for Tab. Normal: Adds a small language tag when RightType switches the keyboard for you. Detailed: Adds a preview of the word while you type it, before anything changes. | มีแค่เอฟเฟกต์ตอนแก้คำ และข้อเสนอที่รอ Tab / เพิ่มป้ายภาษาเล็ก ๆ เมื่อ RightType สลับแป้นให้ / เพิ่มตัวอย่างคำระหว่างพิมพ์ ก่อนจะแก้จริง |
| `RowInstantReversal` | Instant sentence reversal | Fix a whole sentence typed on the wrong keyboard | แก้ทั้งประโยคที่พิมพ์ผิดแป้น |
| `RowAutoBracket` | Auto-close brackets and quotes | Close brackets and quotes | ปิดวงเล็บและเครื่องหมายคำพูดให้ |
| `BrandTagline` | Type in the right layout automatically | Type without watching the language | พิมพ์ไปเลย ไม่ต้องคอยดูภาษา |
| `ToastUndo` | Undone | Put back | คืนคำเดิมแล้ว |
| `TipShiftBackspace` | ↶ Shift+Backspace | Fixed · Not what you meant? (+ key cap) | แก้ให้แล้ว · ไม่ใช่คำนี้? |
| `WelcomeStep*`, `WelcomeTryOk` | ✓ Fixed. ... | Fixed. It does this in every app. | แก้แล้ว RightType ทำแบบนี้ให้ในทุกแอป |
| `ToastHookLost` / `ToastHookBack` | RightType lost the keyboard — retrying… | row 12 above | row 12 above |
| `ToastPaused`, `StatePaused` | Paused for {n} minutes | row 9 above (`{time}` added) | row 9 above |
| `ErrCorrectionInject` | RightType: could not fix the word | row 13 above | row 13 above |
| `ActivityIntro` (TH) | "สิ่งที่ pill แจ้งล่าสุด..." | – | สิ่งที่ RightType แจ้งล่าสุด เรียงใหม่สุดก่อน เก็บในหน่วยความจำเท่านั้น ลืมเมื่อปิดโปรแกรม |

## 5. Tokens

### 5.1 Colour roles

Ratios are WCAG 2.2 relative-luminance contrast, computed by script on these
exact values (the prototype's Tokens tab recomputes them live).

| Role | Use | Light | Dark |
|---|---|---|---|
| `bg` | Window base, navigation rail | `#F5F4F1` | `#18181A` |
| `surface` | Content pane, buttons, fields | `#FFFFFF` | `#202023` |
| `hover` | Row or nav item under the pointer | `#F0EFEB` | `#2A2A2E` |
| `hairline` | Rules between rows (decorative) | `#E4E2DC` | `#34343A` |
| `border` | Outline of a control (switch off, field, button, key cap) | `#8A877F` | `#8E8E96` |
| `text` | Titles, body | `#1B1B1F` | `#F1F0EE` |
| `text2` | Descriptions, section labels | `#5C5B63` | `#A8A7AD` |
| `disabled` | Disabled text only | `#9A99A0` | `#6B6A70` |
| `ink` | The accent: selected, on, links, focus ring, the effect | `#2F45B5` | `#AAB8FF` |
| `ink-hover` / `ink-pressed` | Primary button states | `#3A52C4` / `#263A9C` | `#BCC7FF` / `#95A5F2` |
| `wash` | Ink at rest behind a selected chip | `#E9ECFA` | `#2A2F4F` |
| `on-ink` | Text and knob on ink | `#FFFFFF` | `#10163A` |
| `attention` / `attention-fill` | A warning row or icon (ขมิ้น) | `#8A5200` / `#FBF0D9` | `#F0B95B` / `#3A2E14` |
| `danger` / `danger-fill` | A problem (ชาด) | `#B3261E` / `#FBE9E7` | `#FF9C8F` / `#40201C` |

| Pair | Light | Dark | Needs |
|---|---|---|---|
| `text` on `surface` / on `bg` | 17.17 / 15.61 | 14.27 / 15.57 | 4.5 |
| `text2` on `surface` / `bg` / `hover` | 6.71 / 6.10 / 5.83 | 6.81 / 7.43 / 5.99 | 4.5 |
| `ink` on `surface` / `bg` / `wash` | 7.96 / 7.23 / 6.76 | 8.52 / 9.30 / 6.80 | 4.5 |
| `on-ink` on `ink` / hover / pressed | 7.96 / 6.60 / 9.69 | 9.19 / 10.65 / 7.46 | 4.5 |
| `border` on `surface` / `bg` | 3.59 / 3.26 | 5.00 / 5.45 | 3 |
| `attention` on `surface` / its fill | 6.39 / 5.65 | 9.13 / 7.46 | 4.5 |
| `danger` on `surface` / its fill | 6.54 / 5.58 | 8.05 / 7.22 | 4.5 |
| `hairline` on `surface` | 1.30 | 1.31 | none (decorative; no state depends on it) |
| `disabled` on `surface` | 2.82 | 3.03 | exempt (inactive) |

For comparison, today: `text_dim` 6.19 (light) / 5.22 (dark); card `border`
on white 1.26; `toggle_off` 3.45 / 4.10; accent 5.67 / 7.87.

**High Contrast** (no hard-coded value; `GetSysColor` as `ui::contrast_palette`
does today, with these corrections):

| Role | System colour |
|---|---|
| `bg`, `surface`, `hover`, `wash`, fills | `COLOR_WINDOW` |
| `text`, `text2`, `hairline`, `border` | `COLOR_WINDOWTEXT` |
| `disabled` | `COLOR_GRAYTEXT` (disabled only) |
| `ink` / `on-ink` (selected, on, primary) | `COLOR_HIGHLIGHT` / `COLOR_HIGHLIGHTTEXT` |
| Buttons | `COLOR_BTNFACE` / `COLOR_BTNTEXT` (today button text uses WindowText: change) |
| Links ("More", "See what changed") | `COLOR_HOTLIGHT` |
| `attention`, `danger` | `COLOR_WINDOWTEXT`; meaning carried by the icon and the words, plus a 2 px outline on a warning row |

Ratios in a contrast theme are the user's; Microsoft states the built-in
themes are "typically at or above 7:1". Not measured here.

**Capsule and corner message** (they sit on other apps, so they carry their
own colours; contrast computed over white, `#1E1E1E` and mid grey):

| Part | Glow (default) | Glass |
|---|---|---|
| Fill | `#17181C` at 0.96 | `#FAFAF8` at 0.90 |
| Text | `#F2F3F5` (14.5–16.0 on the fill) | `#1B1B1F` (13.1–16.4 on the fill) |
| Edge, tag / preview / notice | white at 0.36 (3.1 against a dark page) | black at 0.18 on a light box, white at 0.80 on a dark one |
| Edge, offer (can be acted on) | ink `#AAB8FF` at 0.90 | ink `#2F45B5` at 0.85 |
| Key cap | fill white 0.10, edge white 0.26 with a second pixel at the bottom, text `#D5D8E0` (8.3–9.4) | fill black 0.06, edge black 0.22, text `#3C3D45` (7.3–9.1) |
| Shadow | black 0.30, 2 px down, 6 px soft | black 0.20, 2 px down, 6 px soft |
| High Contrast | Window fill, WindowText text, 2 px WindowText edge, no shadow | same |

The effect's ink: `#AAB8FF` over a dark text box, `#2F45B5` over a light one
(8.74 and 7.96 against `#1E1E1E` and white). These replace `0x60CDFF`,
`0x0067C0` and `INK_ACCENT (79,141,253)`: one ink everywhere.

### 5.2 Type

One family, two weights (the two bundled files; nothing else is requested from
GDI). Sizes are 96-dpi pixels of em height, scaled by dpi and by Windows' text
size (5.6). Line height is the font's own: `round(size × 1.65)`. A text box is
never given a height; it is measured.

| Style | Size / line | Weight | Use | Thai allowed |
|---|---|---|---|---|
| Display | 28 / 46 | 600 | Onboarding headline | yes |
| Title | 22 / 36 | 600 | Page title | yes |
| Subtitle | 16 / 26 | 600 | Brand in the rail, dialog title | yes |
| Body | 14 / 23 | 400 | Row title, button, message | yes |
| Body strong | 14 / 23 | 600 | Selected nav and segment, capsule text | yes |
| Caption | 13 / 21 | 400 | Row description, section label (600), notes | yes |
| Micro | 12 / 20 | 600 | Key caps, `Tab`, version | Latin and digits only |

Today: Display 34, Title 24, Subtitle 17, Body 14, Small 12. `Small` 12 px
carries Thai descriptions today; it becomes Caption 13.

Rules: no letter-spacing anywhere; no capitals for emphasis; sentence case;
numbers in Thai copy are Arabic digits; mixed Thai and Latin sit on one
baseline because one family draws both (already true). A row title may wrap
to two lines and a description to three; beyond that the text goes behind
"More". Ellipsis only for one-line things the user did not write for reading
(a file path, an app name in a table).

Open point: IBM Plex Sans Thai is the loopless cut. Loopless reads as modern
but is harder at small sizes for some readers; that is why the floor is 13.
Bundling the Looped cut for Caption would cost about 230 KB. Not proposed;
asked in PHASE1.md.

### 5.3 Space

Scale (96-dpi px): 2, 4, 8, 12, 16, 20, 28, 32. Use by rhythm, not uniformly:

| Where | Value |
|---|---|
| Title to description inside a row | 0 (the line height carries it) |
| Row padding top / bottom | 11 / 12 |
| Text to its control | 20 |
| Control stacked under text | 8 |
| Section label to first rule | 4 |
| Between sections | 28 |
| Page padding left / right / top / bottom | 32 / 28 / 22 / 40 |
| Rail padding; nav item height | 8; 36 |
| Capsule: padding small / normal; key cap to edge; key cap to text | 10 / 14; 6; 10 |

### 5.4 Shape and elevation

| Token | Value | Use |
|---|---|---|
| `r-control` | 4 | Buttons, fields, segments, key caps, nav items, warning row |
| `r-surface` | 8 | Dialog, popover, onboarding window, corner message, the window itself (DWM) |
| capsule | height / 2 | The capsule family only; the switch track |
| Elevation 0 | none | Everything inside a window. Separation is by hairline and by `bg` vs `surface` |
| Elevation 1 | black 0.30 (Glass 0.20), y 2, soft 6 | Capsule |
| Elevation 2 | black 0.28, y 4, soft 12 | Corner message, popover, dialog |

No shadow in High Contrast; a 2 px edge instead.

### 5.5 Motion

| Token | Value | From | Use |
|---|---|---|---|
| `dur-instant` | 83 ms | Windows "bare minimum" | Opacity only: hover, text swap inside a capsule, capsule out after Tab |
| `dur-quick` | 120 ms | shipped `FADE_MS` | Capsule in and out |
| `dur-base` | 167 ms | Windows | Capsule changing width in place, switch knob, segment thumb, nav bar |
| `dur-gentle` | 250 ms | Windows | Corner message in, popover, dialog |
| `dur-slow` | 333 ms | Windows | Onboarding step change; the upper limit for anything the user caused |
| `ease-enter` | `cubic-bezier(0, 0, 0, 1)` | Windows fast-in | Anything arriving |
| `ease-exit` | `cubic-bezier(1, 0, 1, 1)` | Windows soft-out | Anything leaving |
| `ease-move` | `cubic-bezier(0.55, 0.55, 0, 1)` | Windows point-to-point | Anything that stays and changes place or size |
| linear | – | – | Opacity changes of 83 ms |
| Effect clock | 420–950 ms by style | shipped | Read, not operated: outside the 333 ms limit on purpose |

`motion.rs` today uses ease-out-cubic and ease-in-quad polynomials; phase 2
adds one `bezier(x1, y1, x2, y2, t)` (bisection, as in the prototype) so the
numbers in code are the numbers in this table. At 120 ms and 2 px the eye
cannot tell them apart; the gain is one vocabulary.

**What moves**: a capsule (opacity, 2 px, its width), the effect, a knob, a
segment thumb, the nav bar, a corner message (opacity, 2 px), the welcome
window flying to the tray (existing `dock`, kept).
**What never moves**: the user's text and caret; a capsule that is waiting;
rows, when a page opens or a row expands (they appear in place); the window.

**Choreography**

1. One anchor: the start of the word the capsule is about, above its line;
   below when there is no room above (existing rules 1 and 2 and their
   clearance stay). The anchor is the word, not the caret, so a capsule does
   not travel with typing.
2. A capsule leaves the line it is about: it starts 2 px nearer the text and
   settles away from it (up when above, down when below), fading in over
   120 ms on `ease-enter`.
3. A capsule that is up is updated, not replaced: new text fades in over
   83 ms while the width goes to its new value over 167 ms on `ease-move`,
   left edge fixed. This covers preview → tag, preview → offer, preview text
   growing with the word.
4. Leaving: 120 ms on `ease-exit`, no travel. After Tab: 83 ms, because the
   word itself is now the feedback.
5. One thing arrives at a time; the only pair that starts together is the
   effect and the tag of the same fix (6.2), because they are one event.
6. Nothing at the cursor repeats, pulses or waits with motion.

**With Windows' "Show animations" off** (`SPI_GETCLIENTAREAANIMATION`,
already read): capsules and corner messages appear and disappear with no
fade and no travel, width changes at once, knobs and thumbs jump, the effect
is one still frame (6.3), the welcome window fades only (existing).

### 5.6 Scale

Every length is 96-dpi px × monitor dpi / 96 (existing `ui::px`). Fonts are
additionally multiplied by Windows' text size
(`HKCU\Software\Microsoft\Accessibility\TextScaleFactor`, 100–225; not read
today). Hairlines are 1 physical pixel at every dpi; the capsule edge is 1 px
up to 144 dpi and 2 px above.

## 6. Components

Sizes in 96-dpi px. States listed are: rest, hover, pressed, focus, disabled,
High Contrast, unless noted.

### 6.1 Capsule (the family; direction A, refined)

| | Small (tag) | Normal (preview, offer, notice) |
|---|---|---|
| Height | 24 | 30 |
| Padding left / right | 10 / 10 | 14 / 14 (6 after a key cap) |
| Text | 12.5 px 600 | 14 px 600 |
| Key cap | – | 18 high, radius 4, 11.5 px 600, 10 from the text |
| Leading icon | – | 13 px icon glyph, 8 before the text (lock, for a guarded field) |

Kinds and their edge: **offer** (ink edge, key cap): can be acted on.
**preview**, **tag**, **notice** (grey edge): information. Priority and
"one at a time" stay as in `offer_pill::overlay_priority`.

What changed against 2e4c831 and why (frames: before =
`target/scratch/overlay/chrome_detailed_offer_crop3x.png`,
`claude_detailed_effect_crop3x.png`, `chrome_normal_badge_crop3x.png`; after =
`target/scratch/ui/shots/typing_07…`, `typing_03…`, `typing_14…`, and both
side by side in `tokens_01_dark.png` / `tokens_02_light.png`):

| Parameter | Before | After | Why |
|---|---|---|---|
| Glow edge | accent `#60CDFF` at 0.9 on every capsule | ink at 0.9 on offers only; white at 0.36 on the rest | The ring now means something; cyan-on-dark glow removed (R9) |
| Glow shadow | 0.5, blur 7 | 0.30, soft 6 | It read as a sticker on white pages |
| Glass fill | 0.74 | 0.90 | With no blur behind, 0.74 lets page text show through the capsule's text (text contrast over a dark page 9.3 → 13.5) |
| Glass offer edge | black 0.16 | ink at 0.85 | Same meaning as Glow |
| Key cap | radius 6, even edge | radius 4, second pixel at the bottom | Reads as a key, not a small pill |
| Tag lifetime | 450 ms, dropped if a key follows within 150 ms | 6.2 | F2 |
| Replace | fade out, fade in | update in place (5.5 rule 3) | "things pop around the caret" |
| Enter direction | always rises | leaves the line it is about | Same gesture above and below |
| Sizes, clearance, placement | – | unchanged | Decided on 2026-11-15; tests exist |

### 6.2 Language tag

Shows `ไทย` or `EN` (the language the keyboard is now on), Small capsule.
New rule, replacing "wait for 150 ms of quiet, else drop":

- It is part of the fix event. It appears when the effect starts (about
  120 ms after the rewrite, so not on top of it), at the corrected word's
  start. Because that word is now behind the caret, typing on does not run
  into it.
- It is never dropped. It stays 600 ms from its first frame if keys keep
  coming, 1200 ms if they stop.
- When the preview is up (Detailed), the preview becomes the tag in place.
- When the layout is switched by RightType with no correction (field
  prediction, CapsLock tap), the same tag appears at the start of the word
  the caret is in, with the same times, and without the effect.
- Minimal shows no tag; the effect alone marks the event.
- The 150 ms quiet rule stays for the preview only (a preview is optional
  information; a language change is not).

### 6.3 Correction effect

A rare event (F1). One pass over the corrected word, then gone.

- It starts no sooner than 120 ms after the rewrite and eases in, so it is
  not a second flash on top of the app's own rewrite (F3). It does not hide
  the rewrite and nothing here claims it does.
- Recommended default: **Underline** (a 2 px ink stroke drawn left to right
  in 285 ms, held, faded by 950 ms): it is the proofreader's mark, it covers
  no glyph, and it is the clearest "this word" signal. Shine stays as a
  choice. Highlight gains an ease-in over its first tenth.
- Fade, Wipe and Grain cover the word with the box's colour: on top of a
  Chrome-style rewrite they add a blank. Recommendation: keep them out of the
  picker in Chrome-style boxes, or drop them (owner's call; PHASE1.md).
- A fix taken back plays the same effect in the text colour, not ink.
- Animation off: every style is one still frame, the marker behind the word
  at ink 0.30, held 600 ms, removed at once. (Today the still is each
  style's frame at 2/5 of its clock, which for Shine is a band of light
  stopped mid-word.)
- "None" is a choice in the same control.

### 6.4 Corner message (toast)

The capsule's larger sibling for things that are not about a word: mode, on
and off, pause, update, errors. Bottom right of the work area of the monitor
in use, 12 from the edges (existing).

- Width by content, 180–340; radius 8; padding 9 / 14; Body 14 / 23; up to
  three lines; a 16 px icon glyph at the left coloured by kind (ink:
  done and info; attention; danger). No coloured side bar.
- First line may be Body strong (what happened), second line regular (what
  now). A link-like action is ink, one at most.
- In: 250 ms `ease-enter`, 2 px. Out: 120 ms `ease-exit`.
- Stay: 1600 ms + 55 ms per character over 20, at most 6 s; problems stay
  until they are over. Everything is kept in Recent messages (existing), so
  nothing is lost to timing (WCAG 2.2.1 spirit), and raised as a UI
  Automation notification (existing `announce.rs`).

### 6.5 Settings window

- Size: rail `clamp(208, widest label + 64, 300)` + pane 552; height 700 or
  the work area if smaller; opens centred on the monitor under the pointer
  (existing). The pane scrolls; the rail does not.
- Rail on `bg`, pane on `surface`, one hairline between. No cards.
- Page: Title, then one **state line** in ink (what RightType is doing now,
  in a sentence; `text2` when off), then sections.
- Section: Caption 600 label in `text2`, 4, a hairline, rows.

### 6.6 Row

| Part | Spec |
|---|---|
| Layout | Text column (flexible) + control (its own width), 20 apart, centred vertically; minimum height 56 |
| Title / description | Body in `text` / Caption in `text2`; both wrap |
| "More" | An ink text button after the description; expands a Caption paragraph under it (2 px `hairline` bar at its left). Replaces the "i" popover: nothing to aim at, nothing floating, readable by a screen reader in order |
| Stacked | When the control is wider than 46 % of the row, it goes under the text, left-aligned, 8 below |
| Whole-row target | A row whose control is a switch is one target (it is one check box today; keep) |
| States | hover: title in ink (pointer rows only); focus: 2 px ink ring, 2 outside the row; disabled: `disabled` text, control at rest; warning: `attention-fill` behind the row, title in `attention` 600, radius 4, High Contrast 2 px outline |

### 6.7 Switch

40 × 20 track, 12 knob (14 would crowd the 1 px outline). Off: 1 px `border`
outline, `border` knob at left. On: `ink` fill, `on-ink` knob at right. The
word เปิด / ปิด (On / Off) in Caption `text2` before it, so state is not
colour alone. Knob travels 20 px in 167 ms `ease-move`; colours 83 ms linear.
Hover: outline and knob one step toward `text`. Pressed: knob 14 wide.
Disabled: `disabled` outline and knob. Target: the whole row (≥ 56 high);
alone, the control plus its word is ≥ 24 high.

### 6.8 Segmented control

Track `seg-track` (light `#ECEAE5`, dark `#141416`) with a 1 px `hairline`
outline, radius 6, 2 padding; options 28 high (40 for the mode picker),
min width 44, 12 padding, Caption (Body for the mode picker). Selected: thumb
`surface` (dark `#34343A`) with a hairline outline, text 600 in `text`.
Thumb slides in 167 ms `ease-move`. Keyboard: one tab stop, arrows move and
select (they are radio buttons today; keep). High Contrast: thumb Highlight,
text HighlightText. Two to four options; five or more become a list button.

### 6.9 Buttons, key cap, list button

- Button: 32 high, 14 padding, radius 4, 1 px `border`, `surface` fill;
  hover `hover`. Primary: `ink` fill, `on-ink` text 600; one per window at
  most. Quiet: no outline, ink text; hover `wash`.
- Key cap: 22 high, min 24 wide, 7 padding, radius 4, 1 px `border` with
  2 px at the bottom, Micro. `+` between caps in `text2`.
- List button (the effect picker): a button with a chevron; opens a real
  menu (the tray's menu code) with the choices and plays the choice once in
  the strip. In the prototype a press steps to the next one.

### 6.10 Navigation

Items 36 high, 12 padding, radius 4, icon glyph 16 + 12 gap + Body. Selected:
`text` 600 and a 3 × 16 ink bar at the left that slides to the new item in
167 ms `ease-move` (existing `motion::slide`, 110 → 167). Hover: `hover` fill.
No fill for selected. Three groups separated by 10 px of space, no group
titles: typing (General, Keyboard, Hotkeys), your things (Learned words,
Snippets, Ignored apps), the rest (Tools, Recent messages, Privacy, Support).
Bottom of the rail: interface language (segment) and version (Caption).

### 6.11 Table

The list view stays a real `SysListView32`. Header: Caption 600 `text2` on
`surface`, a hairline under it, no vertical lines. Row height
`round(14 × 1.65) + 12` = 35. Selected row: `wash` fill, `text`; with focus,
a 2 px ink bar at the left edge. Hover `hover`. Empty state: one Caption line
centred in the table area, `text2`, saying what will appear here. High
Contrast: Highlight / HighlightText (system default).

### 6.12 Dialog

Only for a choice that changes something outside RightType (the Windows
language-switch key) or cannot be undone (clear all learned words). 360–440
wide, radius 8, `surface`, Elevation 2 (2 px edge in High Contrast), padding
24. Title Subtitle: the question. Body: one or two sentences saying what will
change and for whom. Buttons right-aligned: the action named by its verb
(primary), then Cancel; never OK / Yes / No. Enter is the primary only when
the action is safe; Esc cancels. In: 250 ms opacity. No dimming of the
Settings window behind (it is small; a dim adds a second flash).

- EN: **Change Windows' language key to Alt+Shift?** / This changes it for
  every app on this PC. You can change it back in Windows Settings.
  `Change it` `Cancel`
- TH: **เปลี่ยนปุ่มสลับภาษาของ Windows เป็น Alt+Shift ไหม** / มีผลกับทุกแอปใน
  เครื่องนี้ เปลี่ยนกลับได้ที่การตั้งค่าของ Windows `เปลี่ยน` `ยกเลิก`

### 6.13 Onboarding step

One window 440 wide, radius 8, padding 22 / 24. "1 / 3" in Micro `text2` (no
dots). Display headline (two lines at most in Thai), Body paragraph in
`text2`, the try field (app-like text, 17 px, on `bg` with a `border`
outline), a one-line result in ink Caption, then one primary and one quiet
button. Steps: (1) try a fix, (2) take it back with Shift+Backspace,
(3) where it lives (the tray) and how to switch it off. A step ends itself
when the user does the thing. Step change: content fades 83 ms out, 167 ms
in; the window does not resize between steps (height is the tallest step).
On finish the existing flight to the tray icon stays.

### 6.14 Tray menu and icon

The menu is the system's own popup menu (it must be: it is read by screen
readers and themed by Windows). Order: state line (disabled item: "Auto ·
on"), Pause ▸, In this app ▸, mode radio items, separator, Fix text…,
Settings…, Hotkeys & help…, separator, Quit. Seven to nine top-level items;
Statistics, Tour and Save a problem report move under Settings/Help.
Icon states: on (ink mark), off and paused (the mark at 45 %, plus a pause
glyph when paused), problem (attention glyph). Tooltip: "RightType · Auto",
"RightType · หยุดชั่วคราว ถึง 14:32".

## 7. Layout system

The rule that replaces `KB_SWITCH_Y = KB_TYPING_Y + 6 * KB_ROW_H + 8 + 56`.

**A page is a stack. Nothing has a Y that somebody typed.**

```
Page    = Stack(children, width)
Section = label + rule + [Row]
Row     = text column (title, description, more) | control
```

1. *Measure.* For a given width, dpi and text scale, every node reports its
   height. Text is measured with the real font (`DrawTextW` with
   `DT_CALCRECT | DT_WORDBREAK`, the existing `ui::measure`); a control
   reports its intrinsic size (a segment: sum of its measured labels plus
   padding; a switch: fixed plus its measured word).
2. *Decide.* A row puts its control beside the text unless the control is
   wider than 46 % of the row; then it stacks it under. Row height =
   `max(56, 11 + title + description + 12)` or, stacked,
   `11 + text + 8 + control + 12`.
3. *Place.* The stack walks top to bottom adding gaps from 5.3 and hands each
   control its rectangle. Child windows move in one `DeferWindowPos` batch.
   The painter draws hairlines from the same placements. The page's height is
   the stack's result (`set_page_height` is no longer typed in).
4. *Again* when any input changes: `WM_DPICHANGED`, language switch, Windows
   text size (`WM_SETTINGCHANGE`), a row's "More" opening, the window's width.

Shape in Rust (phase 2, in `src/ui.rs` or a new `src/layout.rs`):

```rust
pub enum Item { Title(T), State(String), Section(T), Row(RowSpec), Custom { id: u16, height: i32 }, Gap(i32) }
pub struct RowSpec { pub title: u16, pub sub: Option<u16>, pub more: Option<u16>, pub control: Option<u16> }
pub struct Placed { pub id: u16, pub rc: (i32, i32, i32, i32) }  // 96-dpi units
/// Pure: `measure(id, width) -> (w, h)` is injected, so tests need no window.
pub fn layout(items: &[Item], width: i32, measure: &dyn Fn(u16, i32) -> (i32, i32)) -> (Vec<Placed>, Vec<i32> /* rules */, i32 /* height */);
```

Tests (pure): a longer description makes its row taller and pushes the rest;
a wide control stacks; nothing overlaps; nothing is wider than the page; the
height equals the last bottom plus padding; the same input gives the same
output.

How pages scale: with dpi, everything multiplies (existing). With text size,
only text and what is measured from it grow; at 200 % in Thai most segmented
rows stack and the rail grows to its 300 limit (seen in the prototype:
`shots/settings_08…`, `settings_09…`). With long Thai strings, titles wrap to
two lines instead of being clipped (today "Feedback level"'s description is
cut at "Adds the language tag. Press for" and the `Ctrl` key cap of the
sentence row is clipped: `shots/before_settings_general_dark_scrolled.png`).

Not verified: that `DrawTextW` with `DT_WORDBREAK` breaks Thai between words
in this process (it should, through Uniscribe; it breaks at spaces for
certain). Phase 2 step 1 tests this first; if it does not, descriptions break
at spaces and at ZWSP hints inserted in the strings.

## 8. Accessibility checklist

- [ ] Every text pair ≥ 4.5:1, every control outline and state mark ≥ 3:1
      (tables in 5.1; a unit test recomputes them from the palette).
- [ ] State never by colour alone: switch has its word, selected nav has
      weight and a bar, a warning has an icon or the word itself.
- [ ] Targets ≥ 24 × 24; rows are whole targets; "More" is ≥ 24 high.
- [ ] Focus always visible: 2 px ink ring, 2 px away, 3:1 against both
      `bg` and `surface`; never hidden by the scrolled pane
      (`scroll_into_view` exists).
- [ ] Keyboard: Tab order follows the stack; arrows inside a segment and the
      rail; Space toggles; Enter presses; Esc closes popover, dialog, palette.
- [ ] Names and roles: real Win32 controls (existing). "More" is a button
      with expanded/collapsed state; the state line is read when it changes.
- [ ] Corner messages are announced (existing `announce.rs`,
      `UiaRaiseNotificationEvent`, Windows 10 1709+). Tags and previews are
      not announced (too frequent); a fix is announced as "Fixed: {word}"
      (existing `SayFixed`) only when a UI Automation client is listening.
- [ ] Nothing important is lost to time: Recent messages keeps the last 50.
- [ ] Animation off gives a still equivalent for every moving thing (5.5).
- [ ] Nothing flashes more than once; the effect is a single pass.
- [ ] High Contrast: system colours only, 2 px edges on capsule, toast,
      dialog, popover; no shadow, no alpha fills; test in all four built-in
      themes.
- [ ] Text size 100–225 % and dpi 96–288: no clipped Thai mark, no
      overlap, everything reachable by scrolling.
- [ ] Thai: tone marks and upper vowels never clipped (test string
      `ผู้ใหญ่ ญี่ปุ่น ฐิติ ฏู ปิ่น น้ำ กู้` in every style).
- [ ] Overlays never take focus and never appear over a password field
      unless asked (existing).

## 9. What the prototype shows that GDI cannot do as-is

| Thing | In the prototype | With the current toolkit | Cost | Recommendation |
|---|---|---|---|---|
| Blur behind Glass | Not used (drawn as a plain tint on purpose) | A layered window cannot blur what is behind it. Real Acrylic needs DirectComposition with a backdrop brush, or the undocumented composition attribute | A new rendering path and several MB at idle; or an unsupported API | Drop. Glass is an honest tint at 0.90 |
| Per-pixel alpha, soft shadow, 1 px edges | Yes | Already done (`UpdateLayeredWindow`, the SDF in `offer_pill::compose`) | none | Do |
| Capsule changing width in place | 167 ms, text fading in | Recompose the bitmap each frame (about 10 frames, ~10 k pixels each) and draw two glyph masks | One day; CPU only while it runs | Do |
| Spring or overshoot | None by principle | – | – | Drop |
| Sub-pixel 2 px travel | Smooth in a browser | A window moves by whole pixels: at 96 dpi three positions | none | Approximate (the fade masks it; it is what ships today) |
| Switch knob and segment thumb sliding | 167 ms | Owner-drawn controls: a timer and `InvalidateRect` per control (as `motion::slide` does for the palette) | Half a day each | Do |
| Row "More" opening | Instant in the prototype too | Animating height would move child windows every frame and flicker | – | Approximate: open at once (this is the spec) |
| Page change | Instant in the prototype too | A cross-fade of child windows needs off-screen composition of every control | Days, fragile | Drop |
| Mica window base | Not used | Needs the frame extended and alpha-correct painting; GDI text does not write alpha | High, fragile | Drop: flat `bg` |
| Line height by number | CSS `line-height: 1.65` | `DrawText` uses the font's own line, which *is* 1.65 for this font | none | Do (the scale is built on it) |
| Text rendering | DirectWrite, greyscale | GDI ClearType: slightly heavier stems, hinted; Thai shaping by Uniscribe is fine | none | Accept; judge type in the real window, not the browser |
| The effect over the word | Same per-pixel formulas as `compose_effect_frame` | Already shipped | none | Do |
| Focus ring outside a control | CSS outline | Drawn by the parent's painter around the child's rectangle | Half a day | Do |
| 60 fps | Browser frame clock | `WM_TIMER` at ~15.6 ms, can slip; frames are computed from elapsed time (existing) | none | Accept: ≤ 167 ms is about 10 frames |
| Text scale 100–225 % | Slider | Read `TextScaleFactor`, multiply font sizes, re-run layout | Half a day once layout exists | Do |
| Hiding the app's text rewrite | Not shown, not claimed | An overlay cannot hide what the app draws under it without covering the user's text | – | Not a UI job (F3) |

## 10. Migration plan (phase 2)

Order is by dependency; each step builds and passes
`cargo test --features winos` alone. Days are focused working days for one
person and are estimates, not measurements.

| # | Step | Files | Risk | Est. |
|---|---|---|---|---|
| 1 | Tokens: palette roles (5.1) and a contrast test; type scale with measured lines; `motion::bezier` and the five durations; text-scale read | `src/ui.rs` (Palette, Fonts), `src/motion.rs`, new tests | Low. Colour and metric change everywhere at once: look at every window | 1.5 d |
| 2 | Layout: pure `layout()` with tests; `Surface::relayout` using it; verify Thai word-break in `DrawText` | `src/ui.rs` or new `src/layout.rs`, `tests/` | Medium: the base of everything after | 2 d |
| 3 | Controls: row without icon tile, "More" expander (replaces info popover), switch with its word, segment thumb, key cap, list button, focus ring, warning row | `src/ui.rs` (Kind, paint paths) | Medium: custom draw paths are long (`ui.rs` 2000–2500) | 2.5 d |
| 4 | Settings General and Keyboard on the stack; state line; new strings | `src/settings.rs` (lines ~530–1250), `src/i18n.rs` | Medium: 3 700 lines of hand layout; do page by page, keep ids | 2 d |
| 5 | Remaining pages (Hotkeys, Learned, Snippets, Apps, Tools, Recent, Privacy, Support), table style | `src/settings.rs`, `src/ui.rs` (table) | Low to medium; Support has the QR drawing | 2.5 d |
| 6 | Capsule refinements: edges by kind, shadow, Glass 0.90, key cap; update in place; enter direction; one ink | `src/offer_pill.rs`, `src/overlay.rs`, `src/liquid_ink.rs` (accent), `tests/test_offer_pill.rs` | Medium: overlay timing is shared with the engine agents; touch only drawing and the show/replace path | 2 d |
| 7 | Tag rule (6.2) and effect start/ease-in/still frame (6.3) | `src/overlay.rs`, `src/offer_pill.rs` (`waits_for_quiet`), `src/liquid_ink.rs`; the call site in `src/hook.rs` is owned by another agent: coordinate | Medium to high: behaviour, needs the real-app capture | 1.5 d |
| 8 | Corner message: shape, kinds, timing, copy | `src/overlay.rs`, `src/notice.rs`, `src/i18n.rs` | Low | 1 d |
| 9 | Onboarding, dialog, palette and fixer on the tokens; tray menu order and icon states | `src/onboard.rs`, `src/palette.rs`, `src/fixer.rs`, `src/tray.rs`, `src/dock.rs` | Low to medium | 2 d |
| 10 | Passes: High Contrast (four themes), dpi 96/144/192/288, text 100/150/225 %, Narrator, animation off; screenshots into `docs/img` | all of the above | Finds things | 1.5 d |

About 18.5 days. Steps 1–4 (7.5 days) give the owner a real General and
Keyboard page to judge before the rest is spent. Steps 6–7 are independent of
2–5 and can go first if the cursor matters more than Settings.

## 11. Revision 2 (2026-11-17): what overrides the sections above

After the owner's review and an independent critique. Where this section and
an earlier one disagree, this section holds. The prototype source in
`docs/superpowers/prototypes/2026-11-16-ui/` is the reference.

- **Capsule colour (overrides 5.1, 6.1, 6.4).** One neutral in every theme:
  `#5C5B63`, white text. Solid (config `glow`): alpha .94, edge
  `rgba(255,255,255,.36)`, shadow `0 2px 6px rgba(0,0,0,.22)`. Sheer (config
  `glass`): alpha .86, edge `rgba(255,255,255,.55)`, no shadow. Offers: a
  1.5 px `#C9D1FF` edge. Key cap inside: `rgba(255,255,255,.16)` fill, 1 px
  `rgba(255,255,255,.5)` edge, radius 4. Text on a white app 5.76:1 (Solid),
  4.76:1 (Sheer); on `#1E1E1E` 7.13:1 and 7.72:1. Against a dark app the body
  is 2.3:1, so the light edge (about 5:1) carries the outline. The corner
  message uses the same neutral at .96; its link is white and underlined.
- **Placement (overrides 6.1, 6.2).** Under the line, at the start of the
  word, 6 px gap. No room under in the work area: beside the cursor on the
  same line, 14 px after it. Above only if neither fits. When the cursor
  reaches the capsule's rectangle (8 px margin) it leaves in 83 ms.
- **Type (overrides 5.2).** Five sizes: 12, 13, 14, 16, 22. Body line 1.65,
  headings 1.3. Display 28 is retired.
- **Shape (overrides 5.4).** 4 for controls, 8 for surfaces, a pill for
  capsules only. The switch track stays round (stated exception).
- **Row (overrides 6.6, 7).** Text left; control in a fixed right column of
  240 px × text scale, right-aligned, on the title's line; a figure, when
  there is one, on its own line under both. A page stacks all its rows
  together when the text column would be under 230 px. A click on the row does
  nothing; only the control acts. Keys are never set inside a description.
- **Segmented control (overrides 6.8).** One 4 px box with a 1 px border; the
  thumb fills its segment and carries a 2 px ink bar at the foot.
- **List button (overrides 6.9).** A real menu: button, list under it, a tick
  on the choice; arrows, Enter or Space, Esc, click outside.
- **Navigation (overrides 6.10).** Eight pages under four labelled headings
  (Typing, Keys, Words and apps, About). Icons are 16 px at every text size.
- **New: figure.** A centred band (`bg` fill, radius 8). Cells have a 12 px
  label over 16 px content and an optional 12 px note. An arrow means
  "becomes" and may carry the key that causes it. Boxed cells are the states
  of one setting; the chosen one has an ink border and "chosen" in its label.
  States wrap as a group. No state is ever shown by lowering opacity.
- **New: hold to see the other tone.** Previews show one tone. A small button
  swaps it while held (pointer down / up; Space down / up); Enter or a short
  click keeps it. Hidden in High Contrast.
- **New: Advanced.** A fold at the foot of a page, closed by default, with a
  count of what is inside. Target: at most seven visible controls per page.

## 12. Revision 3 (2026-11-24): Final owner decisions

Where this section disagrees with Sections 1–11, this section governs Phase 2.

- **Accent theme (curated templates + OKLCH formula).** Default stays RightType Indigo (`คราม`, `#2F45B5` light / `#AAB8FF` dark). Add curated accent templates (`Indigo`, `Teal`, `Forest`, `Amber`, `Crimson`, `Plum`) plus `System` (maps Windows accent colour's OKLCH hue into the same contrast-guaranteed formula). Arbitrary unvalidated hex pickers are forbidden; every template must satisfy WCAG 2.2 >= 4.5:1 on both Light and Dark (enforced by unit tests).
- **Correction effects (Stable vs Lab).** Default changes from `Shine` to `Underline`. The effect picker groups effects into **Stable** (`Underline`, `Highlight`, `Shine`, `None`) and **Lab / Experimental** (`Grain` dithering, `Fade`, `Wipe`, `Chip`) so artistic/experimental overwrite effects stay available under Lab for users who enjoy them without presenting them as flicker-free in Chromium boxes.
- **Thai typography (Looped body + Loopless headings).** Bundle `IBM Plex Sans Thai Looped` (Regular 400 + SemiBold 600, SIL OFL 1.1) for body text, descriptions, controls, and capsules; keep `IBM Plex Sans Thai` (Loopless SemiBold 600) for headings (`Title 22`, `Subtitle 16`, onboarding headline).
- **Concentric corner-radius system (overrides Section 11 Shape).** Eliminate the visual clash between full-pill capsules and square 4 px key caps. Use concentric radii (`r_inner = r_outer - padding`):
  - Floating normal capsule: `10 px` (`height ~30 px`), nested key cap at `5 px` padding: `5 px`.
  - Small capsule tag (`ไทย`/`EN`, `height ~24 px`, no nested key cap): `7 px`.
  - Windows, dialogs, popovers, corner messages, figures: `8 px`.
  - In-page controls (buttons, inputs, nav items, segmented outer track, Settings key caps, warning rows): `6 px`; inner segmented thumb (`2 px` padding): `4 px`.
  - Switch track: stays pill (`height / 2`) as stated OS checkbox-distinction exception.
- **Language tag rule.** Never dropped (`waits_for_quiet(LanguageTag) == false`); 600 ms while typing continues, 1200 ms on pause; anchored to corrected word. Keep 150 ms quiet rule for `Preview` only.
- **Capsule style & placement.** Keep both `Solid` (`glow`, `#5C5B63` @ 0.94 + shadow) and `Sheer` (`glass`, `#5C5B63` @ 0.86 + brighter edge, no shadow), white text, accent-derived `offer_edge` (`#C9D1FF` for Indigo). Placement: under line at word start (`6 px` gap) -> beside cursor (`14 px` after) -> above last; clamped inside monitor work area on all 4 edges; leaves in `83 ms` when cursor approaches within `8 px`.
- **Plainer 8-page Settings & Resizable window.** Adopt Fable's Rev 2 8-page structure under 4 headings (`Typing`, `Keys`, `Words and apps`, `About`), no cards, no row icon tiles, inline `More` expander, visual figures, `Advanced` folds, live single-tone preview with hold-to-flip button. Window is **resizable / responsive** (`WS_THICKFRAME` / `WM_SIZE` / `WM_DPICHANGED` / `WM_SETTINGCHANGE`), default ~820–840 px, sensible min-width, auto-stacks rows when text column < 230 px, clamps content max-width (~680–720 px) on wide windows.
- **Tray menu.** Keep top-level ~8 items; move Statistics, Tour, and Save a problem report one level down.
- **Copy & trimmed Moments 02 & 08.** Tagline `"พิมพ์ไปเลย ไม่ต้องคอยดูภาษา"` / `"Type without watching the language"`. Moment 02 trimmed to `ย้อนคำ` + `[Shift+Backspace]` / `Undo` + `[Shift+Backspace]`. Moment 08 (password field) shows essential status only (`🔒 ไทย` / `🔒 EN · CAPS` via `pwhint`, or `🔒 ไม่แก้ที่นี่` / `🔒 Off here` when explicitly triggered by hotkey).
