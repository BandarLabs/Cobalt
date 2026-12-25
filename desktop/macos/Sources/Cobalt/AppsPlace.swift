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
                    prompt: "Search apps"
                )
        }
        .task {
            if store.store.store == nil { await store.loadStore() } else { store.forgetFailedShots() }
        }
        // What the reader holds and what its catalog offers are read when
        // there is a reader with Cobalt on it, and again when either
        // changes under the place.
        .task(id: store.apps.key) {
            if store.appsTarget != nil, store.apps.catalog == nil, store.apps.problem == nil {
                await store.loadApps()
            }
        }
        .toolbar {
            ToolbarItem(placement: .principal) {
                // The scope is the list's. A page is one app whatever the
                // list would show, so the control leaves with the list.
                if store.store.open == nil {
                    Picker("Show".cobaltText, selection: $desk.scope) {
                        ForEach(StoreScope.allCases) { scope in
                            Text(scope.title.cobaltText).tag(scope)
                        }
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                    .help("Filter by installed apps or available updates".cobaltText)
                }
            }
            ToolbarItem(placement: .primaryAction) {
                Button {
                    Task {
                        store.forgetFailedShots()
                        await store.reloadStoreAndReader()
                    }
                } label: {
                    Label("Check Again".cobaltText, systemImage: "arrow.clockwise")
                }
                .help("Refresh installed apps and the catalog".cobaltText)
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
    func reloadStoreAndReader() async {
        await loadStore()
        if chosen == .none, wifiAppsReader == nil {
            await lookForSavedReaders(again: true)
        }
        await loadApps()
    }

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
                            Button("Dismiss".cobaltText) { store.dismissAppsNote() }
                        }
                    }
                    if let problem = store.apps.problem {
                        Notice(store.apps.installed == nil ? "Couldn’t load your Kobo’s apps." : "Couldn’t check for app updates.",
                               detail: problem.sentence, kind: .caution) {
                            Button("Try Again".cobaltText) { Task { await store.loadApps() } }
                        }
                    }
                    if let problem = store.store.problem, store.store.store == nil {
                        Notice(problem.sentence, kind: .caution) {
                            Button("Try Again".cobaltText) { Task { await store.loadStore() } }
                        }
                    }
                    if store.appsReader?.writable == false {
                        Notice(Storage.readOnly, kind: .caution)
                    }
                    if ejectDue, let reader = store.appsReader {
                        Notice("Eject your Kobo before unplugging it.".cobaltText) {
                            if store.computer?.ejects == true {
                                Button("Eject Now".cobaltText) { Task { await store.eject(volume: reader.volume, from: .apps) } }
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
                Text(job.running ? job.title : job.ok == true ? "Finished.".cobaltText : "Some apps couldn’t be installed.".cobaltText)
                    .font(.headline)
                Spacer(minLength: 8)
                if !job.running {
                    Button("Dismiss".cobaltText) { store.dismissAppsJob() }
                        .controlSize(.small)
                }
            }
            if job.running {
                ProgressView()
                    .progressViewStyle(.linear)
                    .accessibilityLabel(job.title)
                if job.readerPulled(in: store.state) {
                    Text("Your Kobo disconnected. Wait for the current step to stop before reconnecting.".cobaltText)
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

    @State private var category: String?

    var body: some View {
        let front = Storefront.arrange(
            store: store.store.store, installed: store.apps.installed, catalog: store.apps.catalog,
            query: store.apps.query, locale: InterfaceLanguage.locale, display: { $0.storeText }
        )
        let available = front.sections(in: desk.scope)
        let selected = available.first { $0.id == category }
        let sections = selected.map { [$0] } ?? available
        let query = store.apps.query.trimmingCharacters(in: .whitespacesAndNewlines)
        GeometryReader { pane in
            let columns = StoreWords.columns(across: pane.size.width - Metrics.margin * 2)
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    StoreNotes()
                    status
                    if desk.scope == .all, available.count > 1 {
                        HStack {
                            Menu {
                                Button("All Categories".cobaltText) { category = nil }
                                Divider()
                                ForEach(available) { section in
                                    Button(section.title.cobaltText) { category = section.id }
                                }
                            } label: {
                                Label((selected?.title ?? "All Categories").cobaltText, systemImage: "line.3.horizontal.decrease.circle")
                            }
                            .fixedSize()
                            Spacer()
                            let count = sections.reduce(0) { $0 + $1.entries.count }
                            Text(count == 1 ? "1 app".cobaltText : InterfaceLanguage.format("{0} apps", "\(count)"))
                                .foregroundStyle(.secondary)
                        }
                        .padding(.top, 18)
                    }
                    if sections.isEmpty && (storeLoading || store.apps.loading || store.apps.problem != nil || (store.store.problem != nil && store.store.store == nil)) {
                        EmptyView()
                    } else if sections.isEmpty {
                        nothing(query: query)
                            .frame(maxWidth: .infinity)
                            .padding(.top, max(40, pane.size.height * 0.26))
                    } else {
                        ForEach(sections) { section in
                            Heading(section.title, font: .title2.bold()) {
                                if section.id == "updates", query.isEmpty {
                                    Button("Update All".cobaltText) { Task { await store.installApps(front.updates) } }
                                        .buttonStyle(.link)
                                        .disabled(store.appsBusy || store.appsReader?.writable == false)
                                        .accessibilityLabel(InterfaceLanguage.format("Update all {0} apps", "\(front.updates.count)"))
                                }
                            }
                            .padding(.top, 20)
                            .padding(.bottom, 10)
                            CellGrid(entries: section.entries, columns: columns)
                        }
                    }
                }
                .padding(.horizontal, Metrics.margin)
                .padding(.bottom, 20)
                .frame(maxWidth: 1360, alignment: .leading)
                .frame(maxWidth: .infinity)
            }
        }
        .onChange(of: desk.scope) { _ in category = nil }
        .onChange(of: query) { _ in category = nil }
    }

    private var storeLoading: Bool {
        store.store.store == nil && store.store.problem == nil
    }

    /// The one line that says why there is nothing to press, and what is
    /// being read while it is being read. Said above the store and not
    /// under it, where it would be a screen's length out of sight.
    @ViewBuilder
    private var status: some View {
        if store.state != nil, store.appsTarget == nil {
            HStack(spacing: 12) {
                if store.reader.onWifi.values.contains(.looking) {
                    busy("Looking for your Kobo… You can browse while you wait.")
                } else {
                    Label(without, systemImage: "info.circle")
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 8)
                    if store.chosen == .none, !store.saved.isEmpty {
                        ScanButton()
                    } else {
                        Button("Go to Reader".cobaltText) { store.place = .reader }
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(12)
            .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10))
            .padding(.top, 16)
        }
        if store.appsTarget == nil, !store.reader.scanError.isEmpty {
            Notice(store.reader.scanError, kind: .caution).padding(.top, 10)
        }
        if store.appsTarget != nil, store.apps.loading {
            busy(store.apps.installed == nil ? "Reading installed apps…" : "Checking for updates…")
                .padding(.top, 14)
        }
        if storeLoading { busy("Loading apps…").padding(.top, 14) }
    }

    private func busy(_ text: String) -> some View {
        HStack(spacing: 8) {
            ProgressView().controlSize(.small)
            Text(text.cobaltText).foregroundStyle(.secondary)
        }
    }

    private var without: String {
        switch store.chosen {
        case .none: return "To install apps, open Cobalt on your Kobo over Wi-Fi or connect via USB."
        case .several: return "Choose a connected reader to install apps."
        case .one: return "Install Cobalt on this reader to add apps."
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
        let tracks = Array(repeating: GridItem(.flexible(), spacing: 20, alignment: .top), count: columns)
        LazyVGrid(columns: tracks, spacing: 1) {
            ForEach(entries) { entry in
                AppCell(entry: entry)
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
    @State private var hovering = false

    private static let thumb: CGFloat = 60

    var body: some View {
        let offer = StoreWords.offer(for: entry, target: store.storeTarget, hasCatalog: store.apps.catalog != nil)
        HStack(alignment: .center, spacing: 10) {
            Button {
                store.open(app: entry.id)
            } label: {
                HStack(alignment: .center, spacing: 12) {
                    Picture(shot: entry.shots.first, title: entry.title.storeText, width: Self.thumb)
                    VStack(alignment: .leading, spacing: 5) {
                        Text(entry.title.storeText)
                            .font(.headline)
                            .fixedSize(horizontal: false, vertical: true)
                        if !entry.summary.isEmpty {
                            Text(entry.summary.storeText)
                                .font(.callout)
                                .foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                                .multilineTextAlignment(.leading)
                        }
                    }
                    Spacer(minLength: 0)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel([entry.title.storeText, entry.summary.storeText, spoken(offer).cobaltText].filter { !$0.isEmpty }.joined(separator: ". "))
            .accessibilityHint("Opens the app’s page")
            action(offer)
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(hovering ? 0.055 : 0), in: RoundedRectangle(cornerRadius: 8))
        .overlay(alignment: .bottom) { Divider().padding(.leading, Self.thumb + 24) }
        .onHover { hovering = $0 }
        .contextMenu {
            Button("Show Details".cobaltText) { store.open(app: entry.id) }
            switch offer {
            case .get:
                Button("Install".cobaltText) { install() }.disabled(store.appsBusy || locked)
            case .update:
                Button("Update".cobaltText) { install() }.disabled(store.appsBusy || locked)
            case .installed, .none:
                EmptyView()
            }
            if entry.isInstalled, store.appsTarget != nil {
                Divider()
                Button("Remove…".cobaltText, role: .destructive) { Questions.askToRemove(id: entry.id, title: entry.title.storeText, store: store) }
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
                .accessibilityLabel(store.apps.removing == entry.id ? InterfaceLanguage.format("Removing {0}", "\(entry.title.storeText)") : InterfaceLanguage.format("Installing {0}", "\(entry.title.storeText)"))
        } else {
            switch offer {
            case .get:
                Button("Install".cobaltText) { install() }
                    .buttonStyle(.bordered)
                    .pill()
                    .controlSize(.small)
                    .disabled(store.appsBusy || locked)
                    .accessibilityLabel(InterfaceLanguage.format("Install {0}", "\(entry.title.storeText)"))
            case .update:
                Button("Update".cobaltText) { install() }
                    .buttonStyle(.bordered)
                    .pill()
                    .controlSize(.small)
                    .disabled(store.appsBusy || locked)
                    .accessibilityLabel(InterfaceLanguage.format("Update {0} to {1}", "\(entry.title.storeText)", "\(entry.version)"))
            case .installed:
                Image(systemName: "checkmark.circle.fill")
                    .foregroundStyle(.secondary)
                    .accessibilityLabel("Installed".cobaltText)
                    .help("Installed".cobaltText)
            case .none:
                // An app with no button beside neighbours that have one
                // says why, where the button would be.
                let note = StoreWords.cellNote(for: entry, target: store.storeTarget, hasCatalog: store.apps.catalog != nil)
                if !note.isEmpty {
                    Text(note.cobaltText)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.trailing)
                        .fixedSize(horizontal: false, vertical: true)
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
