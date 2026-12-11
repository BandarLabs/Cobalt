import AppKit
import CobaltKit
import SwiftUI

/// The Apps place: a small store. Every app there is, in the groups the
/// project's website lists them in, each a cell to read across and a page
/// behind it. What can be updated comes first and what is on the reader
/// next. It can be read with no reader at all; installing needs one, on the
/// cable or on Wi-Fi with Cobalt open.
struct AppsPlace: View {
    @EnvironmentObject private var store: Companion
    @EnvironmentObject private var desk: Desk

    /// The page that is open, as the stack of pages the system keeps. There
    /// is never more than one, and the record is what says which.
    private var path: Binding<[String]> {
        Binding(
            get: { store.store.open.map { [$0] } ?? [] },
            set: { pages in
                if let last = pages.last { store.open(app: last) } else { store.closeApp() }
            }
        )
    }

    var body: some View {
        NavigationStack(path: path) {
            Browse()
                .navigationDestination(for: String.self) { id in
                    AppPage(id: id)
                }
                // The field belongs to the list. On a page it would filter
                // a list that is not on screen.
                .searchable(
                    text: Binding(get: { store.apps.query }, set: { store.search($0) }),
                    placement: .toolbar,
                    prompt: "Search"
                )
        }
        .task {
            if store.store.store == nil { await store.loadStore() } else { store.forgetFailedShots() }
            // With nothing plugged in, a saved reader on Wi-Fi is the one
            // apps are installed on, so it is looked for. The look is the
            // Reader place's own and is made at most once a minute.
            if store.chosen == .none { await store.lookForSavedReaders() }
        }
        // What the reader holds and what its catalog offers are read when
        // there is a reader with Cobalt on it, and again when either
        // changes under the place.
        .task(id: store.apps.key) {
            if store.appsTarget != nil, store.apps.installed == nil, store.apps.problem == nil { await store.loadApps() }
        }
        .toolbar {
            ToolbarItem(placement: .principal) {
                // The scope is the list's. A page is one app whatever the
                // list would show, so the control leaves with the list.
                if store.store.open == nil {
                    Picker("Show", selection: $desk.scope) {
                        ForEach(StoreScope.allCases) { scope in
                            Text(scope.title).tag(scope)
                        }
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                    .help("Show every app, the apps on the reader, or the apps that can be updated")
                }
            }
            ToolbarItem(placement: .primaryAction) {
                Button {
                    Task {
                        store.forgetFailedShots()
                        await store.loadStore()
                        await store.loadApps()
                    }
                } label: {
                    Label("Check Again", systemImage: "arrow.clockwise")
                }
                .help("Read the reader’s apps and fetch the catalog again")
                .disabled(store.apps.loading || store.apps.job?.running == true)
            }
        }
        // Drawn to a file, the window has nothing to hang a sheet on, and
        // the render draws the sheet by itself.
        .sheet(isPresented: Binding(get: { store.connecting != nil && !desk.rendering }, set: { if !$0 { store.closeConnect() } })) {
            ConnectSheet()
                .environmentObject(store)
        }
    }
}

extension Companion {
    /// The app a page is open on, found even when what is typed in the
    /// search field would no longer list it: the page stays put.
    func storefront(unfiltered id: String) -> StoreEntry? {
        Storefront.arrange(store: store.store, installed: apps.installed, catalog: apps.catalog, query: "").entry(id)
    }

    /// Whether anything is being read from or written to the reader's apps,
    /// which is when nothing more can be started.
    var appsBusy: Bool {
        apps.job?.running == true || apps.loading || apps.removing != nil
    }

    /// The apps the install that is running was asked for.
    var appsInFlight: [String] {
        guard let job = apps.job, job.running, case .apps(_, let ids) = job.again else { return [] }
        return ids
    }
}

/// What is true of the reader's apps as a whole, above the store: work in
/// hand, what went wrong, and what to do before unplugging.
struct StoreNotes: View {
    @EnvironmentObject private var store: Companion

    private var any: Bool {
        store.apps.job != nil || !store.apps.said.isEmpty || store.apps.refusal != nil || store.apps.problem != nil
            || (store.store.problem != nil && store.store.store == nil) || store.appsReader?.writable == false || ejectDue
    }

    private var ejectDue: Bool {
        store.appsReader != nil && store.apps.changed && store.apps.job?.running != true
    }

    var body: some View {
        if any {
            Sections {
                Section {
                    if let job = store.apps.job {
                        AppsJob(job: job)
                    }
                    if store.apps.job == nil, !store.apps.said.isEmpty {
                        Notice(store.apps.said, kind: .done)
                    }
                    if let refusal = store.apps.refusal {
                        Notice(refusal.sentence, kind: .caution) {
                            Button("Dismiss") { store.dismissAppsNote() }
                        }
                    }
                    if let problem = store.apps.problem {
                        Notice(problem.sentence, kind: .caution) {
                            Button("Try Again") { Task { await store.loadApps() } }
                        }
                    }
                    if let problem = store.store.problem, store.store.store == nil {
                        Notice(problem.sentence, kind: .caution) {
                            Button("Try Again") { Task { await store.loadStore() } }
                        }
                    }
                    if store.appsReader?.writable == false {
                        Notice(Storage.readOnly, kind: .caution)
                    }
                    if ejectDue, let reader = store.appsReader {
                        Notice("Eject the reader before you unplug it.") {
                            if store.computer?.ejects == true {
                                Button("Eject Now") { Task { await store.eject(volume: reader.volume, from: .apps) } }
                                    .disabled(store.reader.ejecting)
                            }
                        }
                    }
                }
            }
        }
    }
}

/// An app install as the store shows it above itself: going, finished, or
/// finished with something left undone.
private struct AppsJob: View {
    @EnvironmentObject private var store: Companion
    var job: FollowedJob

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline) {
                Text(job.running ? job.title : job.ok == true ? "Finished." : "Not everything was installed.")
                    .font(.headline)
                Spacer(minLength: 8)
                if !job.running {
                    Button("Dismiss") { store.dismissAppsJob() }
                        .controlSize(.small)
                }
            }
            if job.running {
                ProgressView()
                    .progressViewStyle(.linear)
                    .accessibilityLabel(job.title)
                if store.state != nil, !(store.state?.readers.contains { $0.volume == job.volume } ?? true) {
                    Text("The reader was disconnected while this was running. Wait for it to stop; it says how far it got.")
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            SaidView(blocks: Said.reflow(job.text))
        }
    }
}

/// The store as a list: sections of cells, as many across as the pane has
/// room for.
private struct Browse: View {
    @EnvironmentObject private var store: Companion
    @EnvironmentObject private var desk: Desk

    var body: some View {
        let front = store.storefront
        let sections = front.sections(in: desk.scope)
        let query = store.apps.query.trimmingCharacters(in: .whitespacesAndNewlines)
        GeometryReader { pane in
            let columns = StoreWords.columns(across: pane.size.width - Metrics.margin * 2)
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    StoreNotes()
                    status
                    if storeLoading, front.isEmpty {
                        EmptyView()
                    } else if sections.isEmpty {
                        nothing(query: query)
                            .frame(maxWidth: .infinity)
                            .padding(.top, max(40, pane.size.height * 0.26))
                    } else {
                        ForEach(sections) { section in
                            Heading(section.title, font: .title3.weight(.semibold)) {
                                if section.id == "updates", query.isEmpty {
                                    Button("Update All") { Task { await store.installApps(front.updates) } }
                                        .buttonStyle(.link)
                                        .disabled(store.appsBusy || store.appsReader?.writable == false)
                                        .accessibilityLabel("Update all \(front.updates.count) apps")
                                }
                            }
                            .padding(.top, 20)
                            .padding(.bottom, 2)
                            CellGrid(entries: section.entries, columns: columns)
                        }
                    }
                }
                .padding(.horizontal, Metrics.margin)
                .padding(.bottom, 20)
                .frame(maxWidth: 1280, alignment: .leading)
                .frame(maxWidth: .infinity)
            }
        }
    }

    private var storeLoading: Bool {
        store.store.store == nil && store.store.problem == nil
    }

    /// The one line that says why there is nothing to press, and what is
    /// being read while it is being read. Said above the store and not
    /// under it, where it would be a screen's length out of sight.
    @ViewBuilder
    private var status: some View {
        VStack(alignment: .leading, spacing: 6) {
            if store.state != nil, store.appsTarget == nil {
                Label(without, systemImage: "info.circle")
                    .foregroundStyle(.secondary)
            }
            if store.appsTarget != nil, store.apps.loading {
                busy(store.apps.installed == nil ? "Reading the apps on the reader." : "Fetching the signed app catalog.")
            }
            if storeLoading {
                busy("Reading the store.")
            }
        }
        .padding(.top, 14)
    }

    private func busy(_ text: String) -> some View {
        HStack(spacing: 8) {
            ProgressView().controlSize(.small)
            Text(text).foregroundStyle(.secondary)
        }
    }

    private var without: String {
        switch store.chosen {
        case .none: return StoreWords.noReader
        case .several: return "Installing needs one reader chosen, in Reader."
        case .one: return "Installing needs Cobalt on the reader."
        }
    }

    private func nothing(query: String) -> some View {
        Masthead(StoreWords.nothing(in: desk.scope, query: query, chosen: store.chosen, hasCatalog: store.apps.catalog != nil, onWifi: store.wifiAppsReader != nil)) {
            EmptySymbol(query.isEmpty ? "square.grid.2x2" : "magnifyingglass")
        }
    }
}

/// A section's cells in rows, every row split the same way, so the cells of
/// one section stand under the cells of the one above.
private struct CellGrid: View {
    var entries: [StoreEntry]
    var columns: Int

    var body: some View {
        let rows = stride(from: 0, to: entries.count, by: columns).map { Array(entries[$0..<min($0 + columns, entries.count)]) }
        VStack(spacing: 0) {
            ForEach(Array(rows.enumerated()), id: \.offset) { index, row in
                HStack(alignment: .top, spacing: 24) {
                    ForEach(row) { entry in
                        // The last row is closed by the space under it and
                        // not by a line.
                        AppCell(entry: entry, ruled: index < rows.count - 1)
                    }
                    // A row that is not full keeps the widths of one that is.
                    ForEach(0..<(columns - row.count), id: \.self) { _ in
                        Color.clear.frame(maxWidth: .infinity).frame(height: 1)
                    }
                }
            }
        }
    }
}

/// One app in the store: its first screen where an icon would be, its name,
/// what it is for, and the one thing that can be done with it from here.
/// Pressing anywhere else on it opens its page.
private struct AppCell: View {
    @EnvironmentObject private var store: Companion
    var entry: StoreEntry
    var ruled: Bool

    private static let thumb: CGFloat = 44

    var body: some View {
        let offer = StoreWords.offer(for: entry, target: store.storeTarget, hasCatalog: store.apps.catalog != nil)
        HStack(alignment: .center, spacing: 10) {
            Button {
                store.open(app: entry.id)
            } label: {
                HStack(alignment: .center, spacing: 12) {
                    Picture(shot: entry.shots.first, title: entry.title, width: Self.thumb)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(entry.title)
                            .font(.headline)
                            .lineLimit(1)
                        if !entry.summary.isEmpty {
                            Text(entry.summary)
                                .font(.callout)
                                .foregroundStyle(.secondary)
                                .lineLimit(2)
                                .multilineTextAlignment(.leading)
                        }
                    }
                    Spacer(minLength: 0)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel([entry.title, entry.summary, spoken(offer)].filter { !$0.isEmpty }.joined(separator: ". "))
            .accessibilityHint("Opens the app’s page")
            action(offer)
        }
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .overlay(alignment: .bottom) {
            if ruled {
                Divider().padding(.leading, Self.thumb + 12)
            }
        }
        .contextMenu {
            Button("Show Details") { store.open(app: entry.id) }
            switch offer {
            case .get:
                Button("Get") { install() }.disabled(store.appsBusy || locked)
            case .update:
                Button("Update") { install() }.disabled(store.appsBusy || locked)
            case .installed, .none:
                EmptyView()
            }
            if entry.isInstalled, store.appsTarget != nil {
                Divider()
                Button("Remove…", role: .destructive) { Questions.askToRemove(id: entry.id, title: entry.title, store: store) }
                    .disabled(store.appsBusy || locked)
            }
        }
    }

    private var locked: Bool { store.appsReader?.writable == false }

    private func install() {
        Task { await store.installApps([entry.id]) }
    }

    @ViewBuilder
    private func action(_ offer: StoreWords.Offer) -> some View {
        if store.appsInFlight.contains(entry.id) || store.apps.removing == entry.id {
            ProgressView()
                .controlSize(.small)
                .frame(minWidth: 44)
                .accessibilityLabel(store.apps.removing == entry.id ? "Removing \(entry.title)" : "Installing \(entry.title)")
        } else {
            switch offer {
            case .get:
                Button("Get") { install() }
                    .buttonStyle(.bordered)
                    .pill()
                    .controlSize(.small)
                    .disabled(store.appsBusy || locked)
                    .accessibilityLabel("Get \(entry.title)")
            case .update:
                Button("Update") { install() }
                    .buttonStyle(.bordered)
                    .pill()
                    .controlSize(.small)
                    .disabled(store.appsBusy || locked)
                    .accessibilityLabel("Update \(entry.title) to \(entry.version)")
            case .installed:
                Text("Installed")
                    .font(.callout)
                    .foregroundStyle(.tertiary)
            case .none:
                // An app with no button beside neighbours that have one
                // says why, where the button would be.
                let note = StoreWords.cellNote(for: entry, target: store.storeTarget, hasCatalog: store.apps.catalog != nil)
                if !note.isEmpty {
                    Text(note)
                        .font(.callout)
                        .foregroundStyle(.tertiary)
                        .multilineTextAlignment(.trailing)
                        .lineLimit(2)
                        .frame(maxWidth: 76, alignment: .trailing)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
    }

    private func spoken(_ offer: StoreWords.Offer) -> String {
        switch offer {
        case .installed: return "Installed"
        case .update: return "Update available"
        case .get: return ""
        case .none: return StoreWords.cellNote(for: entry, target: store.storeTarget, hasCatalog: store.apps.catalog != nil)
        }
    }
}
