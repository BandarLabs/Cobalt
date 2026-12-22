import AppKit
import CobaltKit
import SwiftUI
import UniformTypeIdentifiers

/// Everything in the window: the three places down the side and the one
/// that is open beside them.
struct RootView: View {
    @AppStorage(InterfaceLanguage.key) private var interfaceLanguage = "en"
    @EnvironmentObject private var store: Companion
    @EnvironmentObject private var desk: Desk

    var body: some View {
        NavigationSplitView {
            Sidebar(selection: Binding(
                get: { store.panel.map(SidebarItem.panel) ?? .place(store.place) },
                set: { item in
                    switch item {
                    case .place(let place)?:
                        store.panel = nil
                        store.place = place
                    case .panel(let app)?:
                        store.panel = app
                    case nil:
                        break
                    }
                }
            ))
                .navigationSplitViewColumnWidth(min: 180, ideal: 200, max: 280)
        } detail: {
            if let app = store.shownPanel {
                AppPanel(app: app)
                    .id(ToolTarget(app: app, reader: store.panelReader ?? ""))
                    .environmentObject(desk.tools)
                    .navigationSubtitle(store.panelReader ?? "")
            } else {
                detail
                    .navigationTitle(store.place == .reader ? store.chosen.reader?.model ?? Place.reader.title.cobaltText : store.place.title.cobaltText)
                    .navigationSubtitle(subtitle)
            }
        }
        .environment(\.locale, Locale(identifier: interfaceLanguage))
        .sheet(isPresented: $desk.showCommands) {
            CommandReference().environmentObject(store).environmentObject(desk)
        }
        .onChange(of: store.state?.readers) { readers in
            guard let readers, var arrival = desk.arrival else { return }
            if arrival.arrived(readers) {
                desk.arrival = nil
                // An existing selection must never silently become the install target.
                store.chooseAnother()
            } else {
                desk.arrival = arrival
            }
        }
        // Discovery belongs to the window. Switching tabs while scanning
        // must not cancel a request the next tab also depends on.
        .task(id: canDiscover ? store.saved.map(\.name) : []) {
            if canDiscover { await store.lookForSavedReaders() }
        }
        .onChange(of: store.place) { _ in
            if canDiscover { Task { await store.lookForSavedReaders() } }
        }
        // The whole window takes a dropped file or link, wherever in it the
        // owner lets go, because nobody aims at a box when the window is
        // the obvious target.
        .onDrop(of: [.fileURL, .url], isTargeted: $desk.dropping) { providers in
            Drops.take(providers, into: store)
        }
        .overlay {
            if desk.dropping {
                DropOverlay(reader: store.send.info?.readers.count == 1 ? store.send.info?.readers.first?.name : nil, model: store.chosen.reader?.model ?? "")
                    .allowsHitTesting(false)
            }
        }
    }

    private var canDiscover: Bool {
        store.canDiscoverSavedReaders
    }

    private var subtitle: String {
        Chrome.subtitle(for: store.place, connected: store.link == .connected, state: store.state, chosen: store.chosen, send: store.send.info, now: store.clock,
                        wifiReader: store.wifiAppsReader,
                        route: store.wifiAppsReader.flatMap { store.reader.onWifi[$0]?.route } ?? .wifi,
                        scanning: store.reader.onWifi.values.contains(.looking), language: InterfaceLanguage.presentation)
    }

    @ViewBuilder
    private var detail: some View {
        switch store.link {
        case .starting:
            EmptyState("Starting Cobalt…") {
                ProgressView()
            }
        case .lost(let lost):
            EmptyState(lost.headline(in: InterfaceLanguage.presentation), message: lost.detail) {
                EmptySymbol("exclamationmark.triangle")
            } actions: {
                Button("Start Again".cobaltText) { Task { await store.start() } }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
            }
        case .connected:
            if let trouble = store.versionTrouble, trouble.blocks {
                EmptyState(trouble.headline, message: trouble.detail(in: InterfaceLanguage.presentation)) {
                    EmptySymbol("exclamationmark.triangle")
                }
            } else {
                // Set into the top of the place rather than stacked above
                // it, so the place still reaches up under the toolbar the
                // way every other pane does and scrolls beneath the banner.
                place.safeAreaInset(edge: .top, spacing: 0) {
                    if let trouble = store.versionTrouble {
                        Banner(symbol: "exclamationmark.triangle.fill", caution: true, text: trouble.detail(in: InterfaceLanguage.presentation)) {}
                    } else if let newer = store.newerInstalled, !updateIsSayingSo {
                        // An update has finished under this window, here or
                        // in a terminal. It is said in every place because
                        // it is true in every place, and left out only
                        // where the finished update is on screen saying it.
                        Banner(symbol: "arrow.down.circle.fill", caution: false, text: InterfaceLanguage.format("Reopen Cobalt to use version {0}.", "\(newer.installed)")) {
                            if newer.app != nil {
                                Button(InterfaceLanguage.format("Open Cobalt {0}", "\(newer.installed)")) { Relaunch.open(newer) }
                                    .fixedSize()
                            }
                        }
                    }
                }
            }
        }
    }

    /// Whether the Reader place is showing an update that has finished
    /// well, with its own button to open what it installed.
    private var updateIsSayingSo: Bool {
        guard store.place == .reader, store.errand.open == .update, let job = store.errand.job else { return false }
        return !job.running && job.ok == true
    }

    @ViewBuilder
    private var place: some View {
        switch store.place {
        case .reader:
            ReaderPlace()
        case .apps:
            AppsPlace()
        case .send:
            SendPlace()
        }
    }
}

/// What the window becomes while something is held over it: the reader, and
/// where the thing will go, inside a dashed edge in the accent colour.
///
/// The whole window is the target, so the whole window says so. A coloured
/// line round the edge alone was easy to miss beside the sidebar, and said
/// nothing about what letting go would do.
struct DropOverlay: View {
    /// The one saved reader, when there is exactly one to name.
    var reader: String?
    var model: String

    /// How much of the window still shows through, and how far in from the
    /// edge the line is. The drawing of states to files needs the same two.
    nonisolated static let wash = 0.96
    nonisolated static let inset: CGFloat = 12

    var body: some View {
        ZStack {
            // The wash goes up behind the toolbar. The line stays under
            // it, where it does not run through the window's title.
            Color(nsColor: .windowBackgroundColor).opacity(Self.wash)
                .ignoresSafeArea()
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .strokeBorder(Color.accentColor, style: StrokeStyle(lineWidth: 2, dash: [8, 6]))
                .padding(Self.inset)
            VStack(spacing: 14) {
                ReaderDrawing(model: model, screen: .page, cabled: false, scale: 1.25)
                Text(words)
                    .font(.title2.weight(.semibold))
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(40)
        }
        .accessibilityHidden(true)
    }

    /// A reader the owner named is called by that name. One saved under the
    /// name every first reader gets is spoken of as the reader.
    private var words: String {
        guard let reader, reader.lowercased() != "kobo" else { return "Drop to send to your Kobo" }
        return InterfaceLanguage.format("Drop to send to “{0}”", "\(reader)")
    }
}

/// Something that is true of every place, said across the top of whichever
/// one is open: the app and the kobo command being of different releases,
/// or a newer release having been installed under the window.
private struct Banner<Action: View>: View {
    var symbol: String
    var caution: Bool
    var text: String
    @ViewBuilder var action: Action

    var body: some View {
        // The sentence is left to wrap as the width allows and is not
        // pinned to its ideal height. Outside a scroll view, a pinned
        // paragraph reports the height it would have at no width at all,
        // and the split view above it stops laying anything out.
        VStack(spacing: 0) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Image(systemName: symbol)
                    .symbolRenderingMode(.monochrome)
                    .foregroundStyle(caution ? Color.orange : Color.secondary)
                    .accessibilityHidden(true)
                Text(text.cobaltText)
                    .font(.callout)
                Spacer(minLength: 8)
                action
                    .controlSize(.small)
            }
            .padding(.horizontal, Metrics.margin)
            .padding(.vertical, 8)
            Divider()
        }
        .background(.bar)
        .accessibilityElement(children: .contain)
    }
}

/// The places, down the side.
///
/// The reader's place is called by the reader's name while one is plugged
/// in, which is also how the sidebar says that one is. The numbers are what
/// is waiting on the owner in a place: apps that can be updated, and things
/// that have not gone to the reader yet.
enum SidebarItem: Hashable {
    case place(Place)
    case panel(PanelApp)
}

struct Sidebar: View {
    @EnvironmentObject private var store: Companion
    var selection: Binding<SidebarItem?>

    var body: some View {
        List(selection: selection) {
            ForEach(Place.allCases) { place in
                Label {
                    if place == .reader {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(store.chosen.reader?.model ?? Place.reader.title.cobaltText)
                            if let status = readerStatus {
                                Text(status.cobaltText).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            }
                        }
                        .padding(.vertical, 3)
                    } else {
                        Text(place.title.cobaltText)
                    }
                } icon: {
                    Image(systemName: symbol(for: place))
                }
                .badge(badge(for: place))
                .tag(SidebarItem.place(place))
            }
            ForEach(store.toolGroups) { group in
                Section(group.id.cobaltText) {
                    ForEach(group.tools) { app in
                        Label {
                            Text(app.title.cobaltText)
                        } icon: {
                            Image(systemName: app.symbol)
                                .foregroundStyle(.secondary)
                        }
                        .tag(SidebarItem.panel(app))
                    }
                }
            }
        }
        .listStyle(.sidebar)
        .task(id: "\(store.link == .connected) \(store.panelReader ?? "")") {
            guard store.link == .connected else { return }
            await store.loadSend()
            await store.loadPanelApps()
        }
        .onChange(of: store.wifiAppsReader) { connected in
            guard let connected, connected == store.panelReader, !store.panels.installed.problem.isEmpty else { return }
            Task { await store.loadPanelApps() }
        }
        // A reader asleep when the window opened could not say which apps
        // it has. Coming back to the window is when the owner has likely
        // woken it, so the question is asked again while the answer is
        // still not known.
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            guard store.link == .connected, store.panels.installed.value == nil else { return }
            Task { await store.loadPanelApps() }
        }
    }

    private var readerStatus: String? {
        guard store.link == .connected else { return nil }
        if store.chosen.reader != nil { return "Connected via USB" }
        guard store.chosen == .none, Advice.absence(store.state) == .none else { return nil }
        if let name = store.wifiAppsReader {
            return "\(name) · \((store.reader.onWifi[name]?.route ?? .wifi).name)"
        }
        if store.reader.onWifi.values.contains(.looking) { return "Searching…" }
        if let name = store.panelReader, store.reader.onWifi[name] == .missing {
            return InterfaceLanguage.format("{0} · Offline", "\(name)")
        }
        return nil
    }

    private func symbol(for place: Place) -> String {
        switch place {
        case .reader: return "ipad.gen1"
        case .apps: return "square.grid.2x2"
        case .send: return "paperplane"
        }
    }

    private func badge(for place: Place) -> Int {
        switch place {
        case .apps: return store.shelf.updates.count
        case .send: return store.send.info?.waiting.count ?? 0
        case .reader: return 0
        }
    }
}

/// Sorting what was dropped on the window or the Dock icon into the two
/// things the reader can be sent.
@MainActor
enum Drops {
    static func take(_ providers: [NSItemProvider], into store: Companion) -> Bool {
        guard let provider = providers.first else { return false }
        let type = provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) ? UTType.fileURL : UTType.url
        guard provider.hasItemConformingToTypeIdentifier(type.identifier) else { return false }
        _ = provider.loadObject(ofClass: URL.self) { url, _ in
            guard let url else { return }
            Task { @MainActor in take(url, into: store) }
        }
        return true
    }

    static func take(_ url: URL, into store: Companion) {
        guard store.link == .connected else { return }
        store.place = .send
        Task {
            if url.isFileURL {
                await store.offer(file: url)
            } else {
                await store.send(address: url.absoluteString)
            }
        }
    }
}

@MainActor
enum MainWindow {
    /// Wide enough to keep reader controls visible with the sidebar open.
    static let smallest = NSSize(width: 820, height: 520)
    /// Room for two app previews across or a centered form.
    static let usual = NSSize(width: 1100, height: 760)

    /// Builds the window. The app shows the one it gets; the render mode
    /// draws the one it gets to a file. They are the same window.
    static func make(store: Companion, desk: Desk) -> NSWindow {
        let window = NSWindow(
            contentRect: NSRect(origin: .zero, size: usual),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        window.title = "Cobalt"
        window.toolbarStyle = .unified
        window.tabbingMode = .disallowed
        window.isReleasedWhenClosed = false
        let root = RootView()
            .environmentObject(store)
            .environmentObject(desk)
        let host = NSHostingController(
            rootView: desk.rendering ? AnyView(root.environment(\.controlActiveState, .key)) : AnyView(root)
        )
        // The window's size is the owner's. Left to itself the hosting
        // controller resizes the window to whatever the content would
        // ideally like, which for a long sentence is one very long line.
        host.sizingOptions = []
        window.contentViewController = host
        window.minSize = smallest
        window.setContentSize(usual)
        return window
    }
}
