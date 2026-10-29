# Roadmap: RightType บน macOS

เขียน 2026-10-29 จากการอ่านโค้ดสามชุดและค้นเอกสารสาธารณะ ข้อที่ยังไม่ได้พิสูจน์บนเครื่อง Mac จริงระบุว่า **[ต้องตรวจบน Mac]** เพราะทีมนี้ยังไม่มี Mac ไว้ทดสอบ

## 1. ที่เรามีอยู่ตอนนี้

| | PR #25 (KitCJX) | right-type-mac (soraxtend) | origin (Windows) |
|---|---|---|---|
| ขอบเขต | Fix Text preview เท่านั้น ไม่ดักแป้น | แอปเต็ม: event tap, 4 โหมด, snippets, palette, ตั้งค่า, สองภาษา | แอปเต็ม |
| เชื่อม Swift↔Rust | ท่อ stdin/stdout ไปยัง `righttype-text` | C API (`rt_key`, `rt_boundary` ฯลฯ) | ไม่มี |
| ตรรกะตัดสินต่อปุ่ม | ไม่มี | เขียนซ้ำใน `core/src/lib.rs` (~67 KB) แยกจาก `hook.rs` | อยู่ใน `hook.rs` ปนกับ Win32 และมี `sim.rs` เป็นตัวจำลอง OS-free |
| ทดสอบ | 307 เทสต์ + self-check + CI `macos` | 43 เทสต์ core + self-test 44 ข้อใน app + test ใน VS Code จริง | ครบ |
| สถานะ | draft, ชน main | v0.3.0, pin core ที่ `ea4bce4` | 2.6.3 |

**ข้อสังเกตหลัก:** พอร์ตของ soraxtend ทำงานได้ แต่ตรรกะต่อปุ่มถูกเขียนซ้ำนอก origin ผลคือแก้ที่ origin แล้วฝั่ง Mac ไม่ได้ตาม และกลับกัน ทางที่ดีกว่าคือให้ **ตรรกะนี้อยู่ที่เดียว**

## 2. ผลการค้นคว้า

| เรื่อง | ที่พบ | ความมั่นใจ |
|---|---|---|
| สิทธิ์ของ event tap | กระทู้นักพัฒนาแย้งกันเอง: บางรายว่า tap แบบ `listenOnly` ใช้ Input Monitoring ส่วน `defaultTap` ใช้ Accessibility บางรายว่าตั้งแต่ 10.15.6 ต้องมีทั้งคู่ ([Apple Forums](https://developer.apple.com/forums/thread/122492), [PR ของ Mumble](https://github.blesdmm.dns-dynamic.net/mumble-voip/mumble/pull/7065)) | ต่ำ: ต้องตรวจบน macOS ที่รองรับ แล้วออกแบบ onboarding ให้ขอแต่ละสิทธิ์ตามที่ใช้จริง |
| ถอนสิทธิ์ขณะ tap ทำงาน | มีรายงานว่าถอน Accessibility ขณะ tap ทำงานแล้ว input ทั้งระบบค้างจนรีสตาร์ต ([Apple Forums](https://developer.apple.com/forums/thread/844416), [Apple Forums](https://developer.apple.com/forums/thread/735204)) | กลาง: ต้องมีการกู้/ปิด tap เองอย่างระวัง และเทสต์ขั้นตอนนี้ก่อนปล่อย |
| Secure Event Input | เป็นแฟล็กทั้งระบบแบบนับอ้างอิง แอปใดทิ้งไว้ค้าง (มีรายงานจาก Cursor และ 1Password) จะทำให้ tap ของทุกแอปใช้ไม่ได้ ([TN2150](https://developer.apple.com/library/mac/technotes/tn2150/_index.html), [Cursor forum](https://forum.cursor.com/t/cursor-leaks-secure-event-input-breaks-all-system-wide-input-taps-until-quit-or-screen-lock/167585)) | สูง: ช่องรหัสผ่านถูกกันให้เองดีต่อความเป็นส่วนตัว แต่ผู้ใช้จะเห็นว่า "RightType เงียบ" ต้องตรวจด้วย `IsSecureEventInputEnabled` แล้วบอกในเมนูบาร์ว่าถูกกันเพราะอะไร |
| เปิดแอปที่ไม่ได้ notarize | macOS 15 ตัดการ Control-click เพื่อข้าม Gatekeeper เหลือ System Settings → Privacy & Security → Open Anyway ([MacRumors](https://www.macrumors.com/2024/08/06/macos-sequoia-gatekeeper-security-change/)) | สูง: ผู้ใช้ทั่วไปจะติดขั้นนี้ การ notarize จึงเป็นเงื่อนไขของการแจกจริง ไม่ใช่ของแต่งเติม |
| ค่าสมัคร Developer Program | 99 USD ต่อปี และ Notarization/Developer ID เป็นสิทธิ์ของสมาชิกที่จ่ายเท่านั้น ([Apple](https://developer.apple.com/support/compare-memberships), [Flavio Copes](https://flaviocopes.com/apple-developer-free-vs-paid/)) | สูง (ตัวเลขจากหน้า Apple) |
| `kCGEventTapDisabledByTimeout` | แนวปฏิบัติที่พบทั่วไป: เมื่อ callback ช้าเกินระบบปิด tap ให้เปิดใหม่ด้วย `CGEventTapEnable` แต่ **ต้องแยกกรณี "ปิดเพราะ timeout" (เปิดใหม่ได้) ออกจาก "ปิดโดยผู้ใช้/แอปอื่น" (ไม่ควรเปิดทับ)** ([SDL](https://git.axiodl.com/encounter/SDL/commit/51ccc9ed8cab7bf1e3ea293328f2e382eceaf273), [VLC](https://mailman.videolan.org/pipermail/vlc-commits/2021-April/065145.html)) และต้องทำงานใน callback ให้น้อยที่สุด การเปิดใหม่อย่างเดียวไม่แก้ callback ที่ช้า | กลาง: ไม่มีข้อความทางการจาก Apple ในผลค้น |
| คู่แข่งบน Mac | **Unfumble** (รองรับไทย, ทำงานบนเครื่อง, ไม่ทราบสิทธิ์ที่ขอ), LangPilot (Accessibility + Input Monitoring; ไม่มีไทย), LangSwitcher (MIT; ตัวอย่างเป็นรัสเซีย), Kright ([Product Hunt](https://www.producthunt.com/products/unfumble-autopilot-for-your-keyboard), [LangPilot](https://github.com/SC1882/LangPilot)) | กลาง: ตลาดไม่ว่าง ข้อได้เปรียบของเราคือความแม่นยำที่วัดได้ (audit/benchmark) และไม่มีเครือข่าย |

## 2.1 ทางเลือกที่น่าสนใจ: ทำเป็น Input Method (InputMethodKit)

ทุกแนวทางข้างบนใช้ event tap + ยิงปุ่มสังเคราะห์ ซึ่งต้องขอ Accessibility/Input Monitoring และเป็นที่มาของปัญหาเรื่อง timeout, Secure Input และการแข่งกับแอป ทางออกที่ต่างออกไปคือทำ RightType เป็น **input source ของตัวเอง** (`IMKInputController`) ให้ผู้ใช้เลือกเป็นแป้นเดียวแทนการสลับ TH/EN

- ระหว่างพิมพ์ แสดงคำเป็น *marked text* (ข้อความขีดเส้นใต้ที่ยังไม่ยืนยัน) แล้วตัดสินทั้งคำตอนเว้นวรรคก่อนค่อย commit **ไม่ต้องลบข้อความที่ส่งเข้าแอปไปแล้ว** จึงไม่มีการแข่งกับแอปและ backspace หลุด
- ตรงกับผล benchmark: การตัดสินตอนจบคำ ([MODES_ANALYSIS](MODES_ANALYSIS.md)) แม่นเท่า live และ marked text ให้ผู้ใช้เห็นของถูกระหว่างพิมพ์ได้อยู่แล้ว
- macOS สลับเป็นแป้น ASCII ในช่องรหัสผ่านเอง ความเป็นส่วนตัวดีโดยโครงสร้าง
- ข้อเสีย/ความไม่แน่นอน: ผู้ใช้ต้องเพิ่ม RightType เป็น input source ใน System Settings; แอปบางตัวรองรับ marked text ไม่ดี; ยังไม่มีแหล่งที่ยืนยันว่าไม่ต้องขอสิทธิ์ใดเลย และผลค้นไม่ยืนยันพฤติกรรมของ `setMarkedText`/`insertText` เมื่อ Secure Input เปิด ([Apple: IMKInputController](https://developer.apple.com/documentation/inputmethodkit/imkinputcontroller.md), ตัวอย่างโค้ด [vChewing](https://testgitea.trustie.net/floraachy/vChewing-macOS/commit/950288c682c8ff4d6f77208b841c9296fc56ed67))
- วิธีตัดสิน: ทำ **spike** เล็ก (1–2 วันบน Mac) ที่ echo ปุ่ม Kedmanee/US ผ่าน marked text แล้ววัด 3 อย่างใน TextEdit, Safari, Chrome, VS Code, Terminal: ขอสิทธิ์อะไรบ้าง, marked text แสดงถูกไหม, ผ่านช่องรหัสผ่านอย่างไร ถ้าผ่านก็ย้าย M3/M4 ไปทางนี้ (event tap เหลือเป็นทางสำรอง)

## 3. สถาปัตยกรรมที่เสนอ

หลักการ: **เปลือกบาง ตรรกะหนึ่งเดียว**

1. **แยก engine ออกจาก `hook.rs`** `sim::Engine` ทำตามการตัดสินใจของ hook ทุกขั้นอยู่แล้ว (buffer → live reading → anchor → boundary → layout switch) ให้เลื่อนขั้นเป็น engine จริงที่ OS-free แล้วให้ทั้ง `hook.rs` (Windows) และ FFI (Mac) เรียกตัวเดียวกัน โดย `sim.rs` เหลือเป็นตัวเดียวกับที่ benchmark ใช้ ทำบน Windows ได้เต็มที่ และทุกเทสต์/benchmark/audit ที่มีก็ครอบ Mac ไปด้วย
2. **Engine ส่ง "การกระทำ" ออกมา** (ลบกี่ตัว ใส่อะไร ขอสลับ layout ไหน) ไม่ลงมือเอง เปลือกของแต่ละ OS แค่แปลงเป็น `SendInput` หรือ `CGEventKeyboardSetUnicodeString` พอร์ตของ soraxtend ใช้ `RtAction` แบบนี้อยู่แล้ว ใช้เป็นต้นแบบความคิดได้
3. **ขอบเขต FFI** เล็กและทดสอบ: C-ABI staticlib (`righttype-ffi`), ทุกฟังก์ชันรับ NULL/UTF-8 เสียได้โดยไม่ panic, ล้างหน่วยความจำด้วย zeroize, build ด้วย `panic = "abort"` และ `MACOSX_DEPLOYMENT_TARGET` ล็อกไว้
4. **ท่อ stdin/stdout ของ #25 เก็บไว้** สำหรับ Service, Shortcuts, Raycast (ไม่ต้องขอสิทธิ์) ส่วน FFI ใช้กับการดักแป้นสด ที่ต้องมีสถานะต่อปุ่มและหน่วงต่ำ

## 4. ลำดับงาน

| ขั้น | งาน | ทำที่ไหน | เสร็จเมื่อ |
|---|---|---|---|
| E0 | แยก engine OS-free จาก `hook.rs`/`sim.rs` | Windows | `typing_benchmark` และ `false_positive_audit` ได้ผลเท่าเดิมทุกตัวเลข; hook ใช้ engine ใหม่; เทสต์สุ่มใน `tests/sim_invariants.rs` ผ่าน |
| E1 | `righttype-ffi` + header + เทสต์ NULL/UTF-8 | Windows + CI Mac | CI `macos` ลิงก์และเรียกได้ |
| M1 | Fix Text preview (PR #25) | Mac (KitCJX) | rebase แก้ conflict, CI ผ่าน, merge |
| S0 | Spike: Input Method (IMK) ตาม §2.1 เทียบกับ event tap | Mac | ตารางผล 3 ข้อ × 5 แอป แล้วตัดสินเส้นทาง M3/M4 |
| M1.5 | macOS Service / Quick Action / Shortcuts | Mac | เลือกข้อความใน TextEdit, Safari, VS Code แล้วแก้ได้โดยไม่ขอสิทธิ์ |
| M2 | แก้ข้อความที่เลือกผ่าน Accessibility | Mac | ปฏิเสธช่องรหัสผ่าน/ช่องอ่านอย่างเดียว, ไม่แตะเมื่อโฟกัสเปลี่ยน, undo ใช้ได้ |
| M3 | event tap + แก้คำล่าสุด (Manual) | Mac | พิมพ์เร็ว, สลับ input source, สระไทยซ้อน, ถอนสิทธิ์กลางทางแล้วไม่ทำให้ระบบค้าง |
| M4 | Suggest แล้วจึง Auto (สวิตช์ "แสดงไทยระหว่างพิมพ์" ตาม [MODES_ANALYSIS](MODES_ANALYSIS.md)) | Mac | audit/latency ผ่าน และผ่านการพิมพ์จริงในแอปเป้าหมาย |
| M5 | sign + notarize, UI สองภาษา, ติดตั้ง/ถอนบนเครื่องสะอาด | Mac | ตารางความเข้ากันได้ของแอป |

E0 และ E1 ไม่ต้องใช้ Mac จึงเริ่มได้ทันที และเป็นสิ่งที่ทำให้ฝั่ง Mac ไม่แยกทางจากฝั่ง Windows

## 5. ค่าเริ่มต้นเรื่องความปลอดภัยบน Mac

- แอปที่ปิดตั้งแต่แรก: Terminal, iTerm, Ghostty, 1Password, Bitwarden, Keychain Access, Remote Desktop (ตามพอร์ตของ soraxtend)
- แอปเขียนโค้ด (VS Code, Xcode, JetBrains, Zed, Sublime): ปิด "แสดงไทยระหว่างพิมพ์" ให้เอง (แก้เมื่อจบคำ)
- AX call ทุกครั้งมี timeout สั้น
- เมนูบาร์ต้องแสดงสถานะ: ทำงาน / หยุด / ถูกกันเพราะ Secure Input / ขาดสิทธิ์

## 6. สิ่งที่ต้องตรวจบน Mac จริงก่อนสร้างต่อ

1. สิทธิ์ที่ `CGEventTapCreate` ต้องใช้จริงบน macOS 13, 15 และรุ่นล่าสุด (Accessibility, Input Monitoring หรือทั้งคู่)
2. พฤติกรรมเมื่อถอนสิทธิ์ขณะ tap ทำงาน
3. `TISSelectInputSource` เปลี่ยน input source ได้ในแอปที่ใช้ Secure Input หรือไม่ (ผลค้นไม่ยืนยัน)
4. ภาษาไทยที่ใช้สระ/วรรณยุกต์ซ้อน ผ่าน `CGEventKeyboardSetUnicodeString` ในแอปหลัก (Pages, Notes, Chrome, VS Code)
5. Apple silicon เท่านั้น หรือรวม Intel; macOS ต่ำสุดที่รองรับ (พอร์ตของ soraxtend ตั้งไว้ที่ 13)

## 7. เรื่องที่ต้องตัดสินใจ

- ใครดูแล Mac (KitCJX ยังไม่ตอบ #25) และมี Mac ให้ทดสอบหรือไม่
- ค่าสมัคร Apple Developer และใครถือ credential สำหรับ sign/notarize
- รับ #25 หรือให้ E0/E1 นำ แล้วให้ #25 ตาม

## E1 สถานะ: `ffi/` (righttype-ffi) และข้อที่ต่างจากแผน

Header เขียนมือที่ `ffi/include/righttype.h`; ห่อ `sim::Engine` ตามที่เป็นอยู่ ไม่แก้ `sim.rs`

- `rt_engine_free(RtEngine **)` และ `rt_correction_free(RtCorrection *)` รับตัวชี้ของตัวชี้แล้วเซ็ตเป็น NULL เพื่อให้ free ซ้ำปลอดภัย
- ผลลัพธ์คือ `RtCorrection {backspaces, text}` ได้จากการเทียบ `engine.screen` ก่อน/หลัง (ไม่ต้องแก้ engine); `text` เป็น NULL เมื่อไม่มีอะไรต้องพิมพ์
- โหมด: มีแต่ Auto ที่ engine ทำจริง; Suggest/Manual ทำให้ engine ผ่านปุ่มตรง ๆ (ฝั่ง Swift เรียกแก้ข้อความเองภายหลัง)
- `rt_set_live_typing` เก็บค่าไว้เท่านั้น เพราะ `sim::Engine` ยังไม่อ่านค่านี้ (อยู่ใน `hook.rs`) ต้องรอ E0
- `shift` ทำให้ตัวพิมพ์เล็กเป็นใหญ่เท่านั้น ส่วนสัญลักษณ์ให้ส่งตัวที่พิมพ์ด้วย Shift มาตรง ๆ
- โปรไฟล์ release ของ workspace ใช้ `panic = "abort"` ทำให้ `catch_unwind` ไม่ทำงานในบิลด์ release; ถ้าต้องการให้จับ panic ได้ต้องตั้งโปรไฟล์ของ staticlib แยก
- ยังไม่ได้เพิ่ม job CI `macos` และยังไม่ได้ล็อก `MACOSX_DEPLOYMENT_TARGET`
