# RightType Roadmap (private)

อัปเดต 2026-11-10 (v2.7.0). ฐานทำงานหลักคือ repo นี้ (private) ส่วน `k-affan-th/RightType` (public) รับเฉพาะสิ่งที่ตั้งใจปล่อย

## หลักการ

1. **โค้ดที่เปิดไปแล้วเรียกคืนไม่ได้** แกนปัจจุบันเป็น MIT/Apache-2.0 ใครก็นำไปใช้ได้ถ้าให้เครดิต ที่ปิดได้คือ *สิ่งที่ยังไม่ปล่อย* ส่วน "ใครทำก่อน" พิสูจน์ด้วยประวัติ commit และวันที่ release
2. **คูเมืองไม่ใช่ความลับของโค้ด** โค้ดถูกอ่านและเลียนแบบได้ สิ่งที่ลอกไม่ได้ง่ายคือ
   - คุณภาพการตัดสินใจ: ไม่แปลงคำที่พิมพ์ถูก (วัดด้วย `false_positive_audit`, `sim_audit`, `typing_benchmark`) ตัวเลขนี้ต้องดีขึ้นทุกรุ่น
   - ข้อมูลและพจนานุกรมที่คัดเอง รวมกรณีขอบจากการใช้จริงและงานวิชาการข้ามสาขา (`academic_cross_discipline`, `academic_holdout`, `academic_context_holdout`)
   - ความไว้ใจ: ไม่มีโค้ดเครือข่าย ไม่เก็บสิ่งที่พิมพ์ มี THREAT_MODEL และหลักฐานให้ตรวจ
   - ความเร็วและรสนิยมของผลิตภัณฑ์ (UX ภาษาไทย, Windows 11 Fluent 2 UI)
3. กติกาเดิมยังอยู่: ไม่มีโค้ดเครือข่าย, ไม่เก็บสิ่งที่พิมพ์ลงดิสก์, ไม่แปลงคำที่พิมพ์ถูก
4. แกน Rust ต้องไม่รู้จัก OS โค้ดใหม่ที่ทดสอบบน Windows ได้ทำก่อน

## เรื่องที่เสร็จสมบูรณ์แล้วใน v2.7.0

- [x] รวมความสามารถทั้งหมดจาก `2.6.8` (`upstream/main`: ตรวจจับแป้นพิมพ์ไทย/อังกฤษอัตโนมัติ, Dvorak/Colemak, CapsLock language switch + hold timer, PromptPay e-Wallet QR, `ledger.rs`, `sim_audit`, `RegisterApplicationRestart`)
- [x] **Autonomous Zero-Friction Input Engine** (`momentum.rs`, `domain.rs`, `decoder.rs`, `syncer.rs`) เชื่อมเข้ากับ `hook.rs` พร้อม In-Flight Key Quenching และ Hierarchical Domain Awareness
- [x] **Deterministic Scientific & Academic Grammar** (`policy.rs`): รองรับสมการสถิติ (`p < 0.05`, `q < 0.05,`, `N = 0007`), คำศัพท์วิชาการติดกับภาษาไทย (`joined_technical_reading`), และสำนวนวิชาการหลายคำ (`contextual_reading`)
- [x] **Modern Windows 11 Fluent 2 Settings UI** (`ui.rs`, `settings.rs`): โทนสี Mica Dark/Light, การ์ดมุมมน 12px, สวิตช์แคปซูลสมัยใหม่, Hero Banner, Live Typing Playground, และแดชบอร์ดสถิติ

## เฟส 1: แกนที่ได้ประโยชน์ทุกแพลตฟอร์ม (OS-free Core)

1. [x] เทสต์แบบสุ่มพร้อมกฎที่ต้องจริงเสมอ (`tests/test_sim_invariants.rs`): ไม่มีโหมดไหนลบเกินที่พิมพ์, Manual/Suggest ไม่แก้เอง, `Shift+Backspace` ย้อนได้ทุกการแก้ (ใช้ `sim::Engine`)
2. [x] ออกแบบ C-ABI FFI (`src/ffi.rs` และ `tests/test_ffi.rs`) สำหรับ Swift/macOS: state ต่อคีย์ (`sim::Engine`, `AutonomousEngine`), ล้างหน่วยความจำด้วย `Zeroize`, ทดสอบ NULL/UTF-8 เสีย
3. [x] โหมดแก้เมื่อจบคำ (Semi-auto / `live = false`) เป็นนโยบาย OS-free ตรวจด้วย audit เดิม
4. [ ] ทบทวนโหมด Code เทียบกับ "editor เริ่มที่ Manual" ตัดสินด้วย benchmark

## เฟส 2: macOS (ตาม PLAN_MACOS)

| ขั้น | เนื้อหา | หลักฐานก่อนจบ |
|---|---|---|
| M1 | Fix Text preview | CI ผ่าน, แก้ conflict แล้ว |
| M1.5 | macOS Service / Shortcuts ใช้ `righttype-text` | ทดสอบใน TextEdit, Safari, VS Code |
| M2 | แก้ข้อความที่เลือกผ่าน Accessibility, ปฏิเสธช่องรหัสผ่าน, undo | fixture TextEdit + Electron |
| M3 | แก้คำล่าสุดด้วย event tap + FFI (`src/ffi.rs`) | พิมพ์เร็ว, สลับ layout, สระไทยซ้อน |
| M4 | Suggest ก่อน แล้ว Auto/Semi-auto (opt-in) | audit + latency + พิมพ์จริงบน Mac |
| M5 | sign/notarize, UI ไทย/อังกฤษ, matrix ความเข้ากันได้ | ติดตั้งบนเครื่องสะอาด |

ข้อควรระวังบน Mac: AX call ต้องมี timeout สั้น, build ต้องไม่ลิงก์ต่ำกว่า macOS ขั้นต่ำ, กู้ event tap เมื่อ timeout/ล็อก/สลีป

## เฟส 3: งานต่อเนื่องบน Windows

- [x] สนามฝึกพิมพ์สดในหน้า Settings (`Live Typing Playground`)
- [ ] ปุ่มลัดทางเลือกที่ไม่ใช้ CapsLock เพิ่มเติม
- [ ] กด CapsLock ค้างเพื่อพิมพ์อีกภาษาชั่วคราว (ออกแบบให้ไม่ชนกับ Hold = CAPS)
- [ ] E2E บน Windows ใน CI
- [ ] เสียงตอบรับ, ธีมสีเพิ่มเติม, คู่ภาษาอื่น
