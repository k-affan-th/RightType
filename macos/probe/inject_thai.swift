// UNTESTED (never run on a Mac). W1-W7: post canned Thai text into the frontmost app with CGEventKeyboardSetUnicodeString.
// Usage: swift inject_thai.swift <W1|W2|W3|W4|W5> <app name for the prompts>
// For the chosen app it runs: the string test (W1..W5), then W6 (backspace) and W7 (burst).
// The tool only types canned strings. It never reads the target field; the tester looks and answers y/n.
import Foundation
import AppKit
import ApplicationServices

// ---- PRELUDE (same block in every script; keep identical) ----
setvbuf(stdout, nil, _IOLBF, 0)
func emit(_ id: String, _ status: String, _ observed: String, metrics: [String: Double] = [:], app: String = "", notes: String = "") {
    var o: [String: Any] = ["id": id, "status": status, "observed": observed, "metrics": metrics]
    if !app.isEmpty { o["app"] = app }
    if !notes.isEmpty { o["notes"] = String(notes.prefix(200)) }
    if let d = try? JSONSerialization.data(withJSONObject: o, options: [.sortedKeys]), let s = String(data: d, encoding: .utf8) {
        print("RESULT " + s); fflush(stdout)
    }
}
func pump(_ s: Double) { _ = CFRunLoopRunInMode(.defaultMode, s, false) }
// Wait for a line while keeping the run loop alive, so a live event tap is never starved.
func readLinePumping() -> String? {
    while true {
        pump(0.1)
        var p = pollfd(fd: 0, events: Int16(POLLIN), revents: 0)
        if poll(&p, 1, 0) > 0 { return readLine() }
    }
}
func ask(_ q: String) -> String? {
    while true {
        print("\(q) [y/n/s=ข้าม]: ", terminator: ""); fflush(stdout)
        guard let l = readLinePumping() else { return nil }
        switch l.trimmingCharacters(in: .whitespaces).lowercased() {
        case "y": return "y"
        case "n": return "n"
        case "s": return nil
        default: continue
        }
    }
}
func askChoice(_ q: String, _ n: Int) -> Int? {
    while true {
        print("\(q) [1-\(n)/s=ข้าม]: ", terminator: ""); fflush(stdout)
        guard let l = readLinePumping() else { return nil }
        let t = l.trimmingCharacters(in: .whitespaces).lowercased()
        if t == "s" { return nil }
        if let v = Int(t), v >= 1, v <= n { return v }
    }
}
func askNote() -> String {
    print("โน้ตสั้นๆ ไม่เกิน 200 ตัวอักษร (Enter = ไม่มี): ", terminator: ""); fflush(stdout)
    return String((readLinePumping() ?? "").prefix(200))
}
func pause(_ msg: String) { print(msg + " (กด Enter)"); _ = readLinePumping() }
var origTermios = termios()
func quiet(_ on: Bool) { // hide what the tester types while we only count keys
    if on { tcgetattr(0, &origTermios); var t = origTermios; t.c_lflag &= ~tcflag_t(ECHO); tcsetattr(0, TCSANOW, &t) }
    else { tcsetattr(0, TCSANOW, &origTermios); tcflush(0, TCIFLUSH) }
}
func nowSec() -> Double { Double(clock_gettime_nsec_np(CLOCK_UPTIME_RAW)) / 1e9 }
// ---- END PRELUDE ----

let denied: Set<String> = ["com.apple.Terminal", "com.googlecode.iterm2", "com.mitchellh.ghostty", "dev.warp.Warp-Stable"]
let canned = "ก้าวไกล ผู้ใหญ่ ปรากฏ"

func post(_ vk: CGKeyCode, _ down: Bool, _ u: [UniChar]?) {
    guard let e = CGEvent(keyboardEventSource: CGEventSource(stateID: .hidSystemState), virtualKey: vk, keyDown: down) else { return }
    e.flags = []
    if let u = u { u.withUnsafeBufferPointer { e.keyboardSetUnicodeString(stringLength: u.count, unicodeString: $0.baseAddress) } }
    e.post(tap: .cghidEventTap)
}
// One key press carrying `u` as its text (one or several UTF-16 units).
func typeUnits(_ u: [UniChar]) { post(0, true, u); post(0, false, u) }
func typeScalars(_ s: String, gapMs: UInt32 = 8) {
    for sc in s.unicodeScalars { typeUnits(Array(String(sc).utf16)); usleep(gapMs * 1000) }
}
func backspace(_ n: Int) { for _ in 0..<n { post(51, true, nil); post(51, false, nil); usleep(20_000) } }

// Counts down, then returns the frontmost bundle id, or nil if injecting there would be unsafe.
func target(_ label: String) -> String? {
    print("คลิกช่องพิมพ์ว่างๆ ใน \(label) (ช่องข้อความจริง ไม่ใช่เทอร์มินัล) อีก 8 วินาทีเครื่องมือจะพิมพ์เข้าไป")
    for i in stride(from: 8, through: 1, by: -1) { print("  \(i)…"); pump(1) }
    let app = NSWorkspace.shared.frontmostApplication?.bundleIdentifier ?? ""
    if app.isEmpty || denied.contains(app) { print("หน้าต่างหน้าสุดคือ \(app.isEmpty ? "ไม่ทราบ" : app) ข้ามข้อนี้เพื่อความปลอดภัย"); return nil }
    return app
}

let args = CommandLine.arguments
let id = args.count > 1 ? args[1] : "W1"
let label = args.count > 2 ? args[2] : "แอปที่จะทดสอบ"
let post_ok = CGPreflightPostEventAccess()
print("สิทธิ์ส่งปุ่มสังเคราะห์ (CGPreflightPostEventAccess) = \(post_ok)")

// W1..W5: the same canned text once as one key per scalar, once as a single multi-unit event.
if let app = target(label) {
    typeScalars(canned); typeScalars(" ")
    typeUnits(Array(canned.utf16))
    pause("กลับมาที่เทอร์มินัล (ดูแอป \(label) ก่อน)")
    print("ควรเห็นข้อความ `\(canned)` สองครั้งติดกัน คั่นด้วยช่องว่าง")
    let a = ask("ครั้งแรก (ทีละตัวอักษร) ตรงกับ `\(canned)` ครบ สระ/วรรณยุกต์อยู่ถูกที่?")
    let b = ask("ครั้งที่สอง (ยิงทั้งสตริงในปุ่มเดียว) ตรงด้วย?")
    let note = (a == "n" || b == "n") ? askNote() : ""
    let m: [String: Double] = ["per_scalar_ok": a == "y" ? 1 : 0, "single_event_ok": b == "y" ? 1 : 0, "post_access": post_ok ? 1 : 0]
    emit(id, a == nil ? "unknown" : (a == "y" ? "pass" : "fail"), "per-scalar=\(a ?? "skipped") single-event=\(b ?? "skipped")", metrics: m, app: app, notes: note)

    // W6: backspace. 7 scalars typed, 6 backspaces, then a new word.
    if ask("ทำ W6 (ลบถอยหลัง 6 ครั้ง) ในแอปนี้ต่อไหม? ต้องเคลียร์ช่องก่อน (Cmd+A แล้ว Delete)") == "y",
       let app6 = target(label) {
        typeScalars("ก้าวไกล"); usleep(300_000)
        backspace(6); usleep(300_000)
        typeScalars("ผู้ใหญ่")
        pause("กลับมาที่เทอร์มินัล")
        let c = askChoice("เห็นอะไร? 1=`กผู้ใหญ่` 2=`ผู้ใหญ่` อย่างเดียว 3=อย่างอื่น/มีตัวค้างหรือลบเกิน", 3)
        let unit = ["", "scalar", "cluster", "other"][c ?? 0]
        let note6 = c == 1 ? "" : askNote()
        emit("W6", c == nil ? "unknown" : (c == 1 ? "pass" : "fail"),
             "6 synthetic backspaces after 7 scalars (ก้าวไกล): backspace unit=\(unit.isEmpty ? "skipped" : unit)",
             metrics: ["choice": Double(c ?? 0)], app: app6, notes: note6)
    }

    // W7: 300 key presses in 3 s: 30 groups of nine digits and a space.
    if ask("ทำ W7 (ยิงรัว 300 ปุ่มใน 3 วินาที) ต่อไหม? เคลียร์ช่องก่อน") == "y", let app7 = target(label) {
        let group = Array("012345678 ".unicodeScalars)
        let t0 = nowSec()
        for i in 0..<300 {
            typeUnits(Array(String(group[i % 10]).utf16))
            let due = t0 + Double(i + 1) * 0.01
            let wait = due - nowSec()
            if wait > 0 { usleep(UInt32(wait * 1_000_000)) }
        }
        let elapsed = nowSec() - t0
        pause("กลับมาที่เทอร์มินัล")
        let ok = ask("เห็น 30 กลุ่ม `012345678` ครบ เรียงถูก ไม่มีตัวหาย/สลับ?")
        let note7 = ok == "n" ? askNote() : ""
        emit("W7", ok == nil ? "unknown" : (ok == "y" ? "pass" : "fail"), "300 keys in \(Int(elapsed * 1000)) ms; visual check=\(ok ?? "skipped")",
             metrics: ["elapsed_ms": (elapsed * 1000).rounded()], app: app7, notes: note7)
    }
} else {
    emit(id, "skip", "target app not focused or unsafe (terminal frontmost)")
}
exit(0)
