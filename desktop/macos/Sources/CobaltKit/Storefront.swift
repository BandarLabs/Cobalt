import Foundation

/// The reader the Apps place is about: one plugged in, whose card this Mac
/// writes to, or one saved here that answered on Wi-Fi, which installs from
/// its own signed catalog when the Mac asks it to.
public enum AppsTarget: Equatable, Sendable {
    case cable(Reader)
    case wifi(String)

    /// Whether Cobalt is there to install into. A reader is only found on
    /// Wi-Fi through the login Cobalt set up, so one found there has it.
    public var hasCobalt: Bool {
        if case .cable(let reader) = self { return reader.cobalt != nil }
        return true
    }

    /// The room on its card, when the server read it.
    public var freeBytes: Int64? {
        if case .cable(let reader) = self { return reader.freeBytes }
        return nil
    }

    /// The reader on the cable, which is the one that wants ejecting after
    /// a change.
    public var plugged: Reader? {
        if case .cable(let reader) = self { return reader }
        return nil
    }

    /// What the lists of apps belong to. When it changes they are dropped.
    public var key: String {
        switch self {
        case .cable(let reader): return "\(reader.volume) \(reader.cobalt?.cobaltVersion ?? "")"
        case .wifi(let name): return "wifi \(name)"
        }
    }

    /// Which reader this is, as nearly as the window can tell, for a
    /// question that has to be carried out on the reader it was asked
    /// about.
    public var pin: AppsPin {
        switch self {
        case .cable(let reader):
            return AppsPin(reader: .cable(reader.volume), model: reader.model, modelCode: reader.modelCode, savedAs: reader.savedAs, cobalt: reader.cobalt?.cobaltVersion)
        case .wifi(let name):
            return AppsPin(reader: .wifi(name))
        }
    }
}

/// A reader held on to while the owner is asked about it.
///
/// Every Kobo mounts its card under the same name unless the owner renamed
/// it, so the volume alone cannot tell one reader on the cable from the
/// next. The model, the name it was saved under and its Cobalt go with it,
/// and a reader that differs in any of them is taken for another one.
public struct AppsPin: Equatable, Sendable {
    public var reader: AppsReader
    public var model: String?
    public var modelCode: String?
    public var savedAs: String?
    public var cobalt: String?

    public init(reader: AppsReader, model: String? = nil, modelCode: String? = nil, savedAs: String? = nil, cobalt: String? = nil) {
        self.reader = reader
        self.model = model
        self.modelCode = modelCode
        self.savedAs = savedAs
        self.cobalt = cobalt
    }
}

/// An app as the store shows it: what the store says it is, laid over with
/// what is true of it on the reader the Apps place is about.
public struct StoreEntry: Equatable, Sendable, Identifiable {
    public var id: String
    public var title: String
    public var summary: String
    public var description: String
    public var needs: [String]
    public var access: [String]
    public var setup: [SetupStep]
    /// What connecting its account asks for, when it has one to connect.
    public var account: AccountForm?
    public var shots: [Shot]
    public var releaseNotes: String
    /// The version on offer: the catalog's where there is one, since the
    /// catalog is newer than the kobo command can be.
    public var version: String
    public var installedVersion: String?
    public var updateAvailable = false
    public var runsOnThisReader = true
    public var minimumCobaltVersion: String?
    public var bytes: Int64?
    public var fits: Bool?
    /// Whether the catalog for this reader lists it, which is what makes it
    /// something that can be installed from here.
    public var offered = false

    public var isInstalled: Bool { installedVersion != nil }
}

public struct StoreSection: Equatable, Sendable, Identifiable {
    public var id: String
    public var title: String
    public var entries: [StoreEntry]
}

/// How much of the store the Apps place is showing: all of it, what the
/// reader holds, or only what could be updated.
public enum StoreScope: String, CaseIterable, Identifiable, Sendable {
    case all, onReader, updates

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .all: return "All"
        case .onReader: return "On Reader"
        case .updates: return "Updates"
        }
    }
}

/// The store as the Apps place lays it out.
public struct Storefront: Equatable, Sendable {
    /// What the reader holds, by title.
    public var onReader: [StoreEntry]
    /// Everything else, in the store's groups and the store's order.
    public var sections: [StoreSection]
    /// The ids that can be updated on this reader as it stands.
    public var updates: [String]
    /// How many apps there are before the search narrows them.
    public var total: Int

    public var isEmpty: Bool { onReader.isEmpty && sections.allSatisfy(\.entries.isEmpty) }

    public func entry(_ id: String) -> StoreEntry? {
        onReader.first { $0.id == id } ?? sections.lazy.flatMap(\.entries).first { $0.id == id }
    }

    /// The sections one scope shows, in the order they are read.
    ///
    /// An app that can be updated is listed under Updates and, while the
    /// whole store is showing, nowhere else: the same cell twice on one
    /// screen reads as two apps. Asked for what is on the reader, it is
    /// there with the rest, because then the question is what the reader
    /// holds and it holds that too.
    public func sections(in scope: StoreScope) -> [StoreSection] {
        let pending = onReader.filter { updates.contains($0.id) }
        let updating = StoreSection(id: "updates", title: "Updates", entries: pending)
        switch scope {
        case .all:
            let settled = onReader.filter { !updates.contains($0.id) }
            let held = StoreSection(id: "on-reader", title: "On This Reader", entries: settled)
            return ([updating, held] + sections).filter { !$0.entries.isEmpty }
        case .onReader:
            return [StoreSection(id: "on-reader", title: "On This Reader", entries: onReader)].filter { !$0.entries.isEmpty }
        case .updates:
            return [updating].filter { !$0.entries.isEmpty }
        }
    }

    /// Lays the store's description of each app over what the reader and
    /// its catalog say about it.
    ///
    /// The store is compiled into the kobo command and knows what every app
    /// is, with pictures, and nothing about any reader. The catalog is
    /// fetched for one reader and knows what can be installed on it, at
    /// what version and size, and nothing about pictures. They are joined
    /// by id. An app the catalog offers that the store has not heard of,
    /// published after this kobo was built, is listed under a heading of
    /// its own with the catalog's words and no pictures. With no reader
    /// there is no catalog, and the store is still all there to read.
    public static func arrange(store: Store?, installed: [AppEntry]?, catalog: [AppEntry]?, query: String?,
                               locale: Locale = .current, display: (String) -> String = { $0 }) -> Storefront {
        let shelf = Shelf.arrange(installed: installed, catalog: catalog, query: "")
        let wanted = (query ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased(with: locale)
        func matches(_ entry: StoreEntry) -> Bool {
            wanted.isEmpty || entry.id.lowercased().contains(wanted) ||
                [entry.title, entry.summary, entry.description].contains {
                    display($0).lowercased(with: locale).contains(wanted) || $0.lowercased(with: locale).contains(wanted)
                }
        }
        func entry(for listed: ListedApp?, known: StoreApp?) -> StoreEntry? {
            guard listed != nil || known != nil else { return nil }
            let app = listed?.app
            return StoreEntry(
                id: known?.id ?? app?.id ?? "",
                title: known?.title ?? app?.title ?? "",
                // The catalog's line is the app's own, from its signed
                // manifest, and is at least as new as the store's.
                summary: [app?.summary, known?.summary].compactMap { $0 }.first { !$0.isEmpty } ?? "",
                description: known?.description ?? "",
                needs: known?.needs ?? [],
                access: known?.access ?? app?.capabilities ?? [],
                setup: known?.setup ?? [],
                account: known?.account,
                shots: known?.shots ?? [],
                releaseNotes: known?.releaseNotes ?? "",
                version: [app?.version, known?.version].compactMap { $0 }.first { !$0.isEmpty } ?? "",
                installedVersion: app?.installedVersion,
                updateAvailable: app?.updateAvailable ?? false,
                runsOnThisReader: app?.runsOnThisReader ?? true,
                minimumCobaltVersion: app?.minimumCobaltVersion ?? known?.minimumCobaltVersion,
                bytes: app?.bytes,
                fits: app?.fits,
                offered: listed?.inCatalog ?? false
            )
        }

        let onReader = shelf.installed.compactMap { entry(for: $0, known: store?.apps[$0.id]) }
        let held = Set(onReader.map(\.id))
        var available: [String: ListedApp] = [:]
        for listed in shelf.available { available[listed.id] = listed }

        var sections: [StoreSection] = []
        var placed = held
        for group in store?.groups ?? [] {
            let entries = group.apps.filter { !placed.contains($0) }.compactMap { id in
                entry(for: available[id], known: store?.apps[id])
            }
            placed.formUnion(entries.map(\.id))
            sections.append(StoreSection(id: group.id, title: group.title, entries: entries))
        }
        // Known to the store and in none of its groups: still an app.
        let ungrouped = (store?.apps.values.filter { !placed.contains($0.id) } ?? []).sorted { $0.title < $1.title }
        let strays = ungrouped.compactMap { entry(for: available[$0.id], known: $0) }
        placed.formUnion(strays.map(\.id))
        let unheard = shelf.available.filter { !placed.contains($0.id) }.compactMap { entry(for: $0, known: nil) }
        if !strays.isEmpty || !unheard.isEmpty {
            sections.append(StoreSection(id: "more", title: store == nil ? "Available" : "More", entries: strays + unheard))
        }

        let total = onReader.count + sections.reduce(0) { $0 + $1.entries.count }
        return Storefront(
            onReader: onReader.filter(matches),
            sections: sections.map { StoreSection(id: $0.id, title: $0.title, entries: $0.entries.filter(matches)) }.filter { !$0.entries.isEmpty },
            updates: shelf.updates,
            total: total
        )
    }
}

public enum StoreWords {
    /// Which picture a step from one in a row lands on. It stops at the
    /// ends and does not go round. The page steps the same way.
    public static func galleryStep(from index: Int, by: Int, count: Int) -> Int {
        min(max(index + by, 0), max(count - 1, 0))
    }

    /// The one thing an app's cell offers to do, or that nothing is on
    /// offer.
    public enum Offer: Equatable, Sendable {
        /// It can be installed on the reader as it stands.
        case get
        case update
        /// It is on the reader and there is nothing newer to have, or
        /// nothing newer this reader could run.
        case installed
        /// Nothing can be done from here, for a reason the app's page gives.
        case none
    }

    /// The cell and the page ask the same question and must get the same
    /// answer, or a cell would offer what its own page then refuses.
    public static func offer(for entry: StoreEntry, target: AppsTarget?, hasCatalog: Bool) -> Offer {
        guard let target, target.hasCobalt else { return .none }
        let clear = obstacle(to: entry, target: target, hasCatalog: hasCatalog).isEmpty
        if entry.isInstalled { return entry.updateAvailable && clear ? .update : .installed }
        return entry.offered && clear ? .get : .none
    }

    /// The line of facts under an app's name on its page: its version, what
    /// the reader has when that differs, its size, and the Cobalt it needs.
    public static func facts(_ entry: StoreEntry) -> String {
        var parts: [String] = []
        if let installed = entry.installedVersion {
            parts.append("Version \(installed) installed")
            if entry.updateAvailable, !entry.version.isEmpty { parts.append("\(entry.version) available") }
        } else if !entry.version.isEmpty {
            parts.append("Version \(entry.version)")
        }
        if let bytes = entry.bytes { parts.append(Advice.fileSize(bytes)) }
        if let minimum = entry.minimumCobaltVersion, !minimum.isEmpty { parts.append("Needs Cobalt \(minimum) or newer") }
        return parts.joined(separator: " · ")
    }

    /// One row of an app's Information: a name and what is true under it,
    /// which for the access an app asks for is more than one line.
    public struct Fact: Equatable, Sendable, Identifiable {
        public var label: String
        public var values: [String]

        public var id: String { label }
    }

    /// Everything about an app that is a fact and not prose, in the order a
    /// store lists such things. A row with nothing known for it is left out.
    public static func information(_ entry: StoreEntry) -> [Fact] {
        var rows: [Fact] = []
        if !entry.version.isEmpty { rows.append(Fact(label: "Version", values: [entry.version])) }
        if let installed = entry.installedVersion { rows.append(Fact(label: "On this reader", values: [installed])) }
        if let bytes = entry.bytes { rows.append(Fact(label: "Size", values: [Advice.fileSize(bytes)])) }
        let needs = (entry.minimumCobaltVersion.map { ["Cobalt \($0) or newer"] } ?? []) + entry.needs
        if !needs.isEmpty { rows.append(Fact(label: "Requires", values: needs)) }
        if !entry.access.isEmpty { rows.append(Fact(label: "Access", values: entry.access)) }
        return rows
    }

    /// What to say when a scope has nothing in it, which is a different
    /// sentence for each reason it can be empty: nothing matched, there is
    /// no reader to ask, or the reader really has nothing of the kind.
    /// `onWifi` is a saved reader answering on Wi-Fi with nothing plugged
    /// in, which is a reader whose apps are known like one on the cable.
    public static func nothing(in scope: StoreScope, query: String, chosen: Chosen, hasCatalog: Bool, onWifi: Bool = false) -> String {
        let wanted = query.trimmingCharacters(in: .whitespacesAndNewlines)
        if !wanted.isEmpty { return "No app matches “\(wanted)”." }
        if scope == .all { return "The store has no apps in it." }
        switch chosen {
        case .none where onWifi: break
        case .none: return "No reader is connected."
        case .several: return "No reader is chosen."
        case .one(let reader, _) where reader.cobalt == nil: return "Cobalt is not on this reader."
        case .one: break
        }
        if scope == .onReader { return "No apps are on this reader." }
        return hasCatalog ? "Every app on this reader is up to date." : "Updates are not known without the app catalog."
    }

    /// Allow room for a preview, three lines of text and an install action.
    public static func columns(across width: Double) -> Int {
        min(max(Int(width / 360), 1), 3)
    }

    /// Why one app has no button where its neighbours have one, in the two
    /// or three words that fit where the button would be. Nothing is said
    /// when the reason is the same for every app, no reader within reach or
    /// one with no Cobalt on it, because that is said once above them all.
    public static func cellNote(for entry: StoreEntry, target: AppsTarget?, hasCatalog: Bool) -> String {
        guard let target, target.hasCobalt, !entry.isInstalled else { return "" }
        if !entry.runsOnThisReader {
            guard let wanted = entry.minimumCobaltVersion, !wanted.isEmpty else { return "Needs a newer Cobalt" }
            return "Needs Cobalt \(wanted)"
        }
        if entry.fits == false { return "Not enough space" }
        if !entry.offered, hasCatalog { return "Not offered" }
        return ""
    }

    /// What stands in the way when no reader is within reach. A reader on
    /// Wi-Fi with Cobalt open will do as well as one on the cable, so the
    /// sentence never asks for the cable alone.
    public static let noReader = "Open Cobalt on your Kobo over Wi-Fi or connect it by USB to install apps."

    /// Why an app cannot be installed from here as things stand, or nothing
    /// when it can. One sentence, and always a reason.
    public static func obstacle(to entry: StoreEntry, target: AppsTarget?, hasCatalog: Bool) -> String {
        guard let target else { return noReader }
        guard target.hasCobalt else { return "Install Cobalt on your Kobo first." }
        if entry.isInstalled && !entry.updateAvailable { return "" }
        if !entry.runsOnThisReader {
            let wanted = entry.minimumCobaltVersion ?? ""
            return entry.isInstalled ? "Version \(entry.version) needs Cobalt \(wanted) or newer." : "Needs Cobalt \(wanted) or newer."
        }
        if entry.fits == false {
            let free = target.freeBytes.map { "; the reader has \(Advice.fileSize($0)) free" } ?? ""
            return "Needs \(Advice.fileSize(entry.bytes))\(free)."
        }
        if !entry.offered, !entry.isInstalled {
            return hasCatalog ? "This app isn’t available for your Kobo." : ""
        }
        return ""
    }
}
