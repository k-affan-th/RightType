#!/bin/bash
# UNTESTED (never run on a Mac). Walks the tester through the RightType Mac probe and writes
# ~/Desktop/righttype-report-<tester>-<yyyymmdd>.json. Contract: docs/MAC_TEST_PLAN.md
# Needs only what macOS + Xcode Command Line Tools ship (bash 3.2, swift, python3, plutil).
set -u
DIR="$(cd "$(dirname "$0")" && pwd)"
WORK="$HOME/.rt-probe-work"
LINES="$WORK/lines.txt"
DONE="$WORK/done.txt"

say() { printf '%s\n' "$*"; }
die() { say "$*"; exit 1; }

[ "$(uname)" = "Darwin" ] || die "สคริปต์นี้ใช้บน macOS เท่านั้น"
command -v swift >/dev/null 2>&1 || die "ไม่พบ swift: ติดตั้งก่อนด้วยคำสั่ง xcode-select --install แล้วรันใหม่"
command -v python3 >/dev/null 2>&1 || die "ไม่พบ python3: ติดตั้ง Command Line Tools ด้วย xcode-select --install แล้วรันใหม่"

mkdir -p "$WORK"; touch "$LINES" "$DONE"

# ---- helpers -------------------------------------------------------------
ANS=""; CH=""; NOTE=""
ask_yns() { # $1 question -> ANS = y | n | s
  while true; do
    printf '%s [y/n/s=ข้าม]: ' "$1"; read -r ANS || ANS="s"
    case "$ANS" in y|n|s) return ;; esac
  done
}
ask_choice() { # $1 question, $2 max -> CH = 1..max or s
  while true; do
    printf '%s [1-%s/s=ข้าม]: ' "$1" "$2"; read -r CH || CH="s"
    [ "$CH" = "s" ] && return
    case "$CH" in [1-9]) [ "$CH" -le "$2" ] && return ;; esac
  done
}
ask_note() { printf 'โน้ตสั้นๆ ไม่เกิน 200 ตัวอักษร (Enter = ไม่มี): '; read -r NOTE || NOTE=""; NOTE="${NOTE:0:200}"; }
pause() { printf '%s (กด Enter) ' "$1"; read -r _ || true; }

emit() { # id status observed [app] [notes]  -> appends a RESULT line
  python3 -c '
import json, sys
a = sys.argv
o = {"id": a[1], "status": a[2], "observed": a[3], "metrics": {}}
if len(a) > 4 and a[4]: o["app"] = a[4]
if len(a) > 5 and a[5]: o["notes"] = a[5][:200]
print("RESULT " + json.dumps(o, ensure_ascii=False))' "$@" >> "$LINES"
}

run_step() { # name cmd... : runs once, remembers success so a restart can resume
  local name="$1"; shift
  if grep -qx "$name" "$DONE" 2>/dev/null; then say "(ข้าม $name: ทำแล้วในรอบก่อน)"; return 0; fi
  "$@" 2>&1 | tee -a "$LINES"
  local rc="${PIPESTATUS[0]}"
  if [ "$rc" -eq 0 ]; then
    echo "$name" >> "$DONE"
  else
    say "ขั้นตอน $name ไม่สำเร็จ (รหัส $rc) ข้ามไป"
    # assemble.py reads this to say in the report that the step died, and how (137 = killed).
    echo "CRASH $name rc=$rc" >> "$LINES"
  fi
  return 0
}
swiftrun() { swift "$DIR/$1" "${@:2}"; }

# ---- permission gate -----------------------------------------------------
# The probe steps need the terminal to hold Accessibility and/or Input Monitoring. Without them
# the step records nothing useful (a whole report was lost that way), so check first and tell the
# tester exactly what to switch on, instead of letting the step fail silently.
AX=""; IM=""
read_perms() { # sets AX / IM to 1, 0, or empty when the check itself could not run
  local out; out="$(swift "$DIR/preflight.swift" 2>/dev/null | grep '^PREFLIGHT ')"
  AX="$(printf '%s' "$out" | sed -n 's/.*ax=\([01]\).*/\1/p')"
  IM="$(printf '%s' "$out" | sed -n 's/.*im=\([01]\).*/\1/p')"
}
onoff() { case "$1" in 1) printf 'เปิดอยู่' ;; x) printf 'อะไรก็ได้' ;; *) printf 'ปิดอยู่' ;; esac; }
need_state() { # label wantAX wantIM ids... : 0 = go ahead, 1 = tester gave up (ids recorded as skip)
  local label="$1" wa="$2" wi="$3"; shift 3
  local a
  while true; do
    read_perms
    if [ -z "$AX" ] || [ -z "$IM" ]; then say "(ตรวจสิทธิ์อัตโนมัติไม่ได้ เดินหน้าต่อโดยไม่ตรวจ)"; return 0; fi
    # "x" = this permission does not matter for the step
    if { [ "$wa" = "x" ] || [ "$AX" = "$wa" ]; } && { [ "$wi" = "x" ] || [ "$IM" = "$wi" ]; }; then return 0; fi
    say ""
    say "ข้อ $label ต้องตั้งสิทธิ์ของเทอร์มินัลเป็น: Accessibility=$(onoff "$wa") Input Monitoring=$(onoff "$wi")"
    say "ตอนนี้เป็น:                                  Accessibility=$(onoff "$AX") Input Monitoring=$(onoff "$IM")"
    say "System Settings > Privacy & Security เปิดให้แล้ว: ปรับสวิตช์ของเทอร์มินัลที่ใช้รันสคริปต์นี้ (ถ้าไม่เห็นในรายการให้กด + เพิ่ม)"
    say "ถ้ามีข้อความ Quit & Reopen ให้เปิดเทอร์มินัลใหม่แล้วรัน ./run.sh อีกครั้ง มันจำสิ่งที่ทำไปแล้ว"
    open "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility" >/dev/null 2>&1 || true
    open "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent" >/dev/null 2>&1 || true
    printf 'ปรับแล้วกด Enter เพื่อตรวจใหม่ | s = ข้ามข้อนี้ | f = ทำต่อทั้งที่ยังไม่ตรง (ถ้าตั้งถูกแล้วแต่เครื่องยังรายงานเก่า): '
    read -r a || a="s"
    case "$a" in
      s) for i in "$@"; do emit "$i" skip "skipped by tester: permissions not as required (ax=$AX im=$IM, wanted ax=$wa im=$wi)"; done; return 1 ;;
      f) return 0 ;;
    esac
  done
}
pending() { # 0 if any of the step names is not done yet
  local n; for n in "$@"; do grep -qx "$n" "$DONE" 2>/dev/null || return 0; done; return 1
}
openapp() { open -a "$1" >/dev/null 2>&1 || say "(เปิด $1 อัตโนมัติไม่ได้ เปิดเองก่อนนะ)"; }

# GATE_AX=1 GATE_IM=1 GATE_IDS="T1" maybe "question" NAME cmd...
# asks the tester, checks the permissions, then runs. Without GATE_AX there is no check.
maybe() { # $1 question $2 step name, rest = command
  local q="$1" name="$2"; shift 2
  if grep -qx "$name" "$DONE" 2>/dev/null; then say "(ข้าม $name: ทำแล้ว)"; return 0; fi
  ask_yns "$q"; [ "$ANS" = "y" ] || return 0
  if [ -n "${GATE_AX:-}" ]; then
    # shellcheck disable=SC2086
    need_state "$name" "$GATE_AX" "$GATE_IM" $GATE_IDS || return 0
  fi
  run_step "$name" "$@"
}

# ---- intro ---------------------------------------------------------------
say "RightType Mac probe (ยังไม่เคยรันบน Mac จริง ถ้ามีอะไรแปลก จดโน้ตไว้ได้)"
say "ความเป็นส่วนตัว: เครื่องมือพิมพ์เฉพาะข้อความตัวอย่าง และแค่นับจำนวนปุ่มที่คุณกด ไม่บันทึกว่ากดอะไร ไม่มีเครือข่าย"
say "ไฟล์รายงานอยู่บน Desktop คุณเปิดอ่านได้ก่อนส่ง และเป็นคนส่งเอง"
say ""
if [ -s "$WORK/tester.txt" ]; then
  TESTER="$(cat "$WORK/tester.txt")"; say "ต่อจากรอบก่อน ผู้ทดสอบ: $TESTER (ลบโฟลเดอร์ $WORK ถ้าอยากเริ่มใหม่)"
else
  printf 'ชื่อเล่นของคุณ (ภาษาอังกฤษ/ตัวเลข ไม่มีเว้นวรรค): '; read -r TESTER
  TESTER="$(printf '%s' "$TESTER" | tr -cd 'A-Za-z0-9_-')"; [ -n "$TESTER" ] || TESTER="anon"
  echo "$TESTER" > "$WORK/tester.txt"
fi

OSV="$(sw_vers -productVersion 2>/dev/null)"; BLD="$(sw_vers -buildVersion 2>/dev/null)"; ARCH="$(uname -m)"
CHIP="$(sysctl -n machdep.cpu.brand_string 2>/dev/null)"
LANGS="$(defaults read -g AppleLanguages 2>/dev/null | tr '\n' ' ' | tr -d '()\042' | tr -s ' ')"
say "M1: macOS $OSV ($BLD) $ARCH $CHIP ภาษา $LANGS"
say "ถ้า Terminal ปิดตัวเองตอนเปลี่ยนสิทธิ์ (Quit & Reopen) ให้เปิดใหม่แล้วรัน ./run.sh อีกครั้ง มันจะทำต่อจากเดิม"
say "เมื่อต้องให้สิทธิ์ ให้ให้กับแอปเทอร์มินัลที่คุณใช้รันสคริปต์นี้ (Terminal หรือ iTerm ฯลฯ) ห้ามให้เกินที่สคริปต์บอก"

# ---- P: permissions ------------------------------------------------------
say ""; say "=== กลุ่ม P: สิทธิ์ ==="
say "P1: ต้องปิดสิทธิ์ทั้งสองของเทอร์มินัลก่อน (System Settings > Privacy & Security > Accessibility และ Input Monitoring ปิดสวิตช์หรือกด − ถ้ามี)"
GATE_AX=0 GATE_IM=0 GATE_IDS="P1" maybe "พร้อมทำ P1 (ไม่มีสิทธิ์ใดเลย)?" P1 swiftrun perm_tap.swift P1
say "P2: เปิดเฉพาะ Accessibility ให้เทอร์มินัล (ปิด Input Monitoring)"
GATE_AX=1 GATE_IM=0 GATE_IDS="P2" maybe "พร้อมทำ P2?" P2 swiftrun perm_tap.swift P2
say "P3: ปิด Accessibility แล้วเปิดเฉพาะ Input Monitoring"
GATE_AX=0 GATE_IM=1 GATE_IDS="P3" maybe "พร้อมทำ P3?" P3 swiftrun perm_tap.swift P3
say "P4: เปิดทั้ง Accessibility และ Input Monitoring (ข้อต่อๆ ไปต้องใช้ทั้งสอง)"
GATE_AX=1 GATE_IM=1 GATE_IDS="P4" maybe "พร้อมทำ P4?" P4 swiftrun perm_tap.swift P4
say "P5/P6: ถอนสิทธิ์ขณะ tap ทำงาน แล้วให้คืน (ถ้าไม่สบายใจ ข้ามได้)"
GATE_AX=1 GATE_IM=1 GATE_IDS="P5 P6" maybe "ทำ P5/P6?" P56 swiftrun perm_tap.swift P56

# ---- T: tap robustness ---------------------------------------------------
say ""; say "=== กลุ่ม T: ความทนของ tap (ต้องมีสิทธิ์ทั้งสอง) ==="
GATE_AX=1 GATE_IM=1 GATE_IDS="T1" maybe "ทำ T1 (หน่วง callback ตั้งใจ)?" T1 swiftrun tap_robust.swift T1
GATE_AX=1 GATE_IM=1 GATE_IDS="T4" maybe "ทำ T4 (กด 200 ปุ่ม วัดเวลา callback)?" T4 swiftrun tap_robust.swift T4
GATE_AX=1 GATE_IM=1 GATE_IDS="T2" maybe "ทำ T2 (หลับ-ตื่น)?" T2 swiftrun tap_robust.swift T2
GATE_AX=1 GATE_IM=1 GATE_IDS="T3" maybe "ทำ T3 (ล็อกจอ-ปลดล็อก)?" T3 swiftrun tap_robust.swift T3

# ---- S: secure input -----------------------------------------------------
say ""; say "=== กลุ่ม S: Secure Input (ใช้ Safari และรหัสปลอมที่เครื่องมือกำหนด ห้ามใช้รหัสจริง) ==="
GATE_AX=1 GATE_IM=1 GATE_IDS="S1 S3" maybe "ทำ S1/S3 (ช่องรหัสผ่านใน Safari)?" S1 swiftrun secure_input.swift S1
GATE_AX=1 GATE_IM=1 GATE_IDS="S2" maybe "ทำ S2 (Terminal Secure Keyboard Entry)?" S2 swiftrun secure_input.swift S2
maybe "ทำ S4 (สลับ input source ขณะ Secure Input)?" S4 swiftrun secure_input.swift S4

# ---- K: keyboards --------------------------------------------------------
say ""; say "=== กลุ่ม K: แป้นพิมพ์ ==="
maybe "ทำ K1/K2?" K swiftrun keyboards.swift

# ---- W: Thai injection ---------------------------------------------------
say ""; say "=== กลุ่ม W: ยิงข้อความไทยเข้าแอป ==="
say "ทุกแอปที่ทดสอบ: เปิดแอปไว้ก่อน เตรียมช่องพิมพ์ว่างๆ ในแต่ละแอปจะมีนับถอยหลัง 8 วินาทีให้คลิกช่อง"
cat > "$WORK/textarea.html" <<'HTML'
<!doctype html><meta charset="utf-8"><title>RightType probe</title>
<p>Click the box, then wait for the tool.</p><textarea rows="8" cols="60"></textarea>
HTML
cat > "$WORK/password.html" <<'HTML'
<!doctype html><meta charset="utf-8"><title>RightType probe</title>
<p>FAKE password box. Type letters only to test.</p><input type="password" size="30">
HTML
# Posting synthetic keys needs Accessibility only. The helper opens the app first so it, not the
# terminal, is frontmost when the countdown ends (the earlier report lost W2-W5 to "terminal frontmost").
w_step() { openapp "$1"; swiftrun inject_thai.swift "$2" "$3"; }
GATE_AX=1 GATE_IM=x GATE_IDS="W1" maybe "ทำ W1 ใน TextEdit?" W1-TextEdit w_step TextEdit W1 "TextEdit"
GATE_AX=1 GATE_IM=x GATE_IDS="W2" maybe "ทำ W2 ใน Notes?" W2-Notes w_step Notes W2 "Notes"
GATE_AX=1 GATE_IM=x GATE_IDS="W2" maybe "ทำ W2 ใน Pages? (ไม่มีก็ข้าม)" W2-Pages w_step Pages W2 "Pages"
if ! grep -qx "W3-Safari" "$DONE"; then ask_yns "ทำ W3 ใน Safari (textarea)?"; if [ "$ANS" = "y" ]; then if need_state W3-Safari 1 x W3; then open -a Safari "$WORK/textarea.html"; run_step W3-Safari swiftrun inject_thai.swift W3 "Safari (ช่อง textarea)"; fi; fi; fi
if ! grep -qx "W3-Chrome" "$DONE"; then ask_yns "ทำ W3 ใน Chrome (textarea)? (ไม่มีก็ข้าม)"; if [ "$ANS" = "y" ]; then if need_state W3-Chrome 1 x W3; then open -a "Google Chrome" "$WORK/textarea.html"; run_step W3-Chrome swiftrun inject_thai.swift W3 "Chrome (ช่อง textarea)"; fi; fi; fi
GATE_AX=1 GATE_IM=x GATE_IDS="W4" maybe "ทำ W4 ใน VS Code (ช่อง editor ไม่ใช่ terminal)?" W4-VSCode w_step "Visual Studio Code" W4 "VS Code"
GATE_AX=1 GATE_IM=x GATE_IDS="W5" maybe "ทำ W5 ใน Slack/Electron อื่น?" W5-Electron w_step Slack W5 "Slack หรือ Electron อื่น"

# ---- I: input method spike -----------------------------------------------
say ""; say "=== กลุ่ม I: Input Method (spike) ==="
say "จะติดตั้ง input method ตัวอย่าง (ไม่ขอสิทธิ์ใดๆ) ถอนออกได้ด้วย imk-spike/uninstall.sh ซึ่งสคริปต์จะถามตอนท้าย"
ask_yns "ทำกลุ่ม I?"
if [ "$ANS" = "y" ]; then
  if ! grep -qx "I-install" "$DONE"; then
    if "$DIR/imk-spike/install.sh"; then
      echo "I-install" >> "$DONE"
    else
      emit I1 fail "build or install failed (see terminal output)"; say "สร้างหรือติดตั้งไม่สำเร็จ ข้ามกลุ่ม I"
    fi
  fi
  if grep -qx "I-install" "$DONE" && ! grep -qx "I-done" "$DONE"; then
    pause "ทำตามขั้นตอนข้างบนเพื่อเพิ่ม RightType Spike ใน Input Sources แล้วกลับมา"
    ask_yns "เพิ่มได้และเลือกใช้ได้จากแถบเมนู?"; ask_note
    case "$ANS" in y) emit I1 pass "added in Input Sources and selectable" "" "$NOTE" ;; n) emit I1 fail "could not add or select" "" "$NOTE" ;; *) emit I1 skip "skipped" "" "$NOTE" ;; esac
    if [ "$ANS" = "y" ]; then
      say "วิธีทดสอบในแต่ละแอป: เลือก RightType Spike แล้วกด a (ควรขึ้น ก้าวไกล มีขีดเส้นใต้) จากนั้นกดเว้นวรรค (ควรเหลือ ก้าวไกล ไม่มีขีดเส้นใต้ และไม่มีช่องว่างเพิ่ม)"
      for entry in "TextEdit|com.apple.TextEdit" "Safari (textarea)|com.apple.Safari" "Chrome (textarea)|com.google.Chrome" "VS Code|com.microsoft.VSCode" "Terminal|com.apple.Terminal"; do
        name="${entry%%|*}"; bid="${entry##*|}"
        ask_yns "ทดสอบใน $name ไหม?"; [ "$ANS" = "y" ] || continue
        case "$name" in Safari*|Chrome*) open -a "${name%% *}" "$WORK/textarea.html" 2>/dev/null || true ;; esac
        pause "เปิด $name คลิกช่องพิมพ์ เลือก RightType Spike แล้วกด a แล้วเว้นวรรค จากนั้นกลับมาตอบที่นี่"
        ask_choice "ตอนกด a: 1=ขึ้น ก้าวไกล ขีดเส้นใต้ถูกต้อง 2=ขึ้นแต่เพี้ยน 3=ไม่ขึ้นอะไร" 3
        mk="$CH"; ask_choice "หลังเว้นวรรค: 1=เหลือ ก้าวไกล ตัวเดียว ถูกต้อง 2=ผิดจากที่คาด 3=ไม่มีอะไรออกมา" 3; cm="$CH"; ask_note
        case "$mk" in 1) emit I2 pass "marked text shown correctly" "$bid" "$NOTE" ;; 2) emit I2 fail "marked text shown but wrong" "$bid" "$NOTE" ;; 3) emit I2 fail "marked text not shown" "$bid" "$NOTE" ;; *) emit I2 skip "skipped" "$bid" "$NOTE" ;; esac
        case "$cm" in 1) emit I3 pass "commit on space matched expected text" "$bid" ;; 2) emit I3 fail "commit result differed" "$bid" "$NOTE" ;; 3) emit I3 fail "nothing committed" "$bid" "$NOTE" ;; *) emit I3 skip "skipped" "$bid" ;; esac
      done
      ask_choice "I4: ระหว่างติดตั้งและใช้ ระบบถามสิทธิ์อะไรไหม? 1=ไม่ถามเลย 2=Accessibility 3=Input Monitoring 4=ทั้งสอง/อื่นๆ" 4
      case "$CH" in 1) emit I4 pass "no permission prompt" ;; 2) emit I4 fail "asked for Accessibility" ;; 3) emit I4 fail "asked for Input Monitoring" ;; 4) emit I4 fail "asked for both or other" ;; *) emit I4 skip "skipped" ;; esac
      open -a Safari "$WORK/password.html"
      say "I5: เลือก RightType Spike ค้างไว้ คลิกช่องรหัสผ่านในหน้า Safari ที่เพิ่งเปิด แล้วกด a (ใช้ตัวอักษรธรรมดา ห้ามพิมพ์รหัสจริง)"
      ask_choice "ได้อะไร? 1=ตัว a ธรรมดา (ระบบสลับเป็น ASCII เอง) 2=ก้าวไกลขึ้นมา 3=อย่างอื่น" 3; ask_note
      case "$CH" in 1) emit I5 pass "system switched to ASCII in password field" com.apple.Safari "$NOTE" ;; 2) emit I5 fail "spike still composes in password field" com.apple.Safari "$NOTE" ;; 3) emit I5 unknown "other behaviour" com.apple.Safari "$NOTE" ;; *) emit I5 skip "skipped" com.apple.Safari "$NOTE" ;; esac
    fi
    echo "I-done" >> "$DONE"
  fi
  ask_yns "ถอนติดตั้ง input method ตัวอย่างตอนนี้เลยไหม? (แนะนำ y)"
  [ "$ANS" = "y" ] && "$DIR/imk-spike/uninstall.sh"
fi

# ---- report --------------------------------------------------------------
OUT="$HOME/Desktop/righttype-report-$TESTER-$(date +%Y%m%d).json"
M1OBS="macOS $OSV ($BLD) $ARCH; chip=$CHIP; languages=$LANGS"
python3 "$DIR/assemble.py" --lines "$LINES" --out "$OUT" --tester "$TESTER" \
  --os-version "$OSV" --build "$BLD" --arch "$ARCH" --m1 "$M1OBS" || die "สร้างรายงานไม่สำเร็จ"
python3 -m json.tool "$OUT" >/dev/null && say "ตรวจรูปแบบ JSON ผ่านแล้ว"
say ""
say "เสร็จแล้ว: $OUT"
say "เปิดอ่านก่อนส่งได้ (มีแค่ผลผ่าน/ไม่ผ่าน ตัวเลข และชื่อแอป) แล้วส่งให้ผู้ประสานงานเอง"
ask_yns "ลบโฟลเดอร์ทำงานชั่วคราว $WORK ตอนนี้เลย?"
[ "$ANS" = "y" ] && rm -rf "$WORK"
say "จบ ขอบคุณมาก"
