// UNTESTED (never run on a Mac). K1: list enabled input source ids. K2: are we notified when the input source changes.
// Usage: swift keyboards.swift
// Only input source identifiers (e.g. com.apple.keylayout.US) are recorded, nothing typed.
import Foundation
import Carbon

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

func str(_ s: TISInputSource, _ key: CFString) -> String {
    guard let p = TISGetInputSourceProperty(s, key) else { return "" }
    return Unmanaged<CFString>.fromOpaque(p).takeUnretainedValue() as String
}
func currentID() -> String { str(TISCopyCurrentKeyboardInputSource().takeRetainedValue(), kTISPropertyInputSourceID) }

func k1() -> [String] {
    guard let list = TISCreateInputSourceList(nil, false)?.takeRetainedValue() as? [TISInputSource] else {
        emit("K1", "fail", "TISCreateInputSourceList returned nothing"); return []
    }
    let layout = kTISTypeKeyboardLayout as String, mode = kTISTypeKeyboardInputMode as String
    let ids = list.filter { let t = str($0, kTISPropertyInputSourceType); return t == layout || t == mode }
        .map { str($0, kTISPropertyInputSourceID) }
    let thai = ids.filter { $0.lowercased().contains("thai") }.count
    emit("K1", ids.isEmpty ? "fail" : "pass", "\(ids.count) keyboard sources: " + ids.joined(separator: ", "),
         metrics: ["sources": Double(ids.count), "thai_sources": Double(thai)], notes: askNote())
    return ids
}

var changes: [String] = []
let center = DistributedNotificationCenter.default()
_ = center.addObserver(forName: NSNotification.Name(kTISNotifySelectedKeyboardInputSourceChanged as String), object: nil, queue: .main) { _ in
    changes.append(currentID())
}

func window(_ label: String, _ sec: Double) -> Int {
    changes = []
    print("\(label): สลับภาษาไปมาหลายครั้งภายใน \(Int(sec)) วินาที")
    pause("พร้อมแล้ว")
    pump(sec)
    print("เห็นการเปลี่ยน \(changes.count) ครั้ง")
    return changes.count
}

let ids = k1()
emit("K2", "unknown", "started; no completion recorded")
if ids.count < 2 {
    emit("K2", "skip", "fewer than two keyboard sources enabled")
} else {
    let a = window("ทดสอบ Ctrl+Space (หรือปุ่มลัดสลับของคุณ)", 15)
    let seqA = changes.joined(separator: " > ")
    let b = window("ทดสอบ Caps Lock (ถ้าไม่ได้ตั้งให้สลับภาษา ไม่ต้องกดอะไร)", 15)
    emit("K2", (a + b) > 0 ? "pass" : "fail", "ctrl-space notifications=\(a); capslock notifications=\(b); ctrl-space sequence: \(seqA)",
         metrics: ["ctrl_space": Double(a), "caps_lock": Double(b)], notes: askNote())
}
exit(0)
