// Prints the permission state of the app that launched this script (the terminal), then exits.
// Usage: swift preflight.swift [tap]
//   PREFLIGHT ax=<0|1> im=<0|1> post=<0|1>            (always)
//   PREFLIGHT_TAP listenOnly=<0|1> defaultTap=<0|1>   (only with the `tap` argument)
// Exit code 0 when Accessibility and Input Monitoring are both granted, 1 otherwise.
// run.sh calls this before every step that needs a permission, so a missing grant is caught
// at the start, not after the tester has walked through the whole step.
// Only calls already used by perm_tap.swift (AXIsProcessTrusted, CGPreflightListenEventAccess, tapCreate).
import Foundation
import ApplicationServices

setvbuf(stdout, nil, _IOLBF, 0)

let ax = AXIsProcessTrusted()
let im = CGPreflightListenEventAccess()
let post = CGPreflightPostEventAccess()
print("PREFLIGHT ax=\(ax ? 1 : 0) im=\(im ? 1 : 0) post=\(post ? 1 : 0)")

if CommandLine.arguments.contains("tap") {
    let cb: CGEventTapCallBack = { _, _, event, _ in Unmanaged.passUnretained(event) }
    let mask = CGEventMask(1) << CGEventMask(CGEventType.keyDown.rawValue)
    func made(_ opt: CGEventTapOptions) -> Int {
        guard let t = CGEvent.tapCreate(tap: .cgSessionEventTap, place: .headInsertEventTap, options: opt,
                                        eventsOfInterest: mask, callback: cb, userInfo: nil) else { return 0 }
        CFMachPortInvalidate(t)
        return 1
    }
    print("PREFLIGHT_TAP listenOnly=\(made(.listenOnly)) defaultTap=\(made(.defaultTap))")
}
exit(ax && im ? 0 : 1)
