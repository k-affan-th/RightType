// UNTESTED (never run on a Mac). P1-P6: which permissions CGEventTapCreate needs, and what a revoke does.
// Usage: swift perm_tap.swift <P1|P2|P3|P4|P56>
// Counts keyDown events only; never reads which key was pressed.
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

final class St { var keys = 0; var timeouts = 0; var userOff = 0 }

let cb: CGEventTapCallBack = { _, type, event, ref in
    let s = Unmanaged<St>.fromOpaque(ref!).takeUnretainedValue()
    switch type {
    case .keyDown: s.keys += 1
    case .tapDisabledByTimeout: s.timeouts += 1
    case .tapDisabledByUserInput: s.userOff += 1
    default: break
    }
    return Unmanaged.passUnretained(event)
}

func makeTap(_ opt: CGEventTapOptions, _ s: St) -> CFMachPort? {
    let mask = CGEventMask(1) << CGEventMask(CGEventType.keyDown.rawValue)
    guard let t = CGEvent.tapCreate(tap: .cgSessionEventTap, place: .headInsertEventTap, options: opt,
                                    eventsOfInterest: mask, callback: cb,
                                    userInfo: Unmanaged.passUnretained(s).toOpaque()) else { return nil }
    let src = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, t, 0)
    CFRunLoopAddSource(CFRunLoopGetCurrent(), src, .commonModes)
    CGEvent.tapEnable(tap: t, enable: true)
    return t
}
func b2d(_ b: Bool) -> Double { b ? 1 : 0 }

// P1-P4: record what is granted, try both tap kinds, count keyDowns for 10 s.
func stageTest(_ id: String) {
    let expect: [String: (Bool, Bool)] = ["P1": (false, false), "P2": (true, false), "P3": (false, true), "P4": (true, true)]
    let want = expect[id] ?? (false, false)
    let ax = AXIsProcessTrusted(), im = CGPreflightListenEventAccess()
    emit(id, "unknown", "started; ax=\(ax) inputMonitoring=\(im); no completion recorded")
    let a = St(), b = St()
    let ta = makeTap(.listenOnly, a), tb = makeTap(.defaultTap, b)
    print("สร้าง tap แล้ว: listenOnly=\(ta != nil) defaultTap=\(tb != nil)")
    print("ถ้ามีหน้าต่างขอสิทธิ์ขึ้นมา ให้ปิด/กดไม่อนุญาต อย่าเพิ่งให้สิทธิ์")
    print("ตอนนี้กดปุ่มอะไรก็ได้ 5-10 ครั้ง (เครื่องมือแค่นับ ไม่เก็บว่ากดอะไร) รอ 10 วินาที")
    quiet(true); pump(10); quiet(false)
    var shown = ""
    if id == "P1" {
        let c = askChoice("ระบบขอสิทธิ์อะไร? 1=ไม่ขออะไร 2=Accessibility 3=Input Monitoring 4=ทั้งสอง/อื่นๆ", 4)
        shown = ["", "no prompt", "Accessibility prompt", "Input Monitoring prompt", "both/other prompt"][c ?? 0]
    }
    let m: [String: Double] = ["ax": b2d(ax), "input_monitoring": b2d(im),
        "listen_only_created": b2d(ta != nil), "default_tap_created": b2d(tb != nil),
        "keys_listen_only": Double(a.keys), "keys_default": Double(b.keys)]
    let obs = "ax=\(ax) inputMonitoring=\(im); listenOnly \(ta != nil ? "created" : "failed") keys=\(a.keys); defaultTap \(tb != nil ? "created" : "failed") keys=\(b.keys)" + (shown.isEmpty ? "" : "; system showed: \(shown)")
    let note = askNote()
    if (ax, im) != want {
        emit(id, "skip", "setup mismatch, expected ax=\(want.0) im=\(want.1); " + obs, metrics: m, notes: note)
    } else if id == "P4" {
        emit(id, (a.keys + b.keys) > 0 ? "pass" : "fail", obs, metrics: m, notes: note)
    } else {
        emit(id, "pass", obs, metrics: m, notes: note)
    }
    if let t = ta { CFMachPortInvalidate(t) }
    if let t = tb { CFMachPortInvalidate(t) }
}

// P5 + P6: revoke while the tap runs, then grant again without restarting this process.
func p56() {
    let ax0 = AXIsProcessTrusted(), im0 = CGPreflightListenEventAccess()
    let s = St()
    var kind = "defaultTap"
    var tap = makeTap(.defaultTap, s)
    if tap == nil { kind = "listenOnly"; tap = makeTap(.listenOnly, s) }
    guard let t = tap else {
        emit("P5", "skip", "no tap could be created (ax=\(ax0) im=\(im0)); grant both first")
        emit("P6", "skip", "no tap could be created"); return
    }
    emit("P5", "unknown", "started (\(kind)); process may have died during revoke")
    print("""

    ทำตอนนี้: เปิด System Settings > Privacy & Security > Accessibility (และ Input Monitoring)
    ปิดสวิตช์ของแอปเทอร์มินัลที่คุณใช้รันสคริปต์นี้ แล้วลองพิมพ์ในแอปอื่นต่อไปเรื่อยๆ ภายใน 40 วินาที
    (ถ้ามีข้อความ Quit & Reopen ให้ปิดไปก่อน ถ้า Terminal ปิดตัวเอง ให้เปิดใหม่แล้วรัน ./run.sh ต่อ)
    """)
    let start = nowSec(); var last = start; var maxGap = 0.0
    var flipAt: Double? = nil; var keysAtFlip = 0
    var enabledNow = true; var enabledChanges = 0
    quiet(true)
    while nowSec() - start < 40 {
        pump(0.25)
        let n = nowSec(); maxGap = max(maxGap, n - last - 0.25); last = n
        if flipAt == nil && ((ax0 && !AXIsProcessTrusted()) || (im0 && !CGPreflightListenEventAccess())) {
            flipAt = n - start; keysAtFlip = s.keys
        }
        let e = CGEvent.tapIsEnabled(tap: t)
        if e != enabledNow { enabledNow = e; enabledChanges += 1 }
    }
    quiet(false)
    let after = s.keys - keysAtFlip
    var m: [String: Double] = ["revoke_seen": b2d(flipAt != nil), "keys_total": Double(s.keys),
        "tap_enabled_end": b2d(enabledNow), "tap_enabled_changes": Double(enabledChanges),
        "disabled_by_user_events": Double(s.userOff), "disabled_by_timeout_events": Double(s.timeouts),
        "max_loop_stall_ms": (maxGap * 1000).rounded()]
    if let f = flipAt {
        m["revoke_after_s"] = f.rounded(); m["keys_after_revoke"] = Double(after)
        let ok = ask("ระบบยังพิมพ์ได้ปกติระหว่างนั้น (ไม่ค้าง)?")
        let obs = "\(kind): revoke seen at \(Int(f))s; tap enabled at end=\(enabledNow); keys after revoke=\(after); disabledByUserInput=\(s.userOff) timeout=\(s.timeouts); max loop stall \(Int(maxGap * 1000)) ms"
        let note = askNote()
        emit("P5", ok == "y" ? (maxGap < 2 ? "pass" : "fail") : (ok == "n" ? "fail" : "unknown"), obs, metrics: m, notes: note)
    } else {
        emit("P5", "skip", "permission revoke not observed within 40 s (\(kind))", metrics: m)
    }
    // P6
    pause("ตอนนี้เปิดสวิตช์สิทธิ์คืนให้เทอร์มินัล แล้วกลับมาที่นี่")
    let k0 = s.keys
    let s2 = St(); let t2 = makeTap(.listenOnly, s2)
    print("กดปุ่มอะไรก็ได้ 8 วินาที (รอบที่ 1: ไม่ทำอะไรกับ tap เดิม)")
    quiet(true); pump(8); quiet(false)
    let resumed = s.keys > k0
    let k1 = s.keys
    CGEvent.tapEnable(tap: t, enable: true)
    print("กดปุ่มอะไรก็ได้ 8 วินาทีอีกครั้ง (รอบที่ 2: เปิด tap เดิมใหม่แล้ว)")
    quiet(true); pump(8); quiet(false)
    let resumed2 = s.keys > k1
    let granted = AXIsProcessTrusted() || CGPreflightListenEventAccess()
    let m6: [String: Double] = ["old_tap_resumed": b2d(resumed), "old_tap_resumed_after_reenable": b2d(resumed2),
        "new_tap_created": b2d(t2 != nil), "new_tap_keys": Double(s2.keys)]
    let obs6 = "old tap resumed on its own=\(resumed); after tapEnable=\(resumed2); new tap created=\(t2 != nil) keys=\(s2.keys); permission visible=\(granted)"
    emit("P6", !granted ? "skip" : ((resumed || resumed2 || s2.keys > 0) ? "pass" : "fail"), obs6, metrics: m6, notes: askNote())
    CFMachPortInvalidate(t)
    if let x = t2 { CFMachPortInvalidate(x) }
}

let stage = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "P1"
if stage == "P56" { p56() } else { stageTest(stage) }
exit(0)
