import Foundation

/// What the window says about itself around the place that is open: the
/// name the sidebar gives the reader, and the line under the window's title.
///
/// The sidebar used to end in two lines of small text that said which reader
/// was plugged in. A sidebar is a list of places and nothing else, so the
/// same facts are now carried by the things a window already has. The reader
/// is named where the reader is listed, and what is true of it is said under
/// the title of whichever place is open.
public enum Chrome {
    /// The reader's place is called by the reader's own name while one is
    /// plugged in, the way a disk is in the Finder. With none, or with
    /// several and none chosen, there is no one name to give it.
    public static func readerTitle(_ chosen: Chosen) -> String {
        chosen.reader?.model ?? Place.reader.title
    }

    /// The line under the title. It says what the reader has, which reader
    /// the apps are for, or when a send last arrived, and says nothing while
    /// there is no server to have told it or the place is saying it already.
    public static func subtitle(for place: Place, connected: Bool, state: ServerState?, chosen: Chosen, send: SendInfo?, now: Date, wifiReader: String? = nil, route: ReaderRoute = .wifi, scanning: Bool = false, language: DisplayLanguage = DisplayLanguage()) -> String {
        guard connected, state != nil else { return "" }
        switch place {
        case .reader:
            // With no reader, or several to choose from, the place itself
            // says so in the middle of the window, and a second saying of
            // it an inch above would be the same words twice.
            guard case .one(let reader, _) = chosen else { return "" }
            return language.text(cobalt(on: reader))
        case .apps:
            switch chosen {
            case .none:
                if let wifiReader { return "\(wifiReader) · \(route.name)" }
                return language.text(scanning ? "Looking for readers…" : "Browse only")
            case .several(let readers): return language.format("{0} readers connected", String(readers.count))
            case .one(let reader, _): return reader.model
            }
        case .send:
            if let wifiReader, send?.readers.count == 1, send?.readers.first?.name == wifiReader {
                return language.format("Connected via {0}", route.name)
            }
            guard let send, !send.readers.isEmpty, let reached = send.reached else { return "" }
            return Advice.lastReached(reached, readers: send.readers.count, now: now, language: language)
        }
    }

    /// The Cobalt on a reader in the fewest words that are still the truth
    /// about it.
    public static func cobalt(on reader: Reader) -> String {
        if let problem = reader.cobaltProblem, !problem.isEmpty { return "Cobalt damaged" }
        guard let cobalt = reader.cobalt else { return "Cobalt not installed" }
        return "Cobalt \(cobalt.cobaltVersion)"
    }

    /// What stands under a plugged-in reader's name: that it is connected,
    /// and the name this computer sends to it by when it has one.
    public static func connection(of reader: Reader) -> String {
        guard let name = reader.savedAs, !name.isEmpty else { return "Connected" }
        return "Connected · Saved as “\(name)”"
    }

    /// A battery in the words its row has room for: "64%", or "64%,
    /// charging".
    public static func battery(_ battery: Battery) -> String {
        battery.charging ? "\(battery.percent)%, charging" : "\(battery.percent)%"
    }

    /// The system's symbol for a battery at this level: the one with the
    /// bolt while it charges, and otherwise the nearest of the five levels
    /// the system draws.
    public static func batterySymbol(_ battery: Battery) -> String {
        if battery.charging { return "battery.100percent.bolt" }
        switch battery.percent {
        case ..<13: return "battery.0percent"
        case ..<38: return "battery.25percent"
        case ..<63: return "battery.50percent"
        case ..<88: return "battery.75percent"
        default: return "battery.100percent"
        }
    }

    /// The heading over what is waiting to be sent. A reader the owner named
    /// is called by that name. The name every first reader is saved under is
    /// "kobo", which at the head of a list reads as a word and not a name.
    public static func waitingHeading(readers: [SavedReader], chosen: String, language: DisplayLanguage = DisplayLanguage()) -> String {
        guard !readers.isEmpty else { return language.text("Waiting for a Reader") }
        if readers.count > 1 { return language.text("Waiting") }
        let name = readers[0].name
        return name.lowercased() == "kobo" ? language.text("Waiting for Your Kobo") : language.format("Waiting for “{0}”", name)
    }

    /// Where a browser stands, in the two or three words its row has room
    /// for. A browser that has been set up and still wants a folder picked
    /// in its own window is not finished, and the row says so, until its
    /// extension has reached the kobo command, which only a loaded one can.
    public static func browserState(_ browser: Browser) -> String {
        guard browser.setUp else { return "Not set up" }
        if browser.contacted { return "Set up" }
        return Advice.browserStep(browser.step, title: browser.title).paths.isEmpty ? "Set up" : "One step left"
    }

    /// The application a browser's row borrows its icon from. The server
    /// names browsers by short ids of its own, and the system knows them by
    /// these. One it has not heard of gets a plain symbol.
    public static func browserBundle(_ id: String) -> String? {
        switch id {
        case "safari": return "com.apple.Safari"
        case "chrome": return "com.google.Chrome"
        case "chromium": return "org.chromium.Chromium"
        case "edge": return "com.microsoft.edgemac"
        case "brave": return "com.brave.Browser"
        case "firefox": return "org.mozilla.firefox"
        default: return nil
        }
    }
}
