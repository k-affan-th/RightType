// UNTESTED (never run on a Mac). T1-T4: tap timeout behaviour, survival after sleep/lock, callback timing.
// Usage: swift tap_robust.swift <T1|T2|T3|T4>
// Counts keyDown events and times the callback; never reads which key was pressed.
import Foundation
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

final class St {
    var keys = 0, timeouts = 0, userOff = 0, reenabled = 0
    var delayUs: UInt32 = 0
    var tap: CFMachPort?
    var durNs: [UInt64] = []
}

let cb: CGEventTapCallBack = { _, type, event, ref in
    let s = Unmanaged<St>.fromOpaque(ref!).takeUnretainedValue()
    let t0 = clock_gettime_nsec_np(CLOCK_UPTIME_RAW)
    switch type {
    case .keyDown:
        s.keys += 1
        if s.delayUs > 0 { usleep(s.delayUs) }
    case .tapDisabledByTimeout:
        s.timeouts += 1
        if let t = s.tap { CGEvent.tapEnable(tap: t, enable: true); s.reenabled += 1 } // only on timeout
    case .tapDisabledByUserInput:
        s.userOff += 1 // deliberately not re-enabled: the user or another app turned it off
    default: break
    }
    if type == .keyDown && s.delayUs == 0 { s.durNs.append(clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - t0) }
    return Unmanaged.passUnretained(event)
}

func makeTap(_ s: St) -> String? {
    let mask = CGEventMask(1) << CGEventMask(CGEventType.keyDown.rawValue)
    for (opt, name) in [(CGEventTapOptions.defaultTap, "defaultTap"), (.listenOnly, "listenOnly")] {
        if let t = CGEvent.tapCreate(tap: .cgSessionEventTap, place: .headInsertEventTap, options: opt,
                                     eventsOfInterest: mask, callback: cb,
                                     userInfo: Unmanaged.passUnretained(s).toOpaque()) {
            let src = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, t, 0)
            CFRunLoopAddSource(CFRunLoopGetCurrent(), src, .commonModes)
            CGEvent.tapEnable(tap: t, enable: true)
            s.tap = t
            return name
        }
    }
    return nil
}
func b2d(_ b: Bool) -> Double { b ? 1 : 0 }
func typeWindow(_ sec: Double) { quiet(true); pump(sec); quiet(false) }

func t1() {
    let s = St()
    guard let kind = makeTap(s) else { emit("T1", "skip", "no tap could be created; grant permissions first"); return }
    emit("T1", "unknown", "started (\(kind)); no completion recorded")
    s.delayUs = 200_000
    print("รอบ A: callback ถูกหน่วง 200 ms ต่อปุ่ม กดปุ่มรัวๆ ต่อเนื่อง 20 วินาที (กดอะไรก็ได้)")
    typeWindow(20)
    let tA = s.timeouts
    var tB = 0
    if tA == 0 {
        s.delayUs = 1_500_000
        print("รอบ B: หน่วง 1.5 วินาที กดปุ่มต่อเนื่อง 15 วินาที (ระบบพิมพ์อาจช้าลงชั่วคราว ปกติ)")
        typeWindow(15)
        tB = s.timeouts
    }
    s.delayUs = 0
    let k0 = s.keys
    print("รอบ C: กลับเป็นปกติ กดปุ่มอะไรก็ได้ 6 วินาที")
    typeWindow(6)
    let enabled = CGEvent.tapIsEnabled(tap: s.tap!)
    let after = s.keys - k0
    let m: [String: Double] = ["timeouts_200ms": Double(tA), "timeouts_1500ms": Double(tB), "reenabled": Double(s.reenabled),
        "disabled_by_user": Double(s.userOff), "keys_after_recovery": Double(after), "tap_enabled_end": b2d(enabled)]
    let obs = "\(kind): timeout events at 200ms=\(tA), at 1500ms=\(tB); re-enabled \(s.reenabled)x; disabledByUserInput=\(s.userOff); keys after recovery=\(after); enabled at end=\(enabled)"
    let status: String
    if s.keys == 0 { status = "unknown" } else if (tA + tB) > 0 && after == 0 { status = "fail" } else { status = "pass" }
    emit("T1", status, obs, metrics: m, notes: askNote())
}

// T2 = sleep/wake, T3 = lock/unlock: the same tap must still see keys afterwards.
func survive(_ id: String, _ action: String) {
    let s = St()
    guard let kind = makeTap(s) else { emit(id, "skip", "no tap could be created"); return }
    emit(id, "unknown", "started (\(kind)); no completion recorded")
    print("ก่อนเริ่ม: กดปุ่มอะไรก็ได้ 5 วินาที เพื่อยืนยันว่า tap ทำงาน")
    typeWindow(5)
    let before = s.keys
    pause("\(action) แล้วปลดล็อก/กลับมาที่หน้าต่างนี้ จากนั้นกด Enter")
    let k0 = s.keys
    print("กดปุ่มอะไรก็ได้ 8 วินาที")
    typeWindow(8)
    let after = s.keys - k0
    let enabled = CGEvent.tapIsEnabled(tap: s.tap!)
    let m: [String: Double] = ["keys_before": Double(before), "keys_after": Double(after), "tap_enabled_end": b2d(enabled),
        "disabled_by_user": Double(s.userOff), "disabled_by_timeout": Double(s.timeouts)]
    let obs = "\(kind): keys before=\(before) after=\(after); enabled at end=\(enabled); disabledByUser=\(s.userOff) timeout=\(s.timeouts)"
    emit(id, before == 0 ? "unknown" : (after > 0 ? "pass" : "fail"), obs, metrics: m, notes: askNote())
}

func t4() {
    let s = St()
    s.durNs.reserveCapacity(2048)
    guard let kind = makeTap(s) else { emit("T4", "skip", "no tap could be created"); return }
    emit("T4", "unknown", "started (\(kind)); no completion recorded")
    print("กดปุ่มอะไรก็ได้ 200 ครั้ง ตามปกติ (ไม่ต้องเร็ว) เครื่องมือจะหยุดเองเมื่อครบหรือครบ 90 วินาที")
    let start = nowSec()
    quiet(true)
    while s.keys < 200 && nowSec() - start < 90 { pump(0.25) }
    quiet(false)
    let d = s.durNs.sorted()
    guard d.count >= 20 else { emit("T4", "unknown", "only \(d.count) keys seen; need 200", metrics: ["keys": Double(d.count)]); return }
    func pct(_ p: Double) -> Double { Double(d[max(0, Int((p * Double(d.count)).rounded(.up)) - 1)]) / 1000 }
    let p50 = pct(0.5), p99 = pct(0.99), mx = Double(d.last!) / 1000
    let m: [String: Double] = ["keys": Double(d.count), "callback_us_p50": p50.rounded(), "callback_us_p99": p99.rounded(), "callback_us_max": mx.rounded()]
    let obs = "\(kind): \(d.count) keys, empty callback p50=\(Int(p50)) us p99=\(Int(p99)) us max=\(Int(mx)) us (callback does no real work)"
    emit("T4", (d.count >= 150 && p99 < 5000) ? "pass" : (d.count >= 150 ? "fail" : "unknown"), obs, metrics: m, notes: askNote())
}

switch CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "T4" {
case "T1": t1()
case "T2": survive("T2", "สั่ง Mac หลับ (เมนู Apple > Sleep) รอ 10 วินาที ปลุกให้ตื่น")
case "T3": survive("T3", "ล็อกหน้าจอ (Ctrl+Cmd+Q) รอ 10 วินาที แล้วปลดล็อก")
default: t4()
}
exit(0)
