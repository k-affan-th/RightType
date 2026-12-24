/* RightType GitHub Pages: zero-dependency simulator, real screenshot gallery & live changelog */
(function () {
  "use strict";

  const REPO = "k-affan-th/RightType";
  const STORE_URL = "https://apps.microsoft.com/detail/9P0XS6XQLMNC";
  const MAC_URL = "https://github.com/lungkao/RightType-mac";
  const RELEASES_LATEST_URL = `https://github.com/${REPO}/releases/latest`;
  const RELEASE_API_URL = `https://api.github.com/repos/${REPO}/releases/latest`;
  const RELEASE_CACHE_KEY = "rt_latest_release_v1";
  const RELEASE_CACHE_TTL_MS = 15 * 60 * 1000;

  // Authentic Kedmanee <-> US QWERTY pairs from src/layout/kedmanee.rs
  const KEDMANEE_PAIRS = [
    ["`", "_"], ["1", "ๅ"], ["2", "/"], ["3", "-"], ["4", "ภ"], ["5", "ถ"], ["6", "ุ"],
    ["7", "ึ"], ["8", "ค"], ["9", "ต"], ["0", "จ"], ["-", "ข"], ["=", "ช"],
    ["~", "%"], ["!", "+"], ["@", "๑"], ["#", "๒"], ["$", "๓"], ["%", "๔"], ["^", "ู"],
    ["&", "฿"], ["*", "๕"], ["(", "๖"], [")", "๗"], ["_", "๘"], ["+", "๙"],
    ["q", "ๆ"], ["w", "ไ"], ["e", "ำ"], ["r", "พ"], ["t", "ะ"], ["y", "ั"], ["u", "ี"],
    ["i", "ร"], ["o", "น"], ["p", "ย"], ["[", "บ"], ["]", "ล"], ["\\", "ฃ"],
    ["Q", "๐"], ["W", '"'], ["E", "ฎ"], ["R", "ฑ"], ["T", "ธ"], ["Y", "ํ"], ["U", "๊"],
    ["I", "ณ"], ["O", "ฯ"], ["P", "ญ"], ["{", "ฐ"], ["}", ","], ["|", "ฅ"],
    ["a", "ฟ"], ["s", "ห"], ["d", "ก"], ["f", "ด"], ["g", "เ"], ["h", "้"], ["j", "่"],
    ["k", "า"], ["l", "ส"], [";", "ว"], ["'", "ง"],
    ["A", "ฤ"], ["S", "ฆ"], ["D", "ฏ"], ["F", "โ"], ["G", "ฌ"], ["H", "็"], ["J", "๋"],
    ["K", "ษ"], ["L", "ศ"], [":", "ซ"], ['"', "."],
    ["z", "ผ"], ["x", "ป"], ["c", "แ"], ["v", "อ"], ["b", "ิ"], ["n", "ื"], ["m", "ท"],
    [",", "ม"], [".", "ใ"], ["/", "ฝ"],
    ["Z", "("], ["X", ")"], ["C", "ฉ"], ["V", "ฮ"], ["B", "ฺ"], ["N", "์"], ["M", "?"],
    ["<", "ฒ"], [">", "ฬ"], ["?", "ฦ"]
  ];

  const EN_TO_TH = new Map();
  const TH_TO_EN = new Map();
  for (const [en, th] of KEDMANEE_PAIRS) {
    if (!EN_TO_TH.has(en)) EN_TO_TH.set(en, th);
    if (!TH_TO_EN.has(th)) TH_TO_EN.set(th, en);
  }

  // Sample protected vocabularies mapped to their toggleable domain pack
  const PROTECTED_EXACT = new Map([
    ["NaOH", "chem"], ["NaCl", "chem"], ["HCl", "chem"], ["H2SO4", "chem"],
    ["CaCO3", "chem"], ["CH3COOH", "chem"], ["C6H12O6", "chem"], ["CO2", "chem"],
    ["HPLC", "chem"], ["qPCR", "chem"], ["FTIR", "chem"],
    ["HbA1c", "med"], ["SpO2", "med"], ["eGFR", "med"], ["CrCl", "med"],
    ["ECG", "med"], ["CBC", "med"], ["mRNA", "med"], ["RT-PCR", "med"], ["ELISA", "med"],
    ["PyThaiNLP", "tech"], ["RightType", "tech"], ["DeepSeek", "tech"],
    ["PromptPay", "tech"], ["vLLM", "tech"], ["GitHub", "tech"]
  ]);

  const PROTECTED_LOWER = new Map([
    ["metformin", "med"], ["paracetamol", "med"], ["atorvastatin", "med"],
    ["amoxicillin", "med"], ["ibuprofen", "med"], ["omeprazole", "med"],
    ["losartan", "med"], ["flunarizine", "med"], ["insulin", "med"],
    ["ethanol", "chem"], ["methanol", "chem"], ["benzene", "chem"],
    ["kubernetes", "tech"], ["docker", "tech"], ["ollama", "tech"],
    ["python", "tech"], ["rust", "tech"], ["typescript", "tech"], ["react", "tech"],
    ["hello", "en"], ["answer", "en"], ["correct", "en"], ["windows", "en"],
    ["test", "en"], ["world", "en"], ["right", "en"], ["type", "en"], ["ok", "en"]
  ]);

  const GALLERY_ITEMS = [
    {
      id: "settings",
      light: "img/settings.png",
      dark: "img/settings-dark.png",
      isNew: false,
      th: ["ตั้งค่าหลัก", "เลือกโหมด Manual / Suggest / Auto ปรับระดับคำใบ้ที่เคอร์เซอร์ และลองพิมพ์ทดสอบได้ทันทีในหน้า Settings"],
      en: ["Main settings", "Choose Manual, Suggest, or Auto mode, tune cursor hints, and test typing right inside Settings."]
    },
    {
      id: "words",
      light: "img/words.png",
      dark: "img/words-dark.png",
      isNew: true,
      th: ["คลังคำศัพท์เฉพาะทาง", "เปิด-ปิดแยกคลังยาและการแพทย์, เคมีและห้องแล็บ, และไอทีและโค้ดได้ทันทีโดยไม่ต้องรีสตาร์ตแอป"],
      en: ["Domain word packs", "Toggle medical & drug names, chemistry & lab formulas, and tech terms independently with instant effect."]
    },
    {
      id: "apps",
      light: "img/apps-light.png",
      dark: "img/apps-dark.png",
      isNew: false,
      th: ["โหมดแยกตามแอป", "ตั้งให้ editor เข้า Code mode อัตโนมัติ ปิดตัวเองใน terminal และเลือกจำภาษาของแต่ละช่องได้"],
      en: ["Per-app modes", "Auto-enable Code mode in editors, stay out of terminals, and configure each app independently."]
    },
    {
      id: "palette",
      light: "img/palette-light.png",
      dark: "img/palette-dark.png",
      isNew: false,
      th: ["Command palette", "กด Ctrl+Alt+Space เพื่อซ่อมทั้งช่อง แปลง พ.ศ.↔ค.ศ. บาทเป็นตัวอักษร หรือสั่งหยุดชั่วคราว"],
      en: ["Command palette", "Press Ctrl+Alt+Space to fix a whole field, convert Thai dates or Baht text, or pause temporarily."]
    },
    {
      id: "tools",
      light: "img/tools-light.png",
      dark: "img/tools-dark.png",
      isNew: false,
      th: ["เครื่องมือคีย์บอร์ด", "ตรวจสุขภาพปุ่มค้าง Sticky Keys / Filter Keys เปิดโหมดเช็ดแป้นพิมพ์ ทดสอบปุ่ม และดูผังคีย์บอร์ด"],
      en: ["Keyboard tools", "Check stuck keys and Sticky/Filter Keys, lock keys to clean, test switches, or open the keymap."]
    },
    {
      id: "hotkeys",
      light: "img/hotkeys-th.png",
      dark: "img/hotkeys-dark.png",
      isNew: false,
      th: ["แป้นและปุ่มลัด", "ตรวจแป้นพิมพ์ที่ติดตั้งให้อัตโนมัติ (ไทย Kedmanee/Pattachote/Manoonchai · อังกฤษ US/UK/Dvorak/Colemak) และเปลี่ยนปุ่มลัดได้ทุกปุ่ม"],
      en: ["Layouts & hotkeys", "Auto-detects installed Thai & English layouts and lets you rebind every RightType shortcut."]
    },
    {
      id: "practice",
      light: "img/practice-th.png",
      dark: "img/practice-dark.png",
      isNew: false,
      th: ["ฝึกพิมพ์ภาษาไทย", "รองรับทั้งเกษมณี ปัตตโชติ และมนูญชัย พร้อมโหมดบทเรียน จับเวลา 60 วินาที และเกมคำตก"],
      en: ["Thai typing practice", "Supports Kedmanee, Pattachote, and Manoonchai with lessons, 60-second runs, and falling-word game."]
    },
    {
      id: "fixer",
      light: "img/fix-text-th.png",
      dark: "img/fix-text-dark.png",
      isNew: false,
      th: ["ซ่อมข้อความทีละชุด", "วางย่อหน้าที่พิมพ์ผิดภาษาเพื่อแก้เฉพาะคำที่ผิด โดยคงคำอังกฤษและศัพท์เฉพาะทางที่ถูกไว้ครบ"],
      en: ["Batch text fixer", "Paste mixed paragraphs to fix only the wrong-layout words while leaving valid terms untouched."]
    }
  ];

  // Simulator state
  const state = {
    mode: "auto",
    packs: { med: true, chem: true, tech: true },
    pendingOffer: null,
    lastFix: null,
    history: []
  };

  const I18N = {
    th: {
      pageTitle: "RightType | พิมพ์ผิดภาษา แก้ให้เอง",
      navDemo: "จำลองพิมพ์จริง",
      navShowcase: "แกลเลอรี",
      navInstall: "ติดตั้ง",
      navPrivacy: "ความเป็นส่วนตัว",
      heroTitle: "พิมพ์ผิดภาษา<br>แก้ให้เอง",
      heroSub: "ไม่ต้องคอยลบแล้วพิมพ์ใหม่เวลาลืมสลับภาษา ไทย ↔ อังกฤษ รองรับ Kedmanee · Pattachote · Manoonchai และ US · UK · Dvorak · Colemak ฟรี เปิดซอร์ส และไม่มีโค้ดออกอินเทอร์เน็ต",
      heroTrust: "ไม่ขึ้นเตือน SmartScreen · อัปเดตอัตโนมัติ · ไม่ออกเน็ต 100%",
      heroTryLink: "ลองพิมพ์จำลองด้านล่าง ↓",
      heroLiveLabel: "ตัวอย่างการแก้คำแบบเรียลไทม์",
      badgeAuthor: "พัฒนาโดย k-affan-th",
      badgeOffline: "ไม่มีโค้ดเครือข่าย",
      badgeFP: "แปลงคำถูกผิด 0 คำ",
      badgePacks: "คลังยา · เคมี · ไอที",
      detectWinX64: "ตรวจพบ: Windows (Intel / AMD x64)",
      detectWinArm: "ตรวจพบ: Windows ARM64 (Snapdragon)",
      detectMac: "ตรวจพบ: macOS (มีเวอร์ชันชุมชนโดยคุณ lungkao)",
      detectOther: "รองรับ Windows 10 / 11 (x64 และ ARM64)",
      ctaStoreRec: "ติดตั้งจาก Microsoft Store (แนะนำ)",
      ctaDownloadX64: "ดาวน์โหลดสำหรับ Windows (x64)",
      ctaDownloadArm: "ดาวน์โหลดสำหรับ ARM64",
      ctaMac: "เปิด RightType-mac (Community Port)",
      ctaSeeWin: "ดูไฟล์สำหรับ Windows",
      demoEyebrow: "จำลองการทำงานจริง",
      demoTitle: "ลองพิมพ์ผิดภาษาในช่องนี้ได้เลย",
      demoSub: "พิมพ์แล้วกด Space เหมือนใช้งานจริง หรือกดปุ่มคำตัวอย่างเพื่อทดสอบโหมดอัตโนมัติ / แนะนำ / กดแก้เอง",
      modeAuto: "อัตโนมัติ",
      modeSuggest: "แนะนำ",
      modeManual: "กดแก้เอง",
      simPlay: "เล่นตัวอย่างพิมพ์จริง",
      simStop: "หยุดตัวอย่าง",
      simClear: "ล้าง",
      simPlaceholder: "ลองพิมพ์ l;ylfu8iy[ แล้วกด Space หรือคลิกคำตัวอย่างด้านล่าง...",
      hintAuto: "โหมดอัตโนมัติ: พิมพ์แล้วกด Space เพื่อแก้ให้ทันที",
      hintSuggest: "โหมดแนะนำ: พิมพ์แล้วกด Tab หรือคลิกป้ายเพื่อรับคำแนะนำ",
      hintManual: "โหมดกดแก้เอง: ไม่แก้เองจนกว่าจะกด Shift+Backspace",
      packPillMed: "ยา/แพทย์",
      packPillChem: "เคมี",
      packPillTech: "ไอที",
      btnFixLast: "แก้คำล่าสุด",
      btnAccept: "รับคำแนะนำ",
      btnUndo: "ย้อนกลับ",
      demoDisclaimer: "* ตัวอย่างบนเว็บจำลองเฉพาะตารางแป้น Kedmanee และคลังตัวอย่างย่อ ส่วนแอปจริงทำงานในเครื่องพร้อมคลังคำไทย 61,600+ คำ คำอังกฤษ 90,000+ คำ และคลังศัพท์เฉพาะทางครบชุด",
      galleryEyebrow: "แกลเลอรี · ภาพจริงรุ่น 2.7.2",
      galleryTitle: "หน้าตาจริงของ RightType",
      gallerySub: "ภาพจับหน้าจอจากแอป Windows รุ่น 2.7.2 ทั้งโหมดสว่างและโหมดมืด กดลูกศรหรือคลิกภาพเพื่อขยายเต็มจอ",
      zoomHint: "คลิกเพื่อขยาย",
      btnZoomFull: "ดูภาพเต็มจอ ↗",
      badgeNew: "ใหม่",
      themeLight: "โหมดสว่าง",
      themeDark: "โหมดมืด",
      tagNew272: "ใหม่ใน 2.7.2",
      installEyebrow: "ติดตั้งง่าย",
      installTitle: "เลือกวิธีที่เหมาะกับเครื่องของคุณ",
      installSub: "ไม่จำเป็นต้องใช้ GitHub เป็น กดปุ่มที่ตรงกับคอมพิวเตอร์ของคุณแล้วติดตั้งได้ทันที",
      recTag: "แนะนำที่สุด · ผู้ใช้ทั่วไป",
      storeDesc: "กดติดตั้งปุ่มเดียวจบ เลือกรุ่นให้ตรงเครื่องอัตโนมัติ (ทั้ง Intel/AMD และ Snapdragon ARM64) ไม่ขึ้นเตือน SmartScreen และอัปเดตเอง",
      storeBtn: "เปิดใน Microsoft Store",
      directTag: "ไม่มี Store · โหลดไฟล์ตรง",
      directTitle: "ดาวน์โหลดไฟล์สำหรับ Windows",
      x64Name: "คอม Windows ทั่วไป",
      x64Sub: "Intel / AMD (x64) · คนส่วนใหญ่ใช้รุ่นนี้",
      armName: "คอม Windows ชิป ARM",
      armSub: "Snapdragon / Copilot+ PC (ARM64)",
      btnSetup: "ตัวติดตั้ง (.exe)",
      btnZip: "พกพา (.zip)",
      directNote: 'ไม่ต้องใช้สิทธิ์ admin · อัปเดตต่อจากใน Settings ได้ · ถ้าขึ้นเตือน SmartScreen ให้กด <strong>More info → Run anyway</strong>',
      allReleases: "ดูหน้า Releases ทั้งหมด",
      cliTitle: "สาย Terminal / Developer",
      cliSub: "คัดลอกคำสั่งแล้ววางใน PowerShell หรือ Windows Terminal",
      copy: "คัดลอก",
      copied: "คัดลอกแล้ว",
      trustEyebrow: "มั่นใจได้",
      trustTitle: "เร็ว แม่น และปลอดภัยต่อข้อมูลของคุณ",
      f1Title: "ไม่แก้คำถูกให้ผิด",
      f1Desc: "ทดสอบกับคำไทย 61,600+ คำ และวลี 200,000 วลี แปลงผิด 0 ครั้ง พร้อมแทนข้อความทีเดียวไม่เพี้ยนใน Word",
      f2Title: "คลังศัพท์เฉพาะทาง",
      f2Desc: "รองรับชื่อยา/แพทย์ (~1,480 ชื่อ), สูตรเคมีและค่าแล็บ (<code>NaOH</code>, <code>HbA1c</code>) และศัพท์ไอที เปิด-ปิดแยกคลังได้ใน Settings",
      f3Title: "ไม่ออกเน็ต 100%",
      f3Desc: "ไม่มีโค้ดเครือข่าย ไม่มี telemetry ตรวจได้จาก <code>Cargo.lock</code> และปิดตัวเองอัตโนมัติในช่องรหัสผ่าน, terminal และเกมเต็มจอ",
      f4Title: "เครื่องมือคีย์บอร์ดครบ",
      f4Desc: "ฝึกพิมพ์ไทย ทดสอบปุ่ม โหมดเช็ดแป้นพิมพ์ Command palette, Snippets, สูตรคณิตศาสตร์ และสลับภาษาด้วยแตะ CapsLock",
      fullGuide: "คู่มือฉบับเต็ม",
      clEyebrow: "อัปเดตล่าสุด",
      clTitle: "ประวัติการเปลี่ยนแปลง (Changelog)",
      clSub: "ดึงจากไฟล์ CHANGELOG.md โดยตรง กดแต่ละเวอร์ชันเพื่ออ่านรายละเอียด",
      clMore: "ดูเวอร์ชันเก่ากว่า",
      clLess: "ซ่อนเวอร์ชันเก่า",
      clFull: "เปิด CHANGELOG.md เต็มบน GitHub ↗",
      supportEyebrow: "สนับสนุน",
      supportTitle: "ฟรีและเปิดซอร์ส 100%",
      supportSub: "หาก RightType ช่วยให้งานคุณสะดวกขึ้น ร่วมสนับสนุนค่ากาแฟได้ตามสะดวกครับ",
      footerBuiltBy: "พัฒนาโดย",
      packMed: "คลังยา/แพทย์",
      packChem: "คลังเคมี",
      packTech: "คลังไอที",
      packEn: "คำอังกฤษ",
      toastPack: (name, on) => `${on ? "เปิด" : "ปิด"}${name}แล้ว`,
      toastUndo: "ย้อนการแก้ล่าสุดแล้ว",
      pillKept: (w, lbl) => `✓ คง ${w} (${lbl})`,
      pillFixed: (a, b) => `แก้แล้ว: ${a} → ${b}`,
      pillOffer: (a, b) => `${a} → ${b} · กด Tab`,
      pillManualHint: (w) => `โหมดกดแก้เอง: กด Shift+⌫ เพื่อแก้ ${w}`,
      heroTyping: "กำลังพิมพ์…",
      heroFixed: "แก้ 1 คำ · Shift+⌫",
      heroKept: "✓ คลังยา/เคมี"
    },
    en: {
      pageTitle: "RightType | Wrong keyboard layout? Fixed automatically.",
      navDemo: "Live simulator",
      navShowcase: "Gallery",
      navInstall: "Install",
      navPrivacy: "Privacy",
      heroTitle: "Wrong layout?<br>Fixed automatically.",
      heroSub: "Stop deleting and retyping when you forget to switch Thai ↔ English. Supports Kedmanee, Pattachote, Manoonchai and US, UK, Dvorak, Colemak. Free, open source, and zero network code.",
      heroTrust: "No SmartScreen warning · Auto-updates · 100% offline",
      heroTryLink: "Try the live simulator ↓",
      heroLiveLabel: "Live correction preview",
      badgeAuthor: "Built by k-affan-th",
      badgeOffline: "Zero network code",
      badgeFP: "0 false positives",
      badgePacks: "Drugs · Chem · Tech",
      detectWinX64: "Detected: Windows (Intel / AMD x64)",
      detectWinArm: "Detected: Windows ARM64 (Snapdragon)",
      detectMac: "Detected: macOS (community port by lungkao available)",
      detectOther: "Supports Windows 10 / 11 (x64 & ARM64)",
      ctaStoreRec: "Get from Microsoft Store (Recommended)",
      ctaDownloadX64: "Download for Windows (x64)",
      ctaDownloadArm: "Download for ARM64",
      ctaMac: "Open RightType-mac (Community Port)",
      ctaSeeWin: "See Windows downloads",
      demoEyebrow: "Live simulator",
      demoTitle: "Type wrong-layout text right in the field",
      demoSub: "Type and press Space just like in the desktop app, or click a sample chip to try Auto / Suggest / Manual modes.",
      modeAuto: "Auto",
      modeSuggest: "Suggest",
      modeManual: "Manual",
      simPlay: "Play live demo",
      simStop: "Stop demo",
      simClear: "Clear",
      simPlaceholder: "Try typing l;ylfu8iy[ then press Space, or click a sample below...",
      hintAuto: "Auto mode: press Space to fix wrong-layout words in-place",
      hintSuggest: "Suggest mode: press Tab or click the pill to accept",
      hintManual: "Manual mode: untouched until you press Shift+Backspace",
      packPillMed: "Medical",
      packPillChem: "Chemistry",
      packPillTech: "Tech",
      btnFixLast: "Fix last word",
      btnAccept: "Accept offer",
      btnUndo: "Undo",
      demoDisclaimer: "* Browser simulator uses the Kedmanee map and a small sample dictionary. The desktop app runs locally with 61,600+ Thai words, 90,000+ English words, and full domain packs.",
      galleryEyebrow: "Gallery · Real 2.7.2 UI",
      galleryTitle: "See RightType in action",
      gallerySub: "Real screenshots captured from the Windows 2.7.2 app in light and dark modes. Use arrows or click any image to zoom.",
      zoomHint: "Click to zoom",
      btnZoomFull: "View fullscreen ↗",
      badgeNew: "NEW",
      themeLight: "Light mode",
      themeDark: "Dark mode",
      tagNew272: "New in 2.7.2",
      installEyebrow: "Easy setup",
      installTitle: "Pick the installer for your PC",
      installSub: "No GitHub experience needed. Click the option matching your device.",
      recTag: "Recommended · Everyday users",
      storeDesc: "One-click install. Automatically picks Intel/AMD or Snapdragon ARM64, skips SmartScreen warnings, and keeps itself updated.",
      storeBtn: "Open in Microsoft Store",
      directTag: "No Store · Direct file",
      directTitle: "Direct Windows downloads",
      x64Name: "Standard Windows PC",
      x64Sub: "Intel / AMD (x64), most PCs",
      armName: "ARM Windows PC",
      armSub: "Snapdragon / Copilot+ PC (ARM64)",
      btnSetup: "Installer (.exe)",
      btnZip: "Portable (.zip)",
      directNote: 'No admin rights required · Update later from Settings · If SmartScreen appears, click <strong>More info → Run anyway</strong>',
      allReleases: "Browse all Releases",
      cliTitle: "Terminal / Developer",
      cliSub: "Copy and paste into PowerShell or Windows Terminal",
      copy: "Copy",
      copied: "Copied",
      trustEyebrow: "Built for trust",
      trustTitle: "Fast, accurate, and private by design",
      f1Title: "Zero false positives",
      f1Desc: "Tested against 61,600+ Thai words and 200,000 phrases with 0 wrongly changed words. Atomic replacement keeps Word clean.",
      f2Desc: "Includes ~1,480 drug & medical names, chemical formulas & lab markers (<code>NaOH</code>, <code>HbA1c</code>), and tech terms (toggleable per pack).",
      f3Title: "100% offline",
      f3Desc: "Zero network code and zero telemetry (verifiable in <code>Cargo.lock</code>). Automatically pauses in password fields, terminals, and full-screen games.",
      f4Title: "Full keyboard toolkit",
      f4Desc: "Thai typing practice, key tester, keyboard-cleaning lock, Command palette, snippets, math shortcuts, and tap-CapsLock language switching.",
      fullGuide: "Full guide",
      clEyebrow: "What's new",
      clTitle: "Release Changelog",
      clSub: "Loaded directly from CHANGELOG.md. Expand any version for full release notes.",
      clMore: "Show older releases",
      clLess: "Hide older releases",
      clFull: "Open full CHANGELOG.md on GitHub ↗",
      supportEyebrow: "Support",
      supportTitle: "100% free and open source",
      supportSub: "If RightType saves you time, a coffee tip is always appreciated.",
      footerBuiltBy: "Built by",
      packMed: "Medical pack",
      packChem: "Chemistry pack",
      packTech: "Tech pack",
      packEn: "English word",
      toastPack: (name, on) => `${on ? "Enabled" : "Disabled"} ${name}`,
      toastUndo: "Undid last replacement",
      pillKept: (w, lbl) => `✓ Kept ${w} (${lbl})`,
      pillFixed: (a, b) => `Fixed: ${a} → ${b}`,
      pillOffer: (a, b) => `${a} → ${b} · Tab`,
      pillManualHint: (w) => `Manual mode: press Shift+⌫ to fix ${w}`,
      heroTyping: "Typing…",
      heroFixed: "Fixed 1 word · Shift+⌫",
      heroKept: "✓ Domain pack"
    }
  };

  let currentLang = document.documentElement.dataset.lang === "en" ? "en" : "th";
  let currentSlide = 0;
  let galleryTheme = document.documentElement.dataset.theme === "dark" ? "dark" : "light";
  let detectedEnv = { os: "other", arch: "x64" };
  let releaseData = null;
  let changelogExpandedAll = false;

  function t(key) {
    return (I18N[currentLang] && I18N[currentLang][key]) || I18N.th[key] || key;
  }

  function packLabel(p) {
    if (p === "med") return t("packMed");
    if (p === "chem") return t("packChem");
    if (p === "tech") return t("packTech");
    if (p === "en") return t("packEn");
    return "";
  }

  function flipWord(word) {
    const hasThai = /[\u0E00-\u0E7F]/.test(word);
    const hasAscii = /[A-Za-z]/.test(word);
    if (hasThai && hasAscii) return word;
    let out = "";
    if (hasThai) {
      for (const ch of word) out += TH_TO_EN.get(ch) ?? ch;
    } else {
      for (const ch of word) out += EN_TO_TH.get(ch) ?? ch;
    }
    return out;
  }

  function analyzeWord(word) {
    if (!word) return { kind: "empty", out: word, reason: "" };
    if (/[\u0E00-\u0E7F]/.test(word) && /[?!]$/.test(word)) {
      return { kind: "keep", out: word, reason: "" };
    }
    if (PROTECTED_EXACT.has(word)) {
      const pack = PROTECTED_EXACT.get(word);
      if (pack === "en" || state.packs[pack]) return { kind: "kept", out: word, reason: pack };
    }
    const lower = word.toLowerCase();
    if (PROTECTED_LOWER.has(lower)) {
      const pack = PROTECTED_LOWER.get(lower);
      if (pack === "en" || state.packs[pack]) return { kind: "kept", out: word, reason: pack };
    }
    const converted = flipWord(word);
    if (converted !== word) {
      return { kind: "convert", out: converted, reason: /[\u0E00-\u0E7F]/.test(word) ? "th2en" : "en2th" };
    }
    return { kind: "keep", out: word, reason: "" };
  }

  function syncSimUI() {
    document.querySelectorAll("#sim-mode-seg .seg-btn").forEach((btn) => {
      const active = btn.dataset.mode === state.mode;
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-selected", active ? "true" : "false");
    });

    const simHint = document.getElementById("sim-mode-hint");
    if (simHint) {
      simHint.textContent = state.mode === "auto" ? t("hintAuto")
        : state.mode === "suggest" ? t("hintSuggest") : t("hintManual");
    }

    document.querySelectorAll(".pack-pill[data-pack]").forEach((btn) => {
      const k = btn.dataset.pack;
      const on = Boolean(state.packs[k]);
      btn.classList.toggle("active", on);
      const base = k === "med" ? t("packPillMed") : k === "chem" ? t("packPillChem") : t("packPillTech");
      btn.textContent = `${on ? "✓" : "○"} ${base}`;
    });

    const acceptBtn = document.getElementById("sim-btn-accept");
    const undoBtn = document.getElementById("sim-btn-undo");
    if (acceptBtn) acceptBtn.disabled = !state.pendingOffer;
    if (undoBtn) undoBtn.disabled = !state.lastFix;
  }

  function showFloatPill(text, opts = {}) {
    const pill = document.getElementById("sim-float-pill");
    const txt = document.getElementById("sim-float-text");
    const act = document.getElementById("sim-float-action");
    if (!pill || !txt || !act) return;
    txt.textContent = text;
    pill.classList.toggle("kept", Boolean(opts.kept));
    if (opts.actionLabel && typeof opts.onAction === "function") {
      act.textContent = opts.actionLabel;
      act.hidden = false;
      act.onclick = opts.onAction;
    } else {
      act.hidden = true;
      act.onclick = null;
    }
    pill.hidden = false;
  }

  function hideFloatPill() {
    const pill = document.getElementById("sim-float-pill");
    if (pill) pill.hidden = true;
  }

  function pushLog(entry) {
    state.history.unshift(entry);
    if (state.history.length > 6) state.history.pop();
    renderLog();
  }

  function renderLog() {
    const wrap = document.getElementById("sim-log");
    if (!wrap) return;
    wrap.innerHTML = "";
    state.history.forEach((tk) => {
      const chip = document.createElement("span");
      chip.className = "token-chip" + (tk.kept ? " kept" : "");
      if (tk.kept) {
        const lbl = packLabel(tk.reason);
        chip.textContent = lbl ? `✓ ${tk.input} (${lbl})` : `✓ ${tk.input}`;
      } else {
        chip.textContent = `${tk.input} → ${tk.out}`;
      }
      wrap.appendChild(chip);
    });
  }

  function pulseField(el) {
    if (!el) return;
    el.classList.remove("flash");
    void el.offsetWidth;
    el.classList.add("flash");
  }

  function findWordBefore(value, pos) {
    let end = pos;
    while (end > 0 && /\s/.test(value[end - 1])) end--;
    let start = end;
    while (start > 0 && !/\s/.test(value[start - 1])) start--;
    return { start, end, word: value.slice(start, end) };
  }

  function replaceRange(el, start, end, replacement) {
    const prevEnd = el.selectionEnd ?? el.value.length;
    el.value = el.value.slice(0, start) + replacement + el.value.slice(end);
    const delta = replacement.length - (end - start);
    const nextPos = Math.max(start + replacement.length, prevEnd + delta);
    try { el.setSelectionRange(nextPos, nextPos); } catch (_) {}
    pulseField(el);
  }

  function acceptPendingOffer() {
    const input = document.getElementById("sim-input");
    const offer = state.pendingOffer;
    if (!input || !offer) return;
    replaceRange(input, offer.start, offer.end, offer.converted);
    state.lastFix = { start: offer.start, end: offer.start + offer.converted.length, before: offer.original, after: offer.converted };
    state.pendingOffer = null;
    pushLog({ input: offer.original, out: offer.converted, kept: false, reason: "accept" });
    showFloatPill(t("pillFixed")(offer.original, offer.converted), { actionLabel: t("btnUndo"), onAction: undoLastFix });
    syncSimUI();
  }

  function undoLastFix() {
    const input = document.getElementById("sim-input");
    const fix = state.lastFix;
    if (!input || !fix) return;
    if (input.value.slice(fix.start, fix.end) === fix.after) {
      replaceRange(input, fix.start, fix.end, fix.before);
    }
    state.lastFix = null;
    showFloatPill(t("toastUndo"), { kept: true });
    syncSimUI();
  }

  function fixLastWordNow() {
    const input = document.getElementById("sim-input");
    if (!input) return;
    const pos = input.selectionStart ?? input.value.length;
    const { start, end, word } = findWordBefore(input.value, pos);
    if (!word) return;
    const flipped = flipWord(word);
    if (flipped === word) return;
    replaceRange(input, start, end, flipped);
    state.pendingOffer = null;
    state.lastFix = { start, end: start + flipped.length, before: word, after: flipped };
    pushLog({ input: word, out: flipped, kept: false, reason: "manual" });
    showFloatPill(t("pillFixed")(word, flipped), { actionLabel: t("btnUndo"), onAction: undoLastFix });
    syncSimUI();
  }

  function processBoundary(el, boundaryPos) {
    const { start, end, word } = findWordBefore(el.value, boundaryPos);
    if (!word) return;
    const res = analyzeWord(word);
    if (res.kind === "kept") {
      state.pendingOffer = null;
      pushLog({ input: word, out: word, kept: true, reason: res.reason });
      showFloatPill(t("pillKept")(word, packLabel(res.reason)), { kept: true });
      syncSimUI();
      return;
    }
    if (res.kind !== "convert") return;

    if (state.mode === "auto") {
      replaceRange(el, start, end, res.out);
      state.pendingOffer = null;
      state.lastFix = { start, end: start + res.out.length, before: word, after: res.out };
      pushLog({ input: word, out: res.out, kept: false, reason: res.reason });
      showFloatPill(t("pillFixed")(word, res.out), { actionLabel: t("btnUndo"), onAction: undoLastFix });
    } else if (state.mode === "suggest") {
      state.pendingOffer = { start, end, original: word, converted: res.out };
      showFloatPill(t("pillOffer")(word, res.out), { actionLabel: "Tab ↵", onAction: acceptPendingOffer });
    } else {
      state.pendingOffer = null;
      showFloatPill(t("pillManualHint")(word), { actionLabel: "Shift+⌫", onAction: fixLastWordNow });
    }
    syncSimUI();
  }

  // Auto-type demo inside #sim-input
  let simDemoTimer = null;
  let simPlaying = false;
  function stopSimDemo() {
    if (simDemoTimer) clearTimeout(simDemoTimer);
    simDemoTimer = null;
    simPlaying = false;
    const btn = document.getElementById("sim-play");
    if (btn) btn.innerHTML = `▶ <span>${t("simPlay")}</span>`;
  }

  function startSimDemo() {
    const input = document.getElementById("sim-input");
    if (!input) return;
    if (simPlaying) { stopSimDemo(); return; }
    simPlaying = true;
    const btn = document.getElementById("sim-play");
    if (btn) btn.innerHTML = `■ <span>${t("simStop")}</span>`;

    input.value = "";
    state.pendingOffer = null;
    state.lastFix = null;
    state.history = [];
    renderLog();
    hideFloatPill();
    syncSimUI();

    const words = ["l;ylfu8iy[", "แนพพำแะ", "metformin", "NaOH"];
    let wIdx = 0;
    let cIdx = 0;

    const tick = () => {
      if (!simPlaying) return;
      if (wIdx >= words.length) { stopSimDemo(); return; }
      const w = words[wIdx];
      if (cIdx < w.length) {
        input.value += w[cIdx++];
        simDemoTimer = setTimeout(tick, 75);
      } else {
        input.value += " ";
        processBoundary(input, input.value.length - 1);
        wIdx++;
        cIdx = 0;
        if (state.mode === "suggest" && state.pendingOffer) {
          simDemoTimer = setTimeout(() => {
            if (!simPlaying) return;
            acceptPendingOffer();
            simDemoTimer = setTimeout(tick, 520);
          }, 560);
        } else if (state.mode === "manual" && analyzeWord(w).kind === "convert") {
          simDemoTimer = setTimeout(() => {
            if (!simPlaying) return;
            fixLastWordNow();
            simDemoTimer = setTimeout(tick, 520);
          }, 560);
        } else {
          simDemoTimer = setTimeout(tick, 520);
        }
      }
    };
    simDemoTimer = setTimeout(tick, 180);
  }

  // Hero animated live-typing preview
  let heroPaused = window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  let heroTimer = null;
  const HERO_SCENARIOS = [
    { raw: "l;ylfu8iy[", out: "สวัสดีครับ", kind: "fix" },
    { raw: "แนพพำแะ", out: "correct", kind: "fix" },
    { raw: "lj'wa]N,k.shsojvp", out: "ส่งไฟล์มาให้หน่อย", kind: "fix" },
    { raw: "metformin · NaOH", out: "metformin · NaOH", kind: "kept" }
  ];

  function startHeroLoop() {
    const typedEl = document.getElementById("hero-typed");
    const fieldEl = typedEl ? typedEl.closest(".hero-live-field") : null;
    const pillEl = document.getElementById("hero-pill");
    const pillTxt = document.getElementById("hero-pill-text");
    const pillKey = document.getElementById("hero-pill-key");
    const dots = document.querySelectorAll("#hero-dots span");
    if (!typedEl || !pillEl || !pillTxt || !pillKey) return;

    if (heroPaused) {
      typedEl.textContent = "สวัสดีครับ";
      pillEl.classList.remove("kept");
      pillTxt.textContent = t("heroFixed");
      pillKey.textContent = "Shift+⌫";
      return;
    }

    let sIdx = 0;
    let cIdx = 0;
    let phase = "typing";

    const step = () => {
      if (heroPaused) return;
      const sc = HERO_SCENARIOS[sIdx];
      dots.forEach((d, i) => d.classList.toggle("active", i === sIdx));

      if (phase === "typing") {
        if (cIdx === 0) {
          pillEl.classList.remove("kept");
          pillTxt.textContent = t("heroTyping");
          pillKey.textContent = "Space";
        }
        if (cIdx < sc.raw.length) {
          cIdx++;
          typedEl.textContent = sc.raw.slice(0, cIdx);
          heroTimer = setTimeout(step, 80);
        } else {
          phase = "morph";
          heroTimer = setTimeout(step, 380);
        }
      } else if (phase === "morph") {
        typedEl.textContent = sc.out;
        if (fieldEl) pulseField(fieldEl);
        if (sc.kind === "kept") {
          pillEl.classList.add("kept");
          pillTxt.textContent = t("heroKept");
          pillKey.textContent = "OK";
        } else {
          pillEl.classList.remove("kept");
          pillTxt.textContent = t("heroFixed");
          pillKey.textContent = "Shift+⌫";
        }
        phase = "next";
        heroTimer = setTimeout(step, 1900);
      } else {
        sIdx = (sIdx + 1) % HERO_SCENARIOS.length;
        cIdx = 0;
        phase = "typing";
        typedEl.textContent = "";
        heroTimer = setTimeout(step, 260);
      }
    };
    clearTimeout(heroTimer);
    heroTimer = setTimeout(step, 400);
  }

  // Real 2.7.2 Screenshot Gallery (dual Light + Dark themes)
  function gallerySrc(item) {
    return galleryTheme === "dark" ? item.dark : item.light;
  }

  function syncGalleryThemeSeg() {
    document.querySelectorAll("#gallery-theme-seg .seg-btn").forEach((btn) => {
      const active = btn.dataset.gtheme === galleryTheme;
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-selected", active ? "true" : "false");
    });
  }

  function setGalleryTheme(theme) {
    galleryTheme = theme === "dark" ? "dark" : "light";
    syncGalleryThemeSeg();
    renderGalleryThumbs();
    selectSlide(currentSlide);
  }

  function renderGalleryThumbs() {
    const wrap = document.getElementById("gallery-thumbs");
    if (!wrap) return;
    wrap.innerHTML = "";
    GALLERY_ITEMS.forEach((item, idx) => {
      const [title] = item[currentLang];
      const btn = document.createElement("button");
      btn.type = "button";
      btn.role = "tab";
      btn.className = "thumb-card" + (idx === currentSlide ? " active" : "");
      btn.setAttribute("aria-selected", idx === currentSlide ? "true" : "false");
      btn.innerHTML = `
        <div class="thumb-img-wrap">
          <img src="${gallerySrc(item)}" alt="${escapeHtml(title)}" loading="lazy">
          ${item.isNew ? `<span class="thumb-badge-new">${t("badgeNew")}</span>` : ""}
        </div>
        <span class="thumb-title">${escapeHtml(title)}</span>
      `;
      btn.addEventListener("click", () => selectSlide(idx));
      wrap.appendChild(btn);
    });
  }

  function updateLightboxContent() {
    const lbImg = document.getElementById("lightbox-img");
    const lbCap = document.getElementById("lightbox-caption");
    const item = GALLERY_ITEMS[currentSlide];
    const [title, desc] = item[currentLang];
    const tag = item.isNew ? t("tagNew272") : (galleryTheme === "dark" ? t("themeDark") : t("themeLight"));
    if (lbImg) {
      lbImg.src = gallerySrc(item);
      lbImg.alt = title;
    }
    if (lbCap) lbCap.textContent = `${currentSlide + 1} / ${GALLERY_ITEMS.length} · ${title} (${tag}): ${desc}`;
  }

  function selectSlide(idx) {
    const total = GALLERY_ITEMS.length;
    currentSlide = ((idx % total) + total) % total;
    const item = GALLERY_ITEMS[currentSlide];
    const [title, desc] = item[currentLang];
    const tag = item.isNew ? t("tagNew272") : (galleryTheme === "dark" ? t("themeDark") : t("themeLight"));

    const img = document.getElementById("gallery-img");
    const titleEl = document.getElementById("gallery-title");
    const tagEl = document.getElementById("gallery-tag");
    const descEl = document.getElementById("gallery-desc");
    const counterEl = document.getElementById("gallery-counter");

    if (img) {
      img.src = gallerySrc(item);
      img.alt = title;
    }
    if (titleEl) titleEl.textContent = title;
    if (tagEl) {
      tagEl.textContent = tag;
      tagEl.classList.toggle("is-new", item.isNew);
    }
    if (descEl) descEl.textContent = desc;
    if (counterEl) counterEl.textContent = `${currentSlide + 1} / ${total}`;

    document.querySelectorAll("#gallery-thumbs .thumb-card").forEach((card, i) => {
      const active = i === currentSlide;
      card.classList.toggle("active", active);
      card.setAttribute("aria-selected", active ? "true" : "false");
    });

    const lightbox = document.getElementById("lightbox");
    if (lightbox && !lightbox.hidden) updateLightboxContent();
  }

  function openLightbox() {
    const lightbox = document.getElementById("lightbox");
    if (!lightbox) return;
    updateLightboxContent();
    lightbox.hidden = false;
  }

  // Safe HTML escaping + inline markdown formatting for CHANGELOG.md
  function escapeHtml(str) {
    return String(str)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  function formatInlineMd(text) {
    let s = escapeHtml(text);
    s = s.replace(/`([^`]+)`/g, "<code>$1</code>");
    s = s.replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
    return s;
  }

  function parseChangelog(md) {
    const releases = [];
    let current = null;
    let group = null;
    const lines = md.replace(/\r\n/g, "\n").split("\n");

    for (const rawLine of lines) {
      const verMatch = rawLine.match(/^##\s+\[([^\]]+)\]\s*(?:[-–—]\s*(.*))?$/);
      if (verMatch) {
        if (current) releases.push(current);
        current = { version: verMatch[1].trim(), date: (verMatch[2] || "").trim(), groups: [] };
        group = null;
        continue;
      }
      if (!current) continue;

      const secMatch = rawLine.match(/^###\s+(.+)$/);
      if (secMatch) {
        group = { title: secMatch[1].trim(), items: [] };
        current.groups.push(group);
        continue;
      }

      const bulletMatch = rawLine.match(/^-\s+(.+)$/);
      if (bulletMatch) {
        if (!group) {
          group = { title: "Changes", items: [] };
          current.groups.push(group);
        }
        group.items.push(bulletMatch[1].trim());
        continue;
      }

      // Wrapped continuation line for previous bullet
      const contMatch = rawLine.match(/^\s{2,}(\S.*)$/);
      if (contMatch && group && group.items.length > 0) {
        group.items[group.items.length - 1] += " " + contMatch[1].trim();
      }
    }
    if (current) releases.push(current);
    return releases.filter((r) => r.groups.some((g) => g.items.length > 0));
  }

  let parsedReleases = [];
  function renderChangelog() {
    const list = document.getElementById("changelog-list");
    const moreBtn = document.getElementById("changelog-more");
    if (!list || parsedReleases.length === 0) return;

    const VISIBLE_DEFAULT = 4;
    const showList = changelogExpandedAll ? parsedReleases : parsedReleases.slice(0, VISIBLE_DEFAULT);

    list.innerHTML = showList.map((rel, idx) => {
      const isLatest = idx === 0;
      const groupsHtml = rel.groups.map((g) => {
        const lower = g.title.toLowerCase();
        const catCls = lower.includes("add") ? "cat-added"
          : lower.includes("fix") ? "cat-fixed" : "";
        const itemsHtml = g.items.map((item) => `<li>${formatInlineMd(item)}</li>`).join("");
        return `
          <div class="cl-group">
            <span class="cl-cat ${catCls}">${escapeHtml(g.title)}</span>
            <ul>${itemsHtml}</ul>
          </div>
        `;
      }).join("");

      return `
        <details class="cl-card"${isLatest ? " open" : ""}>
          <summary class="cl-summary">
            <div class="cl-head-left">
              <span class="cl-ver${isLatest ? " latest" : ""}">v${escapeHtml(rel.version)}</span>
              ${isLatest ? `<span class="cl-badge-latest">${currentLang === "th" ? "ล่าสุด" : "Latest"}</span>` : ""}
            </div>
            <div class="cl-head-right">
              <span class="cl-date">${escapeHtml(rel.date)}</span>
              <span class="cl-chev" aria-hidden="true">⌄</span>
            </div>
          </summary>
          <div class="cl-body">${groupsHtml}</div>
        </details>
      `;
    }).join("");

    if (moreBtn) {
      const hasMore = parsedReleases.length > VISIBLE_DEFAULT;
      moreBtn.hidden = !hasMore;
      const remaining = parsedReleases.length - VISIBLE_DEFAULT;
      moreBtn.textContent = changelogExpandedAll
        ? t("clLess")
        : `${t("clMore")} (+${remaining})`;
    }
  }

  async function loadChangelog() {
    try {
      const res = await fetch("CHANGELOG.md");
      if (!res.ok) return;
      const md = await res.text();
      parsedReleases = parseChangelog(md);
      renderChangelog();
    } catch (_) {
      // Static fallback already rendered in index.html
    }
  }

  function applyLang(lang) {
    currentLang = lang === "en" ? "en" : "th";
    document.documentElement.lang = currentLang;
    document.documentElement.dataset.lang = currentLang;
    try { localStorage.setItem("rt_lang", currentLang); } catch (_) {}
    document.title = t("pageTitle");

    const toggle = document.getElementById("lang-toggle");
    if (toggle) toggle.textContent = currentLang === "th" ? "EN" : "ไทย";

    document.querySelectorAll("[data-i18n]").forEach((el) => {
      const key = el.getAttribute("data-i18n");
      if (!key || !(key in I18N[currentLang])) return;
      if (key === "heroTitle" || key === "directNote" || key === "f2Desc" || key === "f3Desc") {
        el.innerHTML = t(key);
      } else {
        el.textContent = t(key);
      }
    });

    const simInput = document.getElementById("sim-input");
    if (simInput) simInput.placeholder = t("simPlaceholder");

    updateDetectUI();
    renderGalleryThumbs();
    selectSlide(currentSlide);
    syncSimUI();
    renderLog();
    if (parsedReleases.length > 0) renderChangelog();
  }

  function applyTheme(dark) {
    const theme = dark ? "dark" : "light";
    document.documentElement.dataset.theme = theme;
    try { localStorage.setItem("rt_theme", theme); } catch (_) {}
    const heroImg = document.getElementById("hero-preview-img");
    if (heroImg) heroImg.src = dark ? "img/settings-dark.png" : "img/settings.png";
    setGalleryTheme(theme);
  }

  async function detectSystem() {
    const ua = navigator.userAgent || "";
    const plat = navigator.platform || "";
    let os = "other";
    let arch = "x64";

    if (/Windows/i.test(ua) || /Win/i.test(plat)) {
      os = "windows";
      if (/ARM64|WOW64.*ARM/i.test(ua)) arch = "arm64";
    } else if (/Macintosh|Mac OS X/i.test(ua) || /Mac/i.test(plat)) {
      os = "mac";
    }

    if (navigator.userAgentData && typeof navigator.userAgentData.getHighEntropyValues === "function") {
      try {
        const hints = await navigator.userAgentData.getHighEntropyValues(["platform", "architecture"]);
        if (/Windows/i.test(hints.platform || "")) {
          os = "windows";
          if ((hints.architecture || "").toLowerCase() === "arm") arch = "arm64";
          else if ((hints.architecture || "").toLowerCase() === "x86") arch = "x64";
        } else if (/macOS/i.test(hints.platform || "")) {
          os = "mac";
        }
      } catch (_) {}
    }

    detectedEnv = { os, arch };
    updateDetectUI();
  }

  function formatSize(bytes) {
    if (!bytes || !Number.isFinite(bytes)) return "";
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  }

  function findAsset(assets, suffix) {
    return (assets || []).find((a) => a && typeof a.name === "string" && a.name.endsWith(suffix));
  }

  function applyReleaseAssets(data) {
    releaseData = data;
    if (!data) return;

    const verEl = document.getElementById("nav-version");
    if (verEl && data.tag_name) verEl.textContent = data.tag_name;

    const assets = data.assets || [];
    const bindings = [
      ["dl-x64-exe", "size-x64-exe", "-setup.exe", (a) => !a.name.includes("arm64")],
      ["dl-x64-zip", "size-x64-zip", "-x64.zip", () => true],
      ["dl-arm64-exe", "size-arm64-exe", "-arm64-setup.exe", () => true],
      ["dl-arm64-zip", "size-arm64-zip", "-arm64.zip", () => true]
    ];

    for (const [linkId, sizeId, suffix, pred] of bindings) {
      const asset = assets.find((a) => a.name.endsWith(suffix) && pred(a));
      const link = document.getElementById(linkId);
      const size = document.getElementById(sizeId);
      if (asset && link) link.href = asset.browser_download_url;
      if (asset && size) size.textContent = formatSize(asset.size);
    }

    const sha = findAsset(assets, "SHA256.txt");
    const shaLink = document.getElementById("dl-sha256");
    if (sha && shaLink) shaLink.href = sha.browser_download_url;

    updateDetectUI();
  }

  function updateDetectUI() {
    const detectText = document.getElementById("detect-text");
    const primaryBtn = document.getElementById("hero-primary-btn");
    const primaryLabel = document.getElementById("hero-primary-label");
    const secondaryBtn = document.getElementById("hero-secondary-btn");
    const secondaryLabel = document.getElementById("hero-secondary-label");
    const rowX64 = document.getElementById("row-x64");
    const rowArm = document.getElementById("row-arm64");

    if (rowX64) rowX64.classList.toggle("highlighted", detectedEnv.os === "windows" && detectedEnv.arch === "x64");
    if (rowArm) rowArm.classList.toggle("highlighted", detectedEnv.os === "windows" && detectedEnv.arch === "arm64");

    if (detectedEnv.os === "mac") {
      if (detectText) detectText.textContent = t("detectMac");
      if (primaryBtn) primaryBtn.href = MAC_URL;
      if (primaryLabel) primaryLabel.textContent = t("ctaMac");
      if (secondaryBtn) secondaryBtn.href = "#install";
      if (secondaryLabel) secondaryLabel.textContent = t("ctaSeeWin");
      return;
    }

    if (primaryBtn) primaryBtn.href = STORE_URL;
    if (primaryLabel) primaryLabel.textContent = t("ctaStoreRec");

    const assets = releaseData && releaseData.assets ? releaseData.assets : [];
    const wantArm = detectedEnv.os === "windows" && detectedEnv.arch === "arm64";
    if (detectText) {
      if (wantArm) detectText.textContent = t("detectWinArm");
      else if (detectedEnv.os === "windows") detectText.textContent = t("detectWinX64");
      else detectText.textContent = t("detectOther");
    }

    const exeAsset = wantArm
      ? findAsset(assets, "-arm64-setup.exe")
      : assets.find((a) => a.name.endsWith("-setup.exe") && !a.name.includes("arm64"));
    if (secondaryBtn) secondaryBtn.href = exeAsset ? exeAsset.browser_download_url : RELEASES_LATEST_URL;
    if (secondaryLabel) secondaryLabel.textContent = wantArm ? t("ctaDownloadArm") : t("ctaDownloadX64");
  }

  async function loadLatestRelease() {
    try {
      const raw = sessionStorage.getItem(RELEASE_CACHE_KEY);
      if (raw) {
        const cached = JSON.parse(raw);
        if (cached && Date.now() - cached.at < RELEASE_CACHE_TTL_MS && cached.data) {
          applyReleaseAssets(cached.data);
          return;
        }
      }
    } catch (_) {}

    try {
      const res = await fetch(RELEASE_API_URL, { headers: { Accept: "application/vnd.github+json" } });
      if (!res.ok) return;
      const data = await res.json();
      applyReleaseAssets(data);
      try {
        sessionStorage.setItem(RELEASE_CACHE_KEY, JSON.stringify({ at: Date.now(), data }));
      } catch (_) {}
    } catch (_) {}
  }

  function wireUI() {
    document.getElementById("lang-toggle")?.addEventListener("click", () => {
      applyLang(currentLang === "th" ? "en" : "th");
    });

    document.getElementById("theme-toggle")?.addEventListener("click", () => {
      applyTheme(document.documentElement.dataset.theme !== "dark");
    });

    // Hero play/pause
    const heroCard = document.getElementById("hero-live-card");
    const heroPP = document.getElementById("hero-pp-btn");
    heroPP?.addEventListener("click", (e) => {
      e.preventDefault();
      heroPaused = !heroPaused;
      heroPP.textContent = heroPaused ? "▶" : "❚❚";
      if (heroPaused) clearTimeout(heroTimer);
      else startHeroLoop();
    });
    heroCard?.addEventListener("mouseenter", () => { if (!heroPaused) clearTimeout(heroTimer); });
    heroCard?.addEventListener("mouseleave", () => { if (!heroPaused) startHeroLoop(); });

    // Simulator mode segmented control
    document.querySelectorAll("#sim-mode-seg .seg-btn").forEach((btn) => {
      btn.addEventListener("click", () => {
        state.mode = btn.dataset.mode || "auto";
        state.pendingOffer = null;
        syncSimUI();
      });
    });

    // Simulator vocab pack pills
    document.querySelectorAll(".pack-pill[data-pack]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const key = btn.dataset.pack;
        state.packs[key] = !state.packs[key];
        syncSimUI();
        showFloatPill(t("toastPack")(packLabel(key), state.packs[key]), { kept: state.packs[key] });
      });
    });

    // Real-time typing simulator input
    const simInput = document.getElementById("sim-input");
    simInput?.addEventListener("keydown", (e) => {
      if (e.key === "Tab" && state.pendingOffer) {
        e.preventDefault();
        acceptPendingOffer();
      } else if (e.key === "Backspace" && e.shiftKey) {
        e.preventDefault();
        fixLastWordNow();
      } else if (e.key === "Escape" && state.pendingOffer) {
        state.pendingOffer = null;
        hideFloatPill();
        syncSimUI();
      }
    });

    simInput?.addEventListener("input", (e) => {
      if (simPlaying) return;
      if (e.data === " " || e.inputType === "insertLineBreak") {
        const pos = simInput.selectionStart ?? simInput.value.length;
        processBoundary(simInput, Math.max(0, pos - 1));
      } else if (state.pendingOffer) {
        state.pendingOffer = null;
        syncSimUI();
      }
    });

    document.querySelectorAll(".preset-chip[data-insert]").forEach((chip) => {
      chip.addEventListener("click", () => {
        if (!simInput) return;
        stopSimDemo();
        const word = chip.dataset.insert || "";
        const prefix = simInput.value && !/\s$/.test(simInput.value) ? " " : "";
        simInput.value += prefix + word + " ";
        const endPos = simInput.value.length - 1;
        try { simInput.setSelectionRange(simInput.value.length, simInput.value.length); } catch (_) {}
        processBoundary(simInput, endPos);
      });
    });

    document.getElementById("sim-btn-fix")?.addEventListener("click", fixLastWordNow);
    document.getElementById("sim-btn-accept")?.addEventListener("click", acceptPendingOffer);
    document.getElementById("sim-btn-undo")?.addEventListener("click", undoLastFix);
    document.getElementById("sim-play")?.addEventListener("click", startSimDemo);
    document.getElementById("sim-clear")?.addEventListener("click", () => {
      stopSimDemo();
      if (simInput) simInput.value = "";
      state.pendingOffer = null;
      state.lastFix = null;
      state.history = [];
      renderLog();
      hideFloatPill();
      syncSimUI();
    });

    // Gallery theme toggle
    document.querySelectorAll("#gallery-theme-seg .seg-btn").forEach((btn) => {
      btn.addEventListener("click", () => setGalleryTheme(btn.dataset.gtheme || "light"));
    });

    // Gallery controls
    document.getElementById("gallery-prev")?.addEventListener("click", () => selectSlide(currentSlide - 1));
    document.getElementById("gallery-next")?.addEventListener("click", () => selectSlide(currentSlide + 1));
    document.getElementById("gallery-zoom-btn")?.addEventListener("click", openLightbox);
    document.getElementById("gallery-open-btn")?.addEventListener("click", openLightbox);

    // Lightbox controls + keyboard arrows
    const lightbox = document.getElementById("lightbox");
    const closeLb = () => { if (lightbox) lightbox.hidden = true; };
    document.getElementById("lightbox-close")?.addEventListener("click", closeLb);
    document.getElementById("lightbox-prev")?.addEventListener("click", () => selectSlide(currentSlide - 1));
    document.getElementById("lightbox-next")?.addEventListener("click", () => selectSlide(currentSlide + 1));
    lightbox?.addEventListener("click", (e) => { if (e.target === lightbox) closeLb(); });
    document.addEventListener("keydown", (e) => {
      if (!lightbox || lightbox.hidden) return;
      if (e.key === "Escape") closeLb();
      else if (e.key === "ArrowLeft") selectSlide(currentSlide - 1);
      else if (e.key === "ArrowRight") selectSlide(currentSlide + 1);
    });

    // Changelog expand/collapse older releases
    document.getElementById("changelog-more")?.addEventListener("click", () => {
      changelogExpandedAll = !changelogExpandedAll;
      renderChangelog();
    });

    // Copy buttons
    document.querySelectorAll("[data-copy]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        const text = btn.getAttribute("data-copy") || "";
        try {
          await navigator.clipboard.writeText(text);
          const original = btn.innerHTML;
          btn.classList.add("copied");
          btn.textContent = btn.classList.contains("copy-btn") ? t("copied") : `✓ ${t("copied")}`;
          setTimeout(() => {
            btn.classList.remove("copied");
            btn.innerHTML = original;
          }, 1400);
        } catch (_) {}
      });
    });
  }

  wireUI();
  applyTheme(document.documentElement.dataset.theme === "dark");
  applyLang(currentLang);
  detectSystem();
  loadLatestRelease();
  loadChangelog();
  startHeroLoop();
})();
