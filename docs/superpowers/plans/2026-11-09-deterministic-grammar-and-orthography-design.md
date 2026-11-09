# เอกสารการออกแบบ: Deterministic Structural Grammar และทฤษฎีความขัดแย้งของอักขรวิธีไทย (Orthographic Invariant)
**โครงการ**: RightType Beta Contextual Engine  
**วันที่**: 9 พฤศจิกายน 2026  
**สถานะ**: ผ่านการ Audit และปรับปรุงเพื่อความปลอดภัยสูงสุด (Audited & Hardened)  
**เป้าหมายการปล่อยรุ่น**: ผ่าน Release Gate ความแม่นยำ Auto $\ge 80\%$ (Wilson 95% lower bound) ต่อแป้น และ False Positive $\le 5\%$ (one-sided 95% upper bound) พร้อมความถูกต้อง 100% บนนิพจน์ที่ไม่กำกวม

---

## 1. บริบทและปัญหาที่ต้องแก้ไข (Context & Root Cause Analysis)

### 1.1 ที่มาของปัญหาในรอบ Beta 3 – Beta 7
จากการวิเคราะห์ประวัติการพัฒนาและการทดสอบตั้งแต่ Beta 3 จนถึง Beta 7 พบว่า:
1. **การแก้ปัญหาตามอาการ (Whack-a-Mole)**:
   - ใน Beta 4 มีการ hardcode หน่วยทางเทคนิค 6 ตัว (`pH`, `mg/mL`, ฯลฯ) ส่งผลให้ผ่านเพิ่มเพียง +3 เคส
   - ใน Beta 6 เมื่อพยายามใช้ heuristic กว้างขึ้นโดยขาดโครงสร้างทางไวยากรณ์รองรับ กลับทำให้เกิด False Positive ในการทดสอบคำไทยนอกพจนานุกรมถึง 159/50,800 (เกินเพดาน 120) จึงต้อง rollback ทิ้งทั้งหมด
   - ใน Beta 7 มีการถอยกลับมา hardcode ปลอดภัย โดยเพิ่มคู่คำผสม 9 คู่ (`("focus", "group")`, `"social capital"`, ฯลฯ) และล็อกตัวแปรไว้เฉพาะ `"n"` กับ `"p"`
2. **การ Overfit กับชุดทดสอบเฉพาะหน้า**:
   - เมื่อชุดทดสอบมีเคสใหม่ เช่น `ctx-14` (`N = 0007`) และ `ctx-15` (`q < 0.05`, `p = 2`) ระบบจะล้มทันทีเพราะ `N` เป็นตัวพิมพ์ใหญ่, `q` ไม่ได้อยู่ในลิสต์, และ `0007` มี leading zero ที่ไม่ได้จัดเป็น float
   - การเพิ่มความแม่นยำทีละ 2–3% ในแต่ละ Beta เกิดจากการเพิ่ม whitelist ลงในโค้ด มิใช่การเพิ่มขีดความสามารถในการเข้าใจไวยากรณ์ (Syntax)
3. **บทเรียนจาก Beta 6 (159/50,800)**:
   - ใน Beta 6 มีการใช้ heuristic ตรวจเพียง `!segment::is_fully_known(token, th)` ถ้าคำไม่รู้จักในพจนานุกรมไทยแล้วแปลงเป็นคีย์อังกฤษแล้วตรงกับแพทเทิร์นอังกฤษ ก็แปลงทันที ซึ่งคำไทยสุ่มที่ดัดแปลง 1 ตัวอักษรจำนวนมากบังเอิญแปลงเป็นอังกฤษได้ ส่งผลให้ผิดเพดานทันที
   - **ข้อห้ามสำคัญ**: การเปิดรับคำผสมหรือไวยากรณ์ทั่วไป **ห้ามใช้เพียงเงื่อนไข `!is_fully_known` โดดๆ เด็ดขาด**

---

## 2. เป้าหมาย ขอบเขต และสิ่งที่ไม่ทำ (Goals, Non-goals & Anti-goals)

### 2.1 เป้าหมาย (Goals)
1. **แทนที่ระบบ Hardcode / Whitelist ด้วย Formal Grammar ที่ผ่านการเสริมเกราะ (Hardened Formal Grammar)**:
   - รองรับนิพจน์สถิติ วิทยาศาสตร์ และรหัสอ้างอิงอย่างเป็นระบบ ครอบคลุม Identifier ตัวแปรทุกตัว (รวมพิมพ์เล็ก/ใหญ่ และตัวย่อสถิติ), Relational Operator ทุกแบบ, Numeric Literal ทุกรูปแบบ (รวม integer, float, scientific notation, leading zeros), เครื่องหมายวรรคตอนท้ายประโยค (`.`, `,`, `;`), และวงเล็บครอบ `(p < 0.05)`
2. **ขจัดข้อผิดพลาดใน Holdout ปัจจุบัน 100%**:
   - ผ่านทั้ง `ctx-14` (`N = 0007`) และ `ctx-15` (`q < 0.05, ส่วนค่า p = 2`) ทั้ง auto-th และ auto-en
3. **ควบคุม False Positive ให้อยู่ใต้เพดานอย่างเด็ดขาด**:
   - ผลการรัน `false_positive_audit --check` ต้องผ่านเกณฑ์ ($\le 120/50,800$ บนคำไทยนอกพจนานุกรม และ 0/20,000 บนประโยคผสมที่ถูกต้อง)
4. **รักษาและใช้ประโยชน์จากกลไก Fallback เดิมอย่างเต็มประสิทธิภาพ**:
   - คงความเสถียรของ Windows Hook, `LiveEdit`, การตรวจจับ Caret/Focus, และระบบ Undo เมื่อผู้ใช้กด Space/Enter/Tab ตามสถาปัตยกรรมเดิม

### 2.2 สิ่งที่ไม่ทำ (Non-goals)
1. ไม่แตะต้อง Seam ของระบบ Hook และการป้อนคีย์บน Windows (`src/hook.rs`, `src/inject.rs`, `src/focus.rs`)
2. ไม่พยายามเดาใจเคสที่ปุ่มชนกัน 100% และมีความหมายในพจนานุกรมไทยสมบูรณ์ (เช่น `sd` vs `หก`) ในโหมด Auto แต่จะส่งต่อไปยังระบบ Explicit Confirmation
3. ไม่เปิดรับ Open Multi-word Compound ทั่วไปแบบไม่จำกัด เพื่อป้องกันการชนกับชื่อคนไทยหรือคำไทยนอกพจนานุกรม

### 2.3 สิ่งที่ต้องห้าม (Anti-goals)
1. **ห้ามเพิ่ม hardcoded whitelist tuple ทีละคำอีกต่อไป**
2. **ห้ามใช้ regular expression หลวมๆ หรือเปิดรับคำผสม 2 คำโดยพึ่งพาเพียง `!is_fully_known`**
3. **ห้ามนำตัวดำเนินการ `:` (Colon) เข้ามาร่วมใน `ScientificExpression`** เพื่อป้องกันการชนกับคำย่อ ซอย (`ซ 5`), เวลา (`10:00`), หรืออัตราส่วน

---

## 3. รายละเอียดการออกแบบเชิงสถาปัตยกรรม (Hardened Design)

### 3.1 นิยาม Formal Grammar สำหรับนิพจน์วิทยาศาสตร์ (Hardened Grammar)

ระบบจะประเมิน 3 โทเค็นต่อเนื่อง `[Token_0, Token_1, Token_2]` ที่คั่นด้วย Single Space (หรือโทเค็นเดียวที่มีโครงสร้างติดกัน):

$$\text{ScientificExpression} ::= [\langle\text{OpenDelim}\rangle]? \quad \langle\text{Identifier}\rangle \quad \langle\text{RelOp}\rangle \quad \langle\text{NumericLiteral}\rangle \quad [\langle\text{CloseDelim}\rangle]?$$

#### ก. ไวยากรณ์ของแต่ละส่วนประกอบ (Production Rules)

1. **Delimiters (วงเล็บครอบและเครื่องหมายคั่น)**:
   - $\langle\text{OpenDelim}\rangle ::= \text{"("} \mid \text{"["}$ (บนแป้นไทยคือ `(`, `[` หรือคีย์ที่ตรงกัน)
   - $\langle\text{CloseDelim}\rangle ::= \text{")"} \mid \text{"]"} \mid \text{"."} \mid \text{","} \mid \text{";"}$

2. **Identifier (แบ่งเป็น 2 กลุ่มความปลอดภัย)**:
   $$\langle\text{Identifier}\rangle ::= \langle\text{Group1\_ImpossibleThai}\rangle \mid \langle\text{Group2\_GuardedConsonant}\rangle \mid \langle\text{StandardAbbr}\rangle$$
   - **Group 1: Impossible Thai Identifiers (High Confidence)**:
     - ตัวพิมพ์ที่มีคุณสมบัติเป็นอักขระลอยในภาษาไทย (สระบน/ล่าง, วรรณยุกต์, ทัณฑฆาต, ไม้ยมก):
       `q` (`ๆ`), `n` (`ื`), `N` (`์`), `F` (`โ`), `t` (`ะ`), `w` (`ไ`), `y` (`ั`), `u` (`ี`), `b` (`ิ`), `c` (`แ`), `k` (`า`), `h` (`้`), `j` (`่`)
     - รหัสผสม/ตัวแปรมีดัชนี: `P-04`, `t_1`, `R^2`, `chi^2`
     - *การตัดสิน*: หากพบ Group 1 คู่กับ RelOp และ NumericLiteral สามารถ Auto-convert ได้ทันที
   - **Group 2: Guarded Consonant Identifiers (ป้องกันการทับตัวแปรภาษาไทย)**:
     - ตัวแปรที่ตรงกับพยัญชนะไทยแท้: `p` (`ย`), `d` (`ก`), `r` (`พ`), `i` (`ร`), `l` (`ส`), `m` (`ท`), `x` (`ป`), `v` (`อ`), `s` (`ห`)
     - *เกราะคุ้มกัน (Guard)*: เพื่อป้องกันไม่ให้ทับโจทย์เลขไทย เช่น `ร = 5` (รัศมี = 5) หรือ `ก = 1` (ตัวเลือก ก = 1)
       **Group 2 จะแปลงได้ก็ต่อเมื่อ Operator และ Value ถูกพิมพ์ด้วยคีย์ไทยที่ผิดแป้นด้วยเท่านั้น** (เช่น `ย ฒ จใจถ` $\rightarrow$ `p < 0.05` หรือ `ย ช /` $\rightarrow$ `p = 2` ซึ่งทั้ง `ย`, `ช`, `/` ล้วนพิมพ์บนแป้นไทย) หากผู้ใช้พิมพ์ `ร = 5` โดยที่ `=` และ `5` เป็นคีย์อังกฤษปกติ ระบบจะ **คงเดิมไว้เป็นภาษาไทย 100%**
   - **Standard Abbreviations**:
     - `"df"`, `"CI"`, `"SE"`, `"SD"`, `"OR"`, `"RR"`, `"AUC"`, `"AIC"`, `"BIC"`, `"pH"`
     - *Guard*: ต้องไม่ตรงกับคำไทยที่มีความหมายในบริบท (เช่น `"df"` บนเกษมณีคือ `"กด"` หากตามด้วยคำไทยต้องไม่ถูกแปลง)

3. **Relational Operator ($\langle\text{RelOp}\rangle$)**:
   $$\langle\text{RelOp}\rangle ::= \text{"="} \mid \text{"<"} \mid \text{">"} \mid \text{"<="} \mid \text{">="} \mid \text{"=="} \mid \text{"!="}$$
   *(ตัด `:` และ `~` ออก เพื่อความปลอดภัยสูงสุดจาก False Positive)*

4. **Numeric Literal ($\langle\text{NumericLiteral}\rangle$)**:
   $$\langle\text{NumericLiteral}\rangle ::= [\langle\text{Sign}\rangle]? \quad \langle\text{NumberBody}\rangle$$
   - $\langle\text{Sign}\rangle ::= \text{"+"} \mid \text{"-"}$
   - $\langle\text{NumberBody}\rangle$:
     - **Integer** (รักษา leading zeros เสมอ): `[0-9]+` (เช่น `2`, `25`, `0007`)
     - **Decimal**: `[0-9]* \. [0-9]+` (เช่น `0.05`, `.012`, `0.050`)
     - **Scientific E-notation**: `([0-9]+ | [0-9]* \. [0-9]+) [eE] [+-]? [0-9]+` (เช่น `2e-5`)

---

### 3.2 ทฤษฎีความขัดแย้งของอักขรวิธีไทย (Orthographic Invariant Proof)

```
[Keystrokes Typed: Token_0 Token_1 Token_2] 
                      │
                      ▼
[Gate 1: Fast Structural Grammar Match]
(Zero allocation string slice & length check)
                      │
        ├── NO ──> ปล่อยผ่านไปยังการตัดสินปกติ
        └── YES
             │
             ▼
[Gate 2: Guard & Orthographic Barrier]
(Group 1: Impossible Thai Mark? -> PASS)
(Group 2: Guarded Consonant? -> Require Token_1 & Token_2 in Thai Keymap)
(Token is standalone Thai Dict Word? -> ABSTAIN)
             │
        ├── FAILS GUARD ──> ABSTAIN (คงเดิม / รอผู้ใช้ยืนยัน)
        └── PASSES GUARD ──> CONVERT (ปลอดภัย 100%)
```

#### การพิสูจน์ความเป็นไปไม่ได้ในภาษาไทย (Impossible Thai Invariants)
- `q` $\rightarrow$ `ๆ` (ไม้ยมกลอย ไม่สามารถขึ้นต้นคำหรืออยู่โดดเดี่ยวได้)
- `N` $\rightarrow$ `์` (การันต์ลอย ไม่สามารถอยู่โดดเดี่ยวได้)
- `n` $\rightarrow$ `ื` (สระอือลอย ไม่สามารถเป็นคำได้)
- `0.05` $\rightarrow$ `จใจถ` (พยัญชนะ `จ` ตามด้วยสระหน้า `ใ` ทันที เป็น Illegal Sequence ตาม Phonotactics ไทย)
- `0007` $\rightarrow$ `จจจง` (พยัญชนะ 4 ตัวติดกันไร้สระ เป็นไปไม่ได้ในภาษาไทย)

---

### 3.3 การจัดการคำผสมข้ามช่องว่าง (Disciplined Multi-word Compounds)
เพื่อไม่ให้เกิดประวัติศาสตร์ซ้ำรอย 159/50,800 ใน Beta 6:
- **ยกเลิกแนวคิด Open Multi-word Matcher ที่พึ่งพาเพียง `!is_fully_known`**
- ใช้ **Curated Cross-Discipline Multi-Word Lexicon** ที่ขยายจาก 9 คำเดิม ให้ครอบคลุมสาขาวิชาการหลัก:
  - สังคมศาสตร์/ระเบียบวิธีวิจัย: `focus group`, `purposive sampling`, `social capital`, `social class`, `sample size`
  - เศรษฐศาสตร์/การเงิน: `real wage`, `cash flow`, `supply chain`, `human capital`
  - กฎหมาย/การแพทย์: `prima facie`, `Western blot`, `stare decisis`, `obiter dictum`, `ratio decidendi`, `in vitro`, `in vivo`
- ตรวจสอบควบคู่กับ Gate 2 เสมอ หากคำใดเป็นคำไทยแท้ (เช่น `หก`) ห้ามแปลงเด็ดขาด

---

### 3.4 Multi-Language & Multi-Layout Architecture

1. **Universal Grammar Layer (Language-Agnostic)**:
   - ไวยากรณ์ `ScientificExpression` เป็นมาตรฐานสากล (ISO 80000-2) ใช้งานเหมือนกันทุกภาษา
2. **Canonical Key Space**:
   - ทำการจับคู่ผ่าน `Layout trait` (`Kedmanee`, `Pattachote`, `Manoonchai`, `QwertyEn`, `QwertyUk`) ไม่ hardcode อักขระเกษมณีลงใน logic
3. **Pluggable Script Validator**:
   - แยก Gate 2 ตรวจสอบคุณสมบัติทางอักขรวิธีของแต่ละระบบสคริปต์ โดยในรอบนี้รองรับ `ThaiScriptValidator` อย่างสมบูรณ์แบบข้ามทุกผังแป้นไทย

---

### 3.5 Latency Budget & Zero Allocation Guarantee
- ตรวจสอบความยาวโทเค็นล่วงหน้า (`token.len() <= 16`) ก่อนประมวลผล
- ใช้ byte-level ASCII predicate (`b.is_ascii_digit()`, `matches!(b, b'=' | b'<' | b'>')`) เพื่อเลี่ยงการสร้าง String หรือ Vec ใน hot path
- ไม่เรียก `segment::is_fully_known` ใน hot loop หากไม่ผ่าน Gate 1 Fast Match
- ควบคุมเวลารวมเฉลี่ยให้อยู่ในงบ $\le 6$ µs

---

## 4. แผนการตรวจสอบและเกณฑ์ประเมิน (Verification & Testing Strategy)

### 4.1 Unit Tests (Positive & Negative Pairs)
1. **Positive Pairs (ต้องแปลงถูกต้อง 100%)**:
   - `q < 0.05` $\leftrightarrow$ `ๆ ฒ จใจถม` $\rightarrow$ `q < 0.05`
   - `N = 0007` $\leftrightarrow$ `์ ช จจจง` $\rightarrow$ `N = 0007`
   - `p = 2` $\leftrightarrow$ `ย ช /` $\rightarrow$ `p = 2`
   - `(p < 0.05)` $\leftrightarrow$ `(ย ฒ จใจถ)` $\rightarrow$ `(p < 0.05)`
   - `q < 0.05,` $\leftrightarrow$ `ๆ ฒ จใจถม` $\rightarrow$ `q < 0.05,`
   - `F = 4.32`, `t = 2.15`, `r = -0.45`, `df = 28`
2. **Negative Pairs (ต้องคุ้มครอง ห้ามแปลงเด็ดขาด)**:
   - `ร = 5` (รัศมี = 5) $\rightarrow$ คงเป็น `ร = 5` (เพราะ `=` และ `5` ไม่ได้พิมพ์บนแป้นไทย)
   - `ก = 1` (ตัวเลือก ก = 1) $\rightarrow$ คงเป็น `ก = 1`
   - `กด = 1` (คำไทย "กด") $\rightarrow$ คงเดิม ไม่กลายเป็น `df = 1`
   - `มีหกกลุ่ม` $\rightarrow$ คงเดิม

### 4.2 Regression & Quality Gates
1. `mixed_typing_audit --cross-corpus examples/data/academic_context_holdout.tsv --check`: **32/32 (100%)**
2. `mixed_typing_audit --cross-discipline --check`: **$\ge 173/192$** (ห้ามถดถอย)
3. `false_positive_audit --check`: **$\le 120/50,800$**
4. `policy_latency`: **เฉลี่ย $\le 6.5$ µs**
