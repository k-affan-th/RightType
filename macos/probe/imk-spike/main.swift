// SPIKE, UNTESTED (never built on a Mac). Minimal InputMethodKit input method for tests I1-I5.
// It records nothing: any letter/digit shows the canned marked text, space commits it.
import Cocoa
import InputMethodKit

let connectionName = Bundle.main.object(forInfoDictionaryKey: "InputMethodConnectionName") as? String
    ?? "th.righttype.inputmethod.spike_Connection"
// Keep the server alive for the life of the process.
let server = IMKServer(name: connectionName, bundleIdentifier: Bundle.main.bundleIdentifier)
_ = server
NSApplication.shared.run()
