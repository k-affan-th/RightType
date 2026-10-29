// UNTESTED (never run on a Mac). S1-S4: what an event tap sees under Secure Input, and whether TISSelectInputSource works.
// Usage: swift secure_input.swift <S1|S2|S4>
// S1 uses a local HTML page with a password box; the tester types the FAKE password shown on that page. Keys are only counted.
import Foundation
import AppKit
import ApplicationServices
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

final class St { var secureKeys = 0, plainKeys = 0, tapOff = 0 }

let cb: CGEventTapCallBack = { _, type, event, ref in
    let s = Unmanaged<St>.fromOpaque(ref!).takeUnretainedValue()
    if type == .keyDown { if IsSecureEventInputEnabled() { s.secureKeys += 1 } else { s.plainKeys += 1 } }
    else if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput { s.tapOff += 1 }
    return Unmanaged.passUnretained(event)
}
func makeTap(_ s: St) -> String? {
    let mask = CGEventMask(1) << CGEventMask(CGEventType.keyDown.rawValue)
    for (opt, name) in [(CGEventTapOptions.listenOnly, "listenOnly"), (.defaultTap, "defaultTap")] {
        if let t = CGEvent.tapCreate(tap: .cgSessionEventTap, place: .headInsertEventTap, options: opt,
                                     eventsOfInterest: mask, callback: cb, userInfo: Unmanaged.passUnretained(s).toOpaque()) {
            CFRunLoopAddSource(CFRunLoopGetCurrent(), CFMachPortCreateRunLoopSource(kCFAllocatorDefault, t, 0), .commonModes)
            CGEvent.tapEnable(tap: t, enable: true)
            return name
        }
    }
    return nil
}
func b2d(_ b: Bool) -> Double { b ? 1 : 0 }

func openPasswordPage() {
    let path = NSTemporaryDirectory() + "rt-probe-password.html"
    let html = "<!doctype html><meta charset=utf-8><title>RightType probe</title><p>Click the box and type this FAKE password: <b>rt-fake-pass-123</b></p><input type=password size=30>"
    try? html.write(toFile: path, atomically: true, encoding: .utf8)
    let p = Process(); p.executableURL = URL(fileURLWithPath: "/usr/bin/open"); p.arguments = ["-a", "Safari", path]
    try? p.run(); p.waitUntilExit()
}

// Samples the secure flag every 100 ms for `sec` seconds; returns whether it was ever on and the frontmost app at that time.
func sampleWindow(_ sec: Double) -> (everOn: Bool, app: String) {
    var on = false, app = ""
    let end = nowSec() + sec
    quiet(true)
    while nowSec() < end {
        pump(0.1)
        if IsSecureEventInputEnabled() { on = true; app = NSWorkspace.shared.frontmostApplication?.bundleIdentifier ?? "" }
    }
    quiet(false)
    return (on, app)
}

func typeInSecure(_ idKeys: String, _ idFlag: String, _ isTerminal: Bool) {
    let s = St()
    guard let kind = makeTap(s) else { emit(idKeys, "skip", "no tap could be created"); emit(idFlag, "skip", "no tap"); return }
    let baseline = IsSecureEventInputEnabled()
    print("ค่าเริ่มต้น IsSecureEventInputEnabled = \(baseline)")
    if isTerminal {
        print("เปิด Terminal > Secure Keyboard Entry (ต้องมีเครื่องหมายถูก) แล้วพิมพ์อะไรก็ได้ในหน้าต่างนี้ 15 ปุ่ม ภายใน 15 วินาที")
        pause("พร้อมแล้ว")
    } else {
        openPasswordPage()
        print("Safari เปิดหน้าทดสอบแล้ว: คลิกช่องรหัสผ่าน แล้วพิมพ์รหัสปลอม rt-fake-pass-123 ภายใน 20 วินาที")
    }
    s.secureKeys = 0; s.plainKeys = 0
    let w = sampleWindow(isTerminal ? 15 : 20)
    let real = ask(isTerminal ? "คุณเปิด Secure Keyboard Entry และพิมพ์ใน Terminal จริง?" : "คุณพิมพ์ในช่องรหัสผ่านจริง?") == "y"
    let m: [String: Double] = ["baseline_secure": b2d(baseline), "secure_seen": b2d(w.everOn),
        "keys_while_secure": Double(s.secureKeys), "keys_while_plain": Double(s.plainKeys)]
    let obs = "\(kind): baseline secure=\(baseline); secure seen during typing=\(w.everOn); tap saw keys while secure=\(s.secureKeys), while not secure=\(s.plainKeys)"
    let note = askNote()
    let app = isTerminal ? "com.apple.Terminal" : w.app
    emit(idKeys, !real ? "skip" : (s.secureKeys + s.plainKeys == 0 && !w.everOn ? "unknown" : "pass"), obs, metrics: m, app: app, notes: note)
    emit(idFlag, !real ? "skip" : ((!baseline && w.everOn) ? "pass" : "fail"), obs, metrics: m, app: app)
}

func srcID(_ s: TISInputSource) -> String {
    guard let p = TISGetInputSourceProperty(s, kTISPropertyInputSourceID) else { return "" }
    return Unmanaged<CFString>.fromOpaque(p).takeUnretainedValue() as String
}
func isSelectable(_ s: TISInputSource) -> Bool {
    guard let p = TISGetInputSourceProperty(s, kTISPropertyInputSourceIsSelectCapable) else { return false }
    return CFBooleanGetValue(Unmanaged<CFBoolean>.fromOpaque(p).takeUnretainedValue())
}
// Returns (changed, osstatus, from, to) or nil if there is nothing to switch to.
func trySelect() -> (Bool, Int32, String, String)? {
    guard let list = TISCreateInputSourceList(nil, false)?.takeRetainedValue() as? [TISInputSource] else { return nil }
    let cur = TISCopyCurrentKeyboardInputSource().takeRetainedValue()
    let from = srcID(cur)
    guard let target = list.first(where: { isSelectable($0) && srcID($0) != from && srcID($0).contains("keylayout") }) else { return nil }
    let st = TISSelectInputSource(target)
    pump(0.4)
    let now = srcID(TISCopyCurrentKeyboardInputSource().takeRetainedValue())
    let changed = now == srcID(target)
    TISSelectInputSource(cur) // restore
    pump(0.3)
    return (changed, st, from, srcID(target))
}

func s4() {
    guard let ctl = trySelect() else { emit("S4", "skip", "need at least two enabled keyboard layouts"); return }
    print("ควบคุม (Secure Input ปิด): สลับได้=\(ctl.0) status=\(ctl.1)")
    openPasswordPage()
    print("Safari เปิดหน้าทดสอบ: คลิกช่องรหัสผ่านค้างไว้ อย่าพิมพ์ เครื่องมือจะลองสลับ input source ในอีก 8 วินาที")
    pump(8)
    let secure = IsSecureEventInputEnabled()
    let app = NSWorkspace.shared.frontmostApplication?.bundleIdentifier ?? ""
    guard let r = trySelect() else { emit("S4", "skip", "no switch target on second try"); return }
    let m: [String: Double] = ["secure_at_attempt": b2d(secure), "changed_secure": b2d(r.0), "osstatus": Double(r.1),
                               "control_changed": b2d(ctl.0)]
    let obs = "control (secure off): changed=\(ctl.0); with secure=\(secure): changed=\(r.0) osstatus=\(r.1) (\(r.2) -> \(r.3))"
    emit("S4", secure ? "pass" : "skip", obs, metrics: m, app: app, notes: askNote())
}

switch CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "S1" {
case "S2": typeInSecure("S2", "S3", true)
case "S4": s4()
default: typeInSecure("S1", "S3", false)
}
exit(0)
