import AppKit
import CobaltKit

/// Changes what the Mac app is doing from Terminal.
///
/// What is chosen is kept in the app's preferences and the app is told to
/// look, so the switch in the window and the command are one switch. The app
/// that is meant is the one this program came inside.
@MainActor
enum Tell {
    static func run(_ word: String, _ rest: [String]) async -> Int32 {
        guard let app = enclosing(), let name = app.bundleIdentifier else {
            complain("Cobalt for Mac was not found. Install it from the Cobalt website.")
            return 1
        }
        // Inside the app's bundle this program goes by the app's name, and
        // its own preferences are the app's.
        let defaults = UserDefaults.standard
        let choices = MirrorChoices(defaults)
        let running = { !NSRunningApplication.runningApplications(withBundleIdentifier: name).isEmpty }
        switch word {
        case "on":
            choices.on = true
            defaults.synchronize()
            if !running() {
                let how = NSWorkspace.OpenConfiguration()
                how.activates = false
                how.arguments = ["--out-of-sight"]
                do { _ = try await NSWorkspace.shared.openApplication(at: app.bundleURL, configuration: how) } catch {
                    complain("Cobalt could not be opened: \(error.localizedDescription)")
                    return 1
                }
            }
        case "off":
            choices.on = false
            choices.held = false
        case "hold", "follow":
            guard choices.on, running() else {
                complain("Mirror is off. Turn it on with kobo mirror on.")
                return 1
            }
            choices.held = word == "hold"
        case "never", "allow":
            for program in rest {
                guard let program = identifier(program) else {
                    complain("There is no app called \(program) on this Mac.")
                    return 1
                }
                choices.never =
                    word == "never"
                    ? choices.never + [program] : choices.never.filter { $0 != program }
            }
            print(choices.never.isEmpty ? "No apps are left out by you." : choices.never.map(title).joined(separator: "\n"))
        case "state":
            print(!choices.on ? "off" : !running() ? "closed" : choices.held ? "held" : "on")
            return 0
        default: return 2
        }
        defaults.synchronize()
        DistributedNotificationCenter.default().postNotificationName(
            MirrorChoices.changed, object: nil, userInfo: nil, deliverImmediately: true)
        return 0
    }

    /// Said where answers are said. The system writes notes of its own to
    /// the other place, and nobody typing a command wants to read those.
    private static func complain(_ words: String) { print(words) }

    /// The app bundle this program is in.
    private static func enclosing() -> Bundle? {
        let program = Bundle.main.executableURL?.resolvingSymlinksInPath()
        let app = program?.deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent()
        return app.flatMap { $0.pathExtension == "app" ? Bundle(url: $0) : nil }
    }

    /// An app by its name, as it is written under its icon, or by the name
    /// the system knows it by.
    private static func identifier(_ named: String) -> String? {
        if NSWorkspace.shared.urlForApplication(withBundleIdentifier: named) != nil { return named }
        let open = NSWorkspace.shared.runningApplications.first {
            $0.localizedName?.caseInsensitiveCompare(named) == .orderedSame
        }
        if let found = open?.bundleIdentifier { return found }
        let folders = [
            "/Applications", "/System/Applications", "/System/Applications/Utilities",
            NSHomeDirectory() + "/Applications",
        ]
        return folders.lazy.compactMap { Bundle(path: "\($0)/\(named).app")?.bundleIdentifier }.first
    }

    private static func title(_ program: String) -> String {
        guard let place = NSWorkspace.shared.urlForApplication(withBundleIdentifier: program) else {
            return program
        }
        return place.deletingPathExtension().lastPathComponent
    }
}
