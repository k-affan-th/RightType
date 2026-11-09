# สถาปัตยกรรมเครื่องยนต์การพิมพ์อัตโนมัติสมบูรณ์แบบ (Hardened Autonomous Input Engine)
**โครงการ**: RightType Universal Autonomous Engine  
**วันที่**: 10 พฤศจิกายน 2026  
**สถานะ**: ผ่านการวิพากษ์เชิงปฏิปักษ์และปรับปรุงเสริมเกราะป้องกันขั้นวิกฤต (Adversarially Audited & Hardened)  
**วิสัยทัศน์หลัก**: **"การเปลี่ยนภาษาเป็นเรื่องไร้สาระ — แป้นพิมพ์ต้องเข้าใจมนุษย์ 100% โดยมนุษย์ไม่ต้องพะวงกับแป้นพิมพ์ และไม่ต้องให้ผู้ใช้มาคอยเลือกหรือยืนยันใดๆ"**

---

## 1. ปรัชญาและข้อเท็จจริงทางวิศวกรรม (Philosophy & Engineering Invariants)

### 1.1 วิสัยทัศน์: Pure Autonomous Input (Zero Cognitive Burden)
ผู้ใช้มีหน้าที่เพียง **"คิดและพิมพ์"** ระบบต้องรับรู้เจตนาของภาษาได้เองโดยอัตโนมัติ ไม่บังคับให้ผู้ใช้ต้องกดปุ่มเปลี่ยนภาษา (Grave Accent, CapsLock, Alt+Shift) และไม่สร้างความรำคาญด้วยการบังคับให้ผู้ใช้ต้องก้มมองหรือกดยืนยันจากหน้าต่าง Pop-up

### 1.2 เกราะป้องกันทางวิศวกรรม (Hardened Invariants) ที่ได้จากการวิพากษ์
จากการวิพากษ์เชิงปฏิปักษ์ ระบบต้องมีกฎเหล็ก 5 ข้อเพื่อป้องกันความล้มเหลวในการใช้งานจริง:
1. **Deferred Word-Boundary Decisions (ห้ามสั่งแก้กลางคำแบบสุ่มสี่สุ่มห้า)**:
   - ห้ามสั่งแปลงข้อความบนหน้าจอกลางคัน (Mid-word) สำหรับกรณีที่กำกวม เพื่อป้องกันอาการกระตุก (Jitter), หน้าจอสั่น (Flickering), และการรบกวน Autocomplete/IntelliSense ของโปรแกรมภายนอก
   - การแก้จะเกิดขึ้นอย่างเด็ดขาดที่ **Boundary (Space, Enter, Tab, Punctuation)** หรือเมื่อพบ **Hard Orthotactic Violation 100%** (ลำดับอักขระที่เป็นไปไม่ได้ตามกฎสรีรวิทยาภาษา เช่น ไม้ยมกลอย หรือสระหน้าตามหลังพยัญชนะ) เท่านั้น
2. **Asymmetric Leaky Momentum (ทำลายกับดักโมเมนตัมภาษา)**:
   - ตระหนักว่าในภาษาไทย การเคาะ Space คือจุดตัดประโยคหรือ **จุดสลับภาษา (Code-Switching Break)** ไม่ใช่การคั่นคำ
   - เมื่อพบ Space หรือเครื่องหมายวรรคตอน โมเมนตัมภาษาเดิมจะถูกลดทอนลงทันที 50% (Leaky Decay) และมี **Technical Word Fast-Track** ให้คำย่อสากล (`API`, `PR`, `id`, `Docker`, `Git`) ทะลุผ่านโมเมนตัมไทยได้เสมอ
3. **Hierarchy of Context (โครงสร้างบริบท 3 ระดับ ปราศจาก UIA Blocking)**:
   - **L1 (0 ns, Atomic load)**: Process Name (`code.exe`, `discord.exe`, `winword.exe`)
   - **L2 (< 5 µs)**: Window Title
   - **L3 (Async On-Idle $\ge 500$ ms)**: Background UIA worker อ่านข้อความรอบข้างเฉพาะเมื่อผู้ใช้หยุดพิมพ์ ห้ามทำ Real-time UIA ในคีย์บอร์ดฮุกเด็ดขาด
   - **ห้ามใช้ Overfitting Keyword Override**: บริบทเอกสาร (เช่น คำว่า `ANOVA`) จะใช้ถ่วงน้ำหนักเฉพาะกลุ่มคำต่อเนื่อง (Phrase Co-occurrence) จะไม่บังคับให้คำโดดๆ เช่น `หก` กลายเป็น `sd` จนพิมพ์เวลา *"หกโมงเย็น"* พัง
4. **Decoupled Layout Sync & In-Flight Key Quenching**:
   - การแทนที่ข้อความบนหน้าจอ (Text Rewriting) กระทำผ่าน Unicode Injection ทันที ไม่ขึ้นกับความช้าของ Windows Layout
   - มีระบบ **Key Quenching (20–40 ms buffer)** ในช่วงจังหวะที่สั่งเปลี่ยนภาษาของ Windows (`WM_INPUTLANGCHANGEREQUEST`) เพื่อป้องกันไม่ให้คีย์ถัดไปที่ผู้ใช้พิมพ์เร็วถูกตีความผิดเลย์เอาต์
5. **Zero-Syscall in Synchronous Hot Path**:
   - ภายใน Low-Level Hook Callback (`WH_KEYBOARD_LL`) จะมีเฉพาะ Ring Buffer Update, Bitwise Operations, และ Atomic Loads เท่านั้น ($\le 2$ µs) งาน System Calls ทั้งหมดจะถูกส่งผ่าน Lock-free Ring Buffer ไปจัดการนอก Synchronous Loop

---

## 2. โครงสร้างสถาปัตยกรรม 4 โมดูลอิสระ (Decoupled 4-Subsystem Architecture)

เพื่อให้สามารถพัฒนาแบบ **Parallel Development** ได้อย่างสมบูรณ์โดยปราศจาก Shared Mutable State:

```
┌─────────────────────────────────────────────────────────────┐
│ Subsystem A: Language Momentum & Markov Prior               │
│ (src/momentum.rs)                                           │
│ - Pure Rust Math & N-gram Markov Model                      │
│ - Asymmetric Leaky Integrator (50% Space decay)             │
│ - Technical Word Fast-Track Trie (API, PR, id, etc.)        │
└──────────────────────────────┬──────────────────────────────┘
                               │ LanguageBias
                               ▼
┌─────────────────────────────────────────────────────────────┐
│ Subsystem B: Semantic Domain & Hierarchy Context Extractor  │
│ (src/domain.rs)                                             │
│ - L1 Process Name -> L2 Window Title -> L3 Idle UIA Cache   │
│ - Lock-free AtomicU32 Domain Bitmask                        │
│ - Phrase Co-occurrence Weight Matrix                        │
└──────────────────────────────┬──────────────────────────────┘
                               │ DomainBitmask
                               ▼
┌─────────────────────────────────────────────────────────────┐
│ Subsystem C: Speculative Dual-Hypothesis Decoder            │
│ (src/decoder.rs)                                            │
│ - Pure Function Logic: (Keystrokes, Bias, Domain)           │
│ - Deferred Boundary Decision Engine                         │
│ - Hard Orthotactic Invariant Gate (Impossible Thai Cluster) │
└──────────────────────────────┬──────────────────────────────┘
                               │ DecodeResult
                               ▼
┌─────────────────────────────────────────────────────────────┐
│ Subsystem D: Seamless Autonomous Rewriter & Key Syncer      │
│ (src/syncer.rs)                                             │
│ - Zero-Syscall Hot Path Engine                              │
│ - In-Flight Key Quenching Buffer (20-40 ms)                 │
│ - Unicode Text Rewriter + Asynchronous OS Layout Synchronizer│
└─────────────────────────────────────────────────────────────┘
```

---

## 3. สัญญาการเชื่อมต่อระดับโมดูล (Interface Contracts)

### Subsystem A (`src/momentum.rs`):
```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LanguageBias {
    pub th_weight: u8, // 0..=100
    pub en_weight: u8, // 0..=100
}

pub trait MomentumTracker: Send + Sync {
    /// บันทึกโทเค็นที่ยืนยันแล้ว และปรับโมเมนตัมแบบ Leaky Decay
    fn observe_boundary(&mut self, delimiter: char);
    fn observe_token(&mut self, token: &str, is_thai: bool);
    /// คำนวณ Prior น้ำหนักภาษาในปัจจุบัน (Zero-allocation, <= 1 µs)
    fn current_bias(&self) -> LanguageBias;
}
```

### Subsystem B (`src/domain.rs`):
```rust
pub const DOMAIN_GENERAL: u32     = 1 << 0;
pub const DOMAIN_PROGRAMMING: u32 = 1 << 1;
pub const DOMAIN_STATISTICS: u32  = 1 << 2;
pub const DOMAIN_CHAT: u32        = 1 << 3;

pub trait DomainContext: Send + Sync {
    /// ดึง Domain Bitmask ปัจจุบันแบบ Lock-free atomic load (<= 5 ns)
    fn current_domain(&self) -> u32;
    /// ปรับปรุงบริบทเมื่อ Focus เปลี่ยน (L1 Process -> L2 Title)
    fn on_focus_changed(&self, process_name: &str, window_title: &str);
    /// อัปเดตคำศัพท์บริบทเมื่อเครื่องว่าง (L3 Idle Scan)
    fn on_idle_context_scanned(&self, surrounding_text: &str);
}
```

### Subsystem C (`src/decoder.rs`):
```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeAction {
    KeepAsIs,
    ConvertBoundary {
        before: String,
        after: String,
        target_layout_is_thai: bool,
    },
    ImmediateHardCorrection {
        replace_len: usize,
        insert: String,
        target_layout_is_thai: bool,
    },
}

pub trait AutonomousDecoder: Send + Sync {
    /// ตัดสินใจเลือกภาษาอัตโนมัติ (Pure Function, Zero side-effect)
    fn evaluate(
        &self,
        token_stream: &[char],
        at_boundary: bool,
        bias: LanguageBias,
        domain: u32,
    ) -> DecodeAction;
}
```

### Subsystem D (`src/syncer.rs`):
```rust
pub trait AutonomousSyncer: Send + Sync {
    /// สั่งประมวลผลผลลัพธ์การถอดรหัส พร้อมจัดการ In-Flight Key Quenching
    fn execute_action(&mut self, action: DecodeAction, target_hwnd: usize);
    /// ตรวจสอบว่ามีคีย์ที่ต้อง Quench ในระหว่างรอ OS Layout Switch หรือไม่
    fn should_quench_incoming_key(&self) -> bool;
}
```

---

## 4. แผนการตรวจสอบและเกณฑ์ประเมิน (Quality & Verification Gates)

1. **Subsystem A Test Gate**:
   - Code-Switching Resilience: สลับพิมพ์ไทย 50 คำ ตามด้วย `API`, `PR`, `id` ผลลัพธ์ต้องตรวจจับภาษาอังกฤษได้ 100% ปราศจาก Momentum Trap
2. **Subsystem B Test Gate**:
   - Zero Blocking: การอ่าน `current_domain()` ต้องใช้เวลา $\le 10$ ns
   - Anti-Overfitting: ทดสอบประโยค *"นั่งทำ ANOVA จนหกโมงเย็น"* คำว่า `หก` ต้องไม่กลายเป็น `sd` เด็ดขาด
3. **Subsystem C Test Gate**:
   - Zero Jitter Fuzzing: รันการพิมพ์ 500,000 คีย์ ต้องไม่มีการสั่ง Mid-word Commit แม้แต่ครั้งเดียวในคำกำกวม
4. **Subsystem D Test Gate**:
   - Typist Speed Stress Test: จำลองการพิมพ์ 120 WPM (คีย์มาทุกๆ 50 ms) ในขณะที่แอปจำลองการตอบสนองสลับเลย์เอาต์หน่วง 100 ms ต้องไม่มีคีย์ตกหล่นและไม่มีข้อความผสมพิการ
5. **Full System Quality Gate**:
   - `false_positive_audit`: คำไทยนอกพจนานุกรมต้อง $\le 117/50,800$ และข้อความผสมที่ถูกต้องต้อง 0/20,000 ผิดพลาด
   - Synchronous Hook Latency เฉลี่ย $\le 6.5$ µs (Hard cap 10 µs)
