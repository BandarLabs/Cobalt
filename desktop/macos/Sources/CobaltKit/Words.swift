import Foundation

/// A snapshot of the window language. Translate the template first, then
/// insert names, paths and commands exactly as supplied by the caller.
public struct DisplayLanguage: Sendable {
    public let locale: Locale?
    public let text: @Sendable (String) -> String

    public init(locale: Locale? = nil, text: @escaping @Sendable (String) -> String = { $0 }) {
        self.locale = locale
        self.text = text
    }

    func format(_ source: String, _ values: String...) -> String {
        render(source, values)
    }

    // Insert values once, even when a name itself contains a placeholder.
    public func render(_ source: String, _ values: [String]) -> String {
        let parts = text(source).components(separatedBy: "{")
        var result = parts[0]
        for part in parts.dropFirst() {
            guard let close = part.firstIndex(of: "}"), let slot = Int(part[..<close]),
                  values.indices.contains(slot) else {
                result += "{" + part
                continue
            }
            result += values[slot]
            result += part[part.index(after: close)...]
        }
        return result
    }
}


// The sentences for the states no server can describe, because in each of
// them the server is the thing that is missing, mismatched or kept away.

/// How the app came to be running, which decides a few true sentences: who
/// macOS holds responsible for reading the reader, and whether a terminal
/// is also showing what a job prints.
public enum Origin: Equatable, Sendable {
    /// `kobo ui` in a terminal started the app.
    case terminal
    /// The app was opened by itself and started the kobo command.
    case finder
}

/// Why the window has nothing behind it.
public struct Lost: Error, Equatable, Sendable {
    public enum Reason: Equatable, Sendable {
        /// The server stopped answering.
        case stopped
        /// The server answers and no longer accepts this app's token.
        case refused
        /// There is no kobo command beside the app.
        case missing(path: String)
        /// The kobo command stopped before it had a server to offer.
        case exited(said: String)
        /// The kobo command was started and said nothing in the time given.
        case silent(seconds: Int)
        /// What came back was not something this build understands.
        case garbled
    }

    public var reason: Reason

    public init(_ reason: Reason) {
        self.reason = reason
    }

    public var headline: String { headline(in: DisplayLanguage()) }

    public func headline(in language: DisplayLanguage) -> String {
        switch reason {
        case .stopped: return language.text("Cobalt lost its connection to the helper.")
        case .refused: return language.text("Your Cobalt session expired.")
        case .missing: return language.text("Cobalt’s helper is missing.")
        case .exited: return language.text("Cobalt’s helper couldn’t start.")
        case .silent(let seconds): return language.format("Cobalt’s helper timed out after {0} seconds.", String(seconds))
        case .garbled: return language.text("Cobalt couldn’t read the helper’s response.")
        }
    }

    /// What goes under the headline: the reason where there is one, or
    /// the one thing to do that the button beneath does not already do.
    /// Where the headline and the button say it all, nothing.
    public var detail: String {
        switch reason {
        case .stopped, .refused, .silent:
            return ""
        case .missing:
            // Where it was looked for is not said. An owner cannot put it
            // there, and the one thing that can is the installer.
            return "Install Cobalt again from https://bandarlabs.github.io/Cobalt/."
        case .exited(let said):
            let reason = Said.failure(said)
            if !reason.isEmpty { return Said.sentence(reason) }
            let last = said.split(separator: "\n").last.map(String.init) ?? ""
            return last.isEmpty ? "Try opening Cobalt again." : Said.sentence(last)
        case .garbled:
            return "Run kobo update in Terminal, then reopen Cobalt."
        }
    }
}

/// The app and the kobo command disagreeing about what they are.
public enum VersionTrouble: Equatable, Sendable {
    /// They do not speak the same contract, so nothing can be trusted to
    /// mean what the app thinks it means and nothing is offered.
    case contract(app: String?, kobo: String)
    /// Same contract, different releases. Things work; it is still worth
    /// saying, because the two are installed together and one was left
    /// behind.
    case release(app: String, kobo: String)

    public var blocks: Bool {
        if case .contract = self { return true }
        return false
    }

    public var headline: String {
        "Cobalt and its helper have different versions."
    }

    public var detail: String { detail(in: DisplayLanguage()) }

    public func detail(in language: DisplayLanguage) -> String {
        let update = language.text("Run kobo update in Terminal, then reopen Cobalt.")
        switch self {
        case .contract(let app, let kobo):
            let version = app.map { "Cobalt \($0)" } ?? language.text("Unknown Cobalt version")
            return "\(version) · kobo \(kobo). \(update)"
        case .release(let app, let kobo):
            return "Cobalt \(app) · kobo \(kobo). \(update)"
        }
    }
}

/// What to say when macOS is the thing in the way, and where the switch is.
public enum Privacy {
    public struct Advice: Equatable, Sendable {
        public var headline: String
        public var detail: String
        public var button: String
        /// The pane of System Settings the switch is in.
        public var settings: URL
    }

    /// A drive that looks like a reader is mounted and the system refused
    /// to let it be read.
    ///
    /// macOS asks once and remembers the answer, and it holds responsible
    /// whichever app is at the top of the chain that started the command:
    /// Cobalt when Cobalt started it, the terminal when `kobo ui` did. The
    /// switch is listed under that app's name, so the sentence has to name
    /// the right one or it sends the owner to a list their app is not in.
    public static func blocked(volume: String, origin: Origin, language: DisplayLanguage = DisplayLanguage()) -> Advice {
        let who = origin == .finder ? "Cobalt" : language.text("the terminal that started Cobalt")
        let entry = origin == .finder ? "Cobalt" : language.text("that terminal")
        return Advice(
            headline: language.format("macOS blocked USB access for {0}.", who),
            detail: language.format("In System Settings → Privacy & Security → Files and Folders, allow {0} to access removable volumes.", entry),
            button: "Open Privacy & Security",
            settings: URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders")!
        )
    }

    /// Whether a command's output reads like the local network being
    /// denied. macOS gives a program it is keeping off the network the same
    /// error as a network with no path to the address, so this is a
    /// likelihood and is worded as one.
    public static func looksKeptOffNetwork(_ said: String) -> Bool {
        said.contains("No route to host") || said.contains("os error 65")
    }

    public static func localNetwork(origin: Origin, language: DisplayLanguage = DisplayLanguage()) -> Advice {
        let who = origin == .finder ? "Cobalt" : language.text("the terminal that started Cobalt")
        return Advice(
            headline: language.format("Check local network access for {0}.", who),
            detail: language.format("In System Settings → Privacy & Security → Local Network, turn on {0}. Check that your Kobo and Mac are on the same Wi-Fi network.", who),
            button: "Open Local Network Settings",
            settings: URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork")!
        )
    }
}

/// The words of the first install, written for someone who has never used
/// Cobalt and will not open a terminal. Nothing here is lifted from what
/// the command prints: its paths and the names of the parts it installs are
/// for the disclosure beside these, not for the page.
public enum FirstRun {
    /// What an install or a removal does, in a few lines.
    public static func plan(undo: Bool) -> [String] {
        undo
            ? [
                "Remove Cobalt and its Kobo menu item.",
                "Restore the settings Cobalt changed.",
                "Keep your books and Cobalt app data.",
            ]
            : [
                "Cobalt is added to your Kobo’s storage and menu.",
                "Only this Mac will be able to manage your Kobo over Wi-Fi.",
                "Your books and Kobo software stay in place.",
            ]
    }

    /// Said before an install on a Mac, so the system's question is not a
    /// surprise and is answered the way that lets the reader be found.
    public static let localNetworkAhead = "If macOS asks for local network access, choose Allow so Cobalt can find your Kobo."

    /// Why a Kobo that is plugged in still offers no storage after Connect
    /// has had time to be tapped. There are two real causes and both are
    /// said, because the owner is the only one who can tell which.
    public static let connectCauses = [
        "Some cables only charge. Connect your Kobo directly to this Mac with a USB data cable.",
        "On a new Kobo, finish choosing a language, joining Wi-Fi and signing in before connecting to your Mac.",
    ]

    /// What the owner does with the reader once Cobalt is on it.
    public static func onTheReader(menuCorner: String?, language: DisplayLanguage = .init()) -> [String] {
        [
            "Unplug your Kobo. If it shows “Updating”, let it restart. Otherwise, restart it with the power button.",
            "Wait one minute on the home screen, then join the same Wi-Fi as this Mac.",
            language.format("Open the menu at the {0} of its screen and choose Cobalt.",
                            language.text(menuCorner ?? "bottom right")),
        ]
    }

    /// Why the reader was not found, most likely first.
    public static func notFoundCauses(_ stage: SetupStage) -> [String] {
        switch stage {
        case .several:
            return ["Put the others to sleep and scan again."]
        case .noNetwork:
            return ["Connect this Mac to your Kobo’s Wi-Fi network and scan again."]
        default:
            return [
                "Wake your Kobo and open Cobalt from its menu.",
                "Use the same Wi-Fi network on both devices. Some guest networks block connections between devices.",
                "Allow Cobalt in System Settings → Privacy & Security → Local Network.",
            ]
        }
    }
}

/// What is asked before the window closes on work that is not finished.
public struct QuitQuestion: Equatable, Sendable {
    public var title: String
    public var detail: String
    public var stay: String
    public var leave: String
}

/// What to say about a reader whose storage will not take a write.
public enum Storage {
    /// The server refuses a write to such a card with its own sentence.
    /// This is for before anything is tried, so the owner is not offered a
    /// button that can only fail.
    /// The remedy is the server's own, word for word, so the owner reads
    /// one piece of advice whichever of the two says it.
    public static let readOnly = "Your Kobo’s storage is read-only. Eject it, unplug it, then restart it and reconnect."
}
