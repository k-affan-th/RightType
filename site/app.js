/* RightType GitHub Pages — zero-dependency interactive script */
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

  // Small sample of protected words representing the bundled domain packs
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
    ["hello", "en"], ["answer", "en"], ["correct", "en"], ["windows", "en"]
  ]);

  const I18N = {
    th: {
      pageTitle: "RightType — พิมพ์ผิดภาษา แก้ให้เอง",
      navDemo: "ทดลองใช้",
      navShowcase: "หน้าตาแอป",
      navInstall: "ติดตั้ง",
      navPrivacy: "ความเป็นส่วนตัว",
      heroTitle: "พิมพ์ผิดภาษา<br>แก้ให้เอง",
      heroSub: "ไม่ต้องคอยลบแล้วพิมพ์ใหม่เวลาลืมสลับภาษา ไทย ↔ อังกฤษ รองรับ Kedmanee · Pattachote · Manoonchai และ US · UK · Dvorak · Colemak ฟรี เปิดซอร์ส และไม่มีโค้ดออกอินเทอร์เน็ต",
      heroTrust: "ไม่ขึ้นเตือน SmartScreen · อัปเดตอัตโนมัติ · ไม่ออกเน็ต 100%",
      heroAllOptions: "ดูช่องทางติดตั้งทั้งหมด",
      badgeOffline: "ไม่มีโค้ดเครือข่าย",
      badgeFP: "แปลงคำถูกผิด 0 คำ",
      badgePacks: "คลังยา · เคมี · ไอที",
      detectWinX64: "ตรวจพบ: Windows (Intel / AMD x64)",
      detectWinArm: "ตรวจพบ: Windows ARM64 (Snapdragon)",
      detectMac: "ตรวจพบ: macOS — มีเวอร์ชันชุมชนโดยคุณ lungkao",
      detectOther: "รองรับ Windows 10 / 11 (x64 และ ARM64)",
      ctaStoreRec: "ติดตั้งจาก Microsoft Store (แนะนำ)",
      ctaDownloadX64: "ดาวน์โหลดสำหรับ Windows (x64)",
      ctaDownloadArm: "ดาวน์โหลดสำหรับ ARM64",
      ctaMac: "เปิด RightType-mac (Community Port)",
      ctaSeeWin: "ดูไฟล์สำหรับ Windows",
      demoEyebrow: "ลองได้ทันที",
      demoTitle: "ทดลองพิมพ์ผิดภาษาในหน้านี้",
      demoSub: "คลิกตัวอย่างหรือพิมพ์ข้อความที่ลืมสลับแป้น Kedmanee ↔ US QWERTY เพื่อดูการทำงานของ RightType",
      demoForce: "บังคับแปลงทุกคำ",
      demoInputLabel: "สิ่งที่พิมพ์ (สมมติลืมสลับภาษา)",
      demoOutputLabel: "RightType แก้ให้เป็น",
      demoPillConverted: "แปลงแล้ว",
      demoPillKept: "คงคำไว้",
      demoPillEmpty: "พิมพ์เพื่อลอง",
      demoDisclaimer: "* ตัวอย่างบนเว็บจำลองเฉพาะตารางแป้น Kedmanee และคลังตัวอย่างย่อ — ตัวแอปจริงทำงานในเครื่องพร้อมคลังคำไทย 61,600+ คำ คำอังกฤษ 90,000+ คำ และคลังศัพท์เฉพาะทางครบชุด",
      showcaseEyebrow: "หน้าตาจริง · 2.7.2",
      showcaseTitle: "ออกแบบมาให้อยู่นิ่ง สบายตา และใช้ง่าย",
      showcaseSub: "สลับดูแต่ละหน้าของ RightType รุ่นล่าสุดได้ทันที คลิกที่ภาพเพื่อขยายเต็มจอ",
      tabSettings: "ตั้งค่า",
      tabWords: "คลังคำศัพท์เฉพาะทาง",
      tabApps: "โหมดแยกตามแอป",
      tabPalette: "Command palette",
      tabTools: "เครื่องมือคีย์บอร์ด",
      tabPractice: "ฝึกพิมพ์ภาษาไทย",
      tabFixer: "ซ่อมข้อความ",
      zoomHint: "คลิกเพื่อขยาย",
      installEyebrow: "ติดตั้งง่าย",
      installTitle: "เลือกวิธีที่เหมาะกับเครื่องของคุณ",
      installSub: "ไม่จำเป็นต้องใช้ GitHub เป็น — กดปุ่มที่ตรงกับคอมพิวเตอร์ของคุณแล้วติดตั้งได้ทันที",
      recTag: "แนะนำที่สุด · ผู้ใช้ทั่วไป",
      storeDesc: "กดติดตั้งปุ่มเดียวจบ — เลือกรุ่นให้ตรงเครื่องอัตโนมัติ (ทั้ง Intel/AMD และ Snapdragon ARM64) ไม่ขึ้นเตือน SmartScreen และอัปเดตเอง",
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
      supportEyebrow: "สนับสนุน",
      supportTitle: "ฟรีและเปิดซอร์ส 100%",
      supportSub: "หาก RightType ช่วยให้งานคุณสะดวกขึ้น ร่วมสนับสนุนค่ากาแฟได้ตามสะดวกครับ",
      footerSign: "Free code signing by",
      packMed: "คลังยา/แพทย์",
      packChem: "คลังเคมี",
      packTech: "คลังไอที",
      packEn: "คำอังกฤษ"
    },
    en: {
      pageTitle: "RightType — Wrong keyboard layout? Fixed automatically.",
      navDemo: "Try it",
      navShowcase: "Screenshots",
      navInstall: "Install",
      navPrivacy: "Privacy",
      heroTitle: "Wrong layout?<br>Fixed automatically.",
      heroSub: "Stop deleting and retyping when you forget to switch Thai ↔ English. Supports Kedmanee, Pattachote, Manoonchai and US, UK, Dvorak, Colemak. Free, open source, and zero network code.",
      heroTrust: "No SmartScreen warning · Auto-updates · 100% offline",
      heroAllOptions: "All install options",
      badgeOffline: "Zero network code",
      badgeFP: "0 false positives",
      badgePacks: "Drugs · Chem · Tech",
      detectWinX64: "Detected: Windows (Intel / AMD x64)",
      detectWinArm: "Detected: Windows ARM64 (Snapdragon)",
      detectMac: "Detected: macOS — try the community port by lungkao",
      detectOther: "Supports Windows 10 / 11 (x64 & ARM64)",
      ctaStoreRec: "Get from Microsoft Store (Recommended)",
      ctaDownloadX64: "Download for Windows (x64)",
      ctaDownloadArm: "Download for ARM64",
      ctaMac: "Open RightType-mac (Community Port)",
      ctaSeeWin: "See Windows downloads",
      demoEyebrow: "Live preview",
      demoTitle: "Try wrong-layout typing right here",
      demoSub: "Click a preset or type text typed on the wrong Kedmanee ↔ US QWERTY layout to preview how RightType handles it.",
      demoForce: "Force convert every token",
      demoInputLabel: "Typed text (wrong layout)",
      demoOutputLabel: "Fixed by RightType",
      demoPillConverted: "Converted",
      demoPillKept: "Kept as-is",
      demoPillEmpty: "Type to try",
      demoDisclaimer: "* Browser demo uses a small sample word list and the Kedmanee map. The desktop app runs locally with 61,600+ Thai words, 90,000+ English words, and toggleable domain packs.",
      showcaseEyebrow: "Real UI · 2.7.2",
      showcaseTitle: "Calm, crisp, and built to stay out of your way",
      showcaseSub: "Switch between pages of the latest release. Click any screenshot to zoom.",
      tabSettings: "Settings",
      tabWords: "Domain word packs",
      tabApps: "Per-app modes",
      tabPalette: "Command palette",
      tabTools: "Keyboard tools",
      tabPractice: "Thai practice",
      tabFixer: "Fix text",
      zoomHint: "Click to zoom",
      installEyebrow: "Easy setup",
      installTitle: "Pick the installer for your PC",
      installSub: "No GitHub experience needed — click the option matching your device.",
      recTag: "Recommended · Everyday users",
      storeDesc: "One-click install. Automatically picks Intel/AMD or Snapdragon ARM64, skips SmartScreen warnings, and keeps itself updated.",
      storeBtn: "Open in Microsoft Store",
      directTag: "No Store · Direct file",
      directTitle: "Direct Windows downloads",
      x64Name: "Standard Windows PC",
      x64Sub: "Intel / AMD (x64) — most PCs",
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
      f2Title: "Domain word packs",
      f2Desc: "Includes ~1,480 drug & medical names, chemical formulas & lab markers (<code>NaOH</code>, <code>HbA1c</code>), and tech terms — toggleable per pack.",
      f3Title: "100% offline",
      f3Desc: "Zero network code and zero telemetry — verifiable in <code>Cargo.lock</code>. Automatically pauses in password fields, terminals, and full-screen games.",
      f4Title: "Full keyboard toolkit",
      f4Desc: "Thai typing practice, key tester, keyboard-cleaning lock, Command palette, snippets, math shortcuts, and tap-CapsLock language switching.",
      fullGuide: "Full guide",
      supportEyebrow: "Support",
      supportTitle: "100% free and open source",
      supportSub: "If RightType saves you time, a coffee tip is always appreciated.",
      footerSign: "Free code signing by",
      packMed: "Medical pack",
      packChem: "Chemistry pack",
      packTech: "Tech pack",
      packEn: "English word"
    }
  };

  const SHOWCASE = {
    settings: {
      src: "img/settings.png",
      th: ["ตั้งค่าหลัก", "เลือกโหมด Manual / Suggest / Auto ปรับการแสดงผลที่เคอร์เซอร์ และตั้งค่าพื้นฐานได้ครบในหน้าเดียว"],
      en: ["Main settings", "Choose Manual, Suggest, or Auto mode, tweak cursor hints, and configure everyday options in one place."]
    },
    words: {
      src: "img/words.png",
      th: ["คลังคำศัพท์เฉพาะทาง (ใหม่ใน 2.7.2)", "เปิด-ปิดแยกคลังยาและการแพทย์, เคมีและห้องแล็บ, และไอทีและโค้ดได้ทันทีตามงานที่พิมพ์"],
      en: ["Domain word packs (new in 2.7.2)", "Toggle medical/drug names, chemistry & lab formulas, and tech vocabulary independently."]
    },
    apps: {
      src: "img/apps-dark.png",
      th: ["โหมดแยกตามแอป", "ตั้งให้ editor เข้า Code mode อัตโนมัติ ปิดตัวเองใน terminal และเลือกเดาภาษาของแต่ละช่องได้"],
      en: ["Per-app modes", "Automatically enable Code mode in editors, stay out of terminals, and optionally remember each field's language."]
    },
    palette: {
      src: "img/palette-dark.png",
      th: ["Command palette", "กด Ctrl+Alt+Space เพื่อซ่อมข้อความทั้งช่อง แปลง พ.ศ.↔ค.ศ. บาทเป็นตัวอักษร หรือสั่งพักชั่วคราว"],
      en: ["Command palette", "Press Ctrl+Alt+Space to fix a whole field, convert Thai dates or Baht text, or pause temporarily."]
    },
    tools: {
      src: "img/tools-dark.png",
      th: ["เครื่องมือคีย์บอร์ด", "ตรวจปุ่มค้าง Sticky Keys / Filter Keys เปิดโหมดเช็ดแป้นพิมพ์ ทดสอบปุ่ม และดูผังคีย์บอร์ด"],
      en: ["Keyboard tools", "Check stuck keys, Sticky/Filter Keys, launch cleaning mode, key tester, or the on-screen keymap."]
    },
    practice: {
      src: "img/practice-th.png",
      th: ["ฝึกพิมพ์ภาษาไทย", "รองรับทั้งเกษมณี ปัตตโชติ และมนูญชัย พร้อมโหมดบทเรียน จับเวลา 60 วินาที และเกมคำตก"],
      en: ["Thai typing practice", "Supports Kedmanee, Pattachote, and Manoonchai with lessons, 60-second runs, and falling-word game."]
    },
    fixer: {
      src: "img/fix-text-th.png",
      th: ["ซ่อมข้อความทีละชุด", "วางย่อหน้าที่พิมพ์ผิดภาษาเพื่อแก้เฉพาะคำที่ผิด โดยคงคำอังกฤษและศัพท์เฉพาะทางที่ถูกไว้ครบ"],
      en: ["Batch text fixer", "Paste mixed paragraphs to convert only the wrong-layout words while leaving valid terms untouched."]
    }
  };

  let currentLang = document.documentElement.dataset.lang === "en" ? "en" : "th";
  let currentShot = "settings";
  let detectedEnv = { os: "other", arch: "x64" };

  function t(key) {
    return (I18N[currentLang] && I18N[currentLang][key]) || I18N.th[key] || key;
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

    updateDetectUI();
    updateShowcase(currentShot);
    runDemo();
  }

  function applyTheme(dark) {
    document.documentElement.dataset.theme = dark ? "dark" : "light";
    try { localStorage.setItem("rt_theme", dark ? "dark" : "light"); } catch (_) {}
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

  let releaseData = null;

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
    } catch (_) {
      // Fallback links already point to /releases/latest
    }
  }

  // Demo conversion logic
  function convertToken(token, force) {
    if (!token || /^\s+$/.test(token)) return { out: token, kept: false, reason: "" };

    if (!force) {
      if (PROTECTED_EXACT.has(token)) {
        return { out: token, kept: true, reason: PROTECTED_EXACT.get(token) };
      }
      const lower = token.toLowerCase();
      if (PROTECTED_LOWER.has(lower)) {
        return { out: token, kept: true, reason: PROTECTED_LOWER.get(lower) };
      }
    }

    const hasThai = /[\u0E00-\u0E7F]/.test(token);
    const hasAsciiLetter = /[A-Za-z]/.test(token);
    let out = "";
    if (hasThai && !hasAsciiLetter) {
      for (const ch of token) out += TH_TO_EN.get(ch) ?? ch;
    } else if (!hasThai) {
      for (const ch of token) out += EN_TO_TH.get(ch) ?? ch;
    } else {
      return { out: token, kept: true, reason: "mixed" };
    }
    return { out, kept: false, reason: hasThai ? "th2en" : "en2th" };
  }

  function reasonLabel(reason) {
    if (reason === "med") return t("packMed");
    if (reason === "chem") return t("packChem");
    if (reason === "tech") return t("packTech");
    if (reason === "en") return t("packEn");
    return "";
  }

  function runDemo() {
    const input = document.getElementById("demo-input");
    const output = document.getElementById("demo-output");
    const pill = document.getElementById("demo-pill");
    const breakdown = document.getElementById("demo-breakdown");
    const forceEl = document.getElementById("demo-force");
    if (!input || !output || !pill || !breakdown) return;

    const text = input.value;
    if (!text.trim()) {
      output.textContent = "";
      pill.textContent = t("demoPillEmpty");
      pill.classList.remove("kept");
      breakdown.innerHTML = "";
      return;
    }

    const force = Boolean(forceEl && forceEl.checked);
    const parts = text.split(/(\s+)/);
    const convertedParts = [];
    const tokens = [];
    let anyConverted = false;
    let anyKept = false;

    for (const part of parts) {
      const r = convertToken(part, force);
      convertedParts.push(r.out);
      if (part.trim()) {
        if (r.kept) anyKept = true;
        else if (r.out !== part) anyConverted = true;
        tokens.push({ input: part, ...r });
      }
    }

    output.textContent = convertedParts.join("");
    if (anyConverted) {
      pill.textContent = t("demoPillConverted");
      pill.classList.remove("kept");
    } else if (anyKept) {
      pill.textContent = t("demoPillKept");
      pill.classList.add("kept");
    } else {
      pill.textContent = t("demoPillKept");
      pill.classList.add("kept");
    }

    breakdown.innerHTML = "";
    tokens.slice(0, 8).forEach((tk) => {
      const chip = document.createElement("span");
      chip.className = "token-chip" + (tk.kept ? " kept" : "");
      if (tk.kept) {
        const lbl = reasonLabel(tk.reason);
        chip.textContent = lbl ? `✓ ${tk.input} (${lbl})` : `✓ ${tk.input}`;
      } else {
        chip.textContent = `${tk.input} → ${tk.out}`;
      }
      breakdown.appendChild(chip);
    });
  }

  function updateShowcase(key) {
    const item = SHOWCASE[key] || SHOWCASE.settings;
    currentShot = key in SHOWCASE ? key : "settings";
    const img = document.getElementById("showcase-img");
    const title = document.getElementById("showcase-title");
    const desc = document.getElementById("showcase-desc");
    if (img) {
      img.src = item.src;
      img.alt = item[currentLang][0];
    }
    if (title) title.textContent = item[currentLang][0];
    if (desc) desc.textContent = item[currentLang][1];

    document.querySelectorAll(".tab-btn").forEach((btn) => {
      const active = btn.dataset.shot === currentShot;
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-selected", active ? "true" : "false");
    });
  }

  function wireUI() {
    document.getElementById("lang-toggle")?.addEventListener("click", () => {
      applyLang(currentLang === "th" ? "en" : "th");
    });

    document.getElementById("theme-toggle")?.addEventListener("click", () => {
      const isDark = document.documentElement.dataset.theme === "dark";
      applyTheme(!isDark);
    });

    const input = document.getElementById("demo-input");
    input?.addEventListener("input", () => {
      document.querySelectorAll(".preset-chip").forEach((c) => {
        c.classList.toggle("active", c.dataset.sample === input.value);
      });
      runDemo();
    });

    document.getElementById("demo-force")?.addEventListener("change", runDemo);

    document.querySelectorAll(".preset-chip").forEach((chip) => {
      chip.addEventListener("click", () => {
        if (!input) return;
        input.value = chip.dataset.sample || "";
        document.querySelectorAll(".preset-chip").forEach((c) => c.classList.remove("active"));
        chip.classList.add("active");
        runDemo();
      });
    });

    document.querySelectorAll(".tab-btn").forEach((btn) => {
      btn.addEventListener("click", () => updateShowcase(btn.dataset.shot || "settings"));
    });

    // Lightbox
    const lightbox = document.getElementById("lightbox");
    const lbImg = document.getElementById("lightbox-img");
    const lbCap = document.getElementById("lightbox-caption");
    const closeLb = () => { if (lightbox) lightbox.hidden = true; };

    document.getElementById("showcase-zoom-btn")?.addEventListener("click", () => {
      if (!lightbox || !lbImg || !lbCap) return;
      const item = SHOWCASE[currentShot];
      lbImg.src = item.src;
      lbImg.alt = item[currentLang][0];
      lbCap.textContent = `${item[currentLang][0]} — ${item[currentLang][1]}`;
      lightbox.hidden = false;
    });

    document.getElementById("lightbox-close")?.addEventListener("click", closeLb);
    lightbox?.addEventListener("click", (e) => { if (e.target === lightbox) closeLb(); });
    document.addEventListener("keydown", (e) => { if (e.key === "Escape") closeLb(); });

    // Copy buttons (CLI + support addresses)
    document.querySelectorAll("[data-copy]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        const text = btn.getAttribute("data-copy") || "";
        try {
          await navigator.clipboard.writeText(text);
          const original = btn.innerHTML;
          btn.classList.add("copied");
          if (btn.classList.contains("copy-btn")) {
            btn.textContent = t("copied");
          } else {
            btn.textContent = `✓ ${t("copied")}`;
          }
          setTimeout(() => {
            btn.classList.remove("copied");
            btn.innerHTML = original;
          }, 1400);
        } catch (_) {}
      });
    });
  }

  wireUI();
  applyLang(currentLang);
  detectSystem();
  loadLatestRelease();
})();
