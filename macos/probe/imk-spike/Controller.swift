// SPIKE, UNTESTED. Echoes a canned Thai string as marked text; space commits it.
import Cocoa
import InputMethodKit

@objc(RTSpikeController)
final class RTSpikeController: IMKInputController {
    static let canned = "ก้าวไกล"
    private var composing = false
    private let notFound = NSRange(location: NSNotFound, length: NSNotFound)

    // Tell IMK we want key-down events delivered to handle(_:client:).
    override func recognizedEvents(_ sender: Any!) -> Int {
        Int(NSEvent.EventTypeMask.keyDown.rawValue)
    }

    override func handle(_ event: NSEvent!, client sender: Any!) -> Bool {
        guard let event = event, event.type == .keyDown, let client = sender as? IMKTextInput else { return false }
        if !event.modifierFlags.intersection([.command, .control, .option]).isEmpty { return false }
        switch event.keyCode {
        case 49: // space: commit the canned text and swallow the space
            guard composing else { return false }
            commit(client)
            return true
        case 51, 53: // backspace / escape: drop the marked text
            guard composing else { return false }
            cancel(client)
            return true
        case 36, 76: // return: commit, then let the app see return
            if composing { commit(client) }
            return false
        default:
            let ch = event.charactersIgnoringModifiers?.unicodeScalars.first
            guard let c = ch, CharacterSet.alphanumerics.contains(c) else {
                if composing { commit(client) }
                return false
            }
            showMarked(client)
            return true
        }
    }

    override func commitComposition(_ sender: Any!) {
        if composing, let client = sender as? IMKTextInput { commit(client) }
    }

    private func showMarked(_ client: IMKTextInput) {
        let text = NSAttributedString(string: Self.canned, attributes: [.underlineStyle: NSUnderlineStyle.single.rawValue])
        client.setMarkedText(text, selectionRange: NSRange(location: Self.canned.utf16.count, length: 0), replacementRange: notFound)
        composing = true
    }

    private func commit(_ client: IMKTextInput) {
        client.insertText(Self.canned, replacementRange: notFound)
        composing = false
    }

    private func cancel(_ client: IMKTextInput) {
        client.setMarkedText("", selectionRange: NSRange(location: 0, length: 0), replacementRange: notFound)
        composing = false
    }
}
