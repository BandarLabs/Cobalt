import Foundation

/// What Mirror is doing, and how the page, the menu and Terminal say it.
public struct MirrorState: Equatable, Sendable {
    /// Whether the owner has it switched on.
    public var on = false
    /// The page on the Kobo stays there whatever happens on this Mac.
    public var held = false
    /// Mirror is open on a Kobo.
    public var open = false
    public var title = ""
    /// Where the page is from: a site's name, or the program it is open in.
    public var source = ""
    /// The program the page is open in, by the name the system knows it by,
    /// and by its own.
    public var program = ""
    public var programName = ""
    /// Whether this Mac lets Cobalt read other programs' windows, and
    /// whether it lets it take a picture of them.
    public var mayRead = true
    public var mayPicture = true
    public var trouble = ""

    public init() {}

    /// What is on the Kobo, or what it is waiting for.
    public var line: String { line(in: DisplayLanguage()) }

    public func line(in language: DisplayLanguage) -> String {
        if !on { return language.text("Off") }
        if !mayRead { return language.text("Waiting for permission to read windows") }
        if !trouble.isEmpty { return language.text(trouble) }
        if !open { return language.text("Open Mirror on your Kobo") }
        if title.isEmpty { return language.text("Nothing to show yet") }
        return source.isEmpty || source == title ? title : "\(title) · \(source)"
    }

    /// A page is up that can be kept.
    public var canHold: Bool { on && open && !title.isEmpty }

    /// The program the menu offers never to show again. The desktop is no
    /// program's.
    public var canRefuse: Bool { on && !program.isEmpty && !programName.isEmpty }
}

/// The model that reads scanned pages, formulas and tables in PDFs, as
/// `kobo mirror ocr --json` tells of it. It is fetched only when asked for.
public struct OcrModel: Decodable, Equatable, Sendable {
    public var here: Bool
    /// How much of it is on this Mac, whole or in the middle of coming.
    public var percent: Int
    public var megabytes: Int

    public init(here: Bool, percent: Int, megabytes: Int) {
        self.here = here
        self.percent = percent
        self.megabytes = megabytes
    }

    /// What it is for and what it takes, or how far it has come.
    public func line(fetching: Bool, language: DisplayLanguage = DisplayLanguage()) -> String {
        // The last of it is checked against what it should be, which takes a
        // moment with nothing arriving.
        if fetching { return percent < 100 ? language.format("Downloading, {0}%", "\(percent)") : language.text("Checking the download") }
        if here { return language.format("Uses {0} MB on this Mac.", "\(megabytes)") }
        return language.format("Reads scanned pages, formulas and tables. {0} MB.", "\(megabytes)")
    }
}

/// What is chosen about Mirror, kept in the app's own preferences so that
/// Terminal and the window change the same thing.
public struct MirrorChoices {
    public static let changed = Notification.Name("io.github.bandarlabs.cobalt.mirror.changed")

    private let defaults: UserDefaults
    public init(_ defaults: UserDefaults) { self.defaults = defaults }

    public var on: Bool {
        get { defaults.bool(forKey: "Mirror") }
        nonmutating set { defaults.set(newValue, forKey: "Mirror") }
    }

    public var held: Bool {
        get { defaults.bool(forKey: "MirrorHeld") }
        nonmutating set { defaults.set(newValue, forKey: "MirrorHeld") }
    }

    /// Programs never to show, by the names the system knows them by.
    public var never: [String] {
        get { defaults.stringArray(forKey: "MirrorNever") ?? [] }
        nonmutating set { defaults.set(Array(Set(newValue)).sorted(), forKey: "MirrorNever") }
    }
}
