import AppKit
import CobaltKit
import QuickLook
import SwiftUI

/// The page for one app: what it is and the one thing to do with it at the
/// top, its screens in a row, and under them what it does, what changed,
/// how to set it up and the facts about it.
struct AppPage: View {
    @EnvironmentObject private var store: Companion
    var id: String

    var body: some View {
        if let entry = store.storefront.entry(id) ?? store.storefront(unfiltered: id) {
            Found(entry: entry)
                .navigationTitle(entry.title.storeText)
                .untitledToolbar()
        } else {
            // The page was opened before the store had been read, which is
            // how the window comes back to an app it was left on.
            EmptyState("Reading the store.") {
                ProgressView()
            }
        }
    }
}

private struct Found: View {
    @EnvironmentObject private var store: Companion
    var entry: StoreEntry

    private var locked: Bool { store.appsReader?.writable == false }

    var body: some View {
        let offer = StoreWords.offer(for: entry, target: store.storeTarget, hasCatalog: store.apps.catalog != nil)
        let obstacle = StoreWords.obstacle(to: entry, target: store.storeTarget, hasCatalog: store.apps.catalog != nil)
        Page(width: 860) {
            StoreNotes()
            header(offer: offer, obstacle: obstacle)
                .padding(.horizontal, Metrics.margin)
                .padding(.top, 24)
            if !entry.shots.isEmpty {
                Gallery(entry: entry)
                    .padding(.top, 22)
            }
            if !hasReading {
                // Nothing to read, so the facts are not set off to the side
                // of an empty column.
                information
                    .frame(maxWidth: Metrics.reading + 2 * Metrics.margin, alignment: .leading)
            } else {
            // Wide enough, the facts stand beside the reading and not a
            // screen's length under it. Narrower, they follow it.
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .top, spacing: 12) {
                    reading
                        .frame(minWidth: 420, maxWidth: Metrics.reading, alignment: .leading)
                        .padding(.leading, Metrics.margin)
                        .padding(.top, 20)
                    Spacer(minLength: 0)
                    information
                        .frame(width: 300)
                }
                // The narrowest the two stand side by side. Left to say
                // for itself, a paragraph asks for the width of all its
                // words on one line and the two would never be found to
                // fit.
                .frame(idealWidth: 760)
                VStack(alignment: .leading, spacing: 0) {
                    reading
                        .frame(maxWidth: Metrics.reading, alignment: .leading)
                        .padding(.horizontal, Metrics.margin)
                        .padding(.top, 20)
                    information
                        .frame(maxWidth: Metrics.reading + 2 * Metrics.margin, alignment: .leading)
                }
            }
            }
        }
    }

    private var hasReading: Bool {
        (!entry.description.isEmpty && entry.description != entry.summary) || !entry.releaseNotes.isEmpty || !entry.setup.isEmpty
    }

    private func header(offer: StoreWords.Offer, obstacle: String) -> some View {
        HStack(alignment: .top, spacing: 18) {
            Picture(shot: entry.shots.first, title: entry.title.storeText, width: 88, radius: 8)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 0) {
                Text(entry.title.storeText)
                    .font(Faces.reader(26))
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityAddTraits(.isHeader)
                if !entry.summary.isEmpty {
                    Text(entry.summary.storeText)
                        .font(.title3)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                        .padding(.top, 2)
                }
                HStack(spacing: 10) {
                    switch offer {
                    case .get:
                        Button("Install".cobaltText) { install() }
                            .buttonStyle(.borderedProminent)
                            .pill()
                            .controlSize(.large)
                            .disabled(store.appsBusy || locked)
                            .accessibilityLabel(InterfaceLanguage.format("Install {0}", "\(entry.title.storeText)"))
                    case .update:
                        Button("Update".cobaltText) { install() }
                            .buttonStyle(.borderedProminent)
                            .pill()
                            .controlSize(.large)
                            .disabled(store.appsBusy || locked)
                            .accessibilityLabel(InterfaceLanguage.format("Update {0} to {1}", "\(entry.title.storeText)", "\(entry.version)"))
                    case .installed:
                        Label("Installed".cobaltText, systemImage: "checkmark.circle.fill")
                            .symbolRenderingMode(.hierarchical)
                            .foregroundStyle(.secondary)
                    case .none:
                        if store.appsTarget == nil {
                            Button(store.saved.isEmpty ? "Set Up Reader".cobaltText : "Connect Reader".cobaltText) {
                                store.place = .reader
                            }
                            .buttonStyle(.borderedProminent)
                        }
                    }
                    if entry.isInstalled, store.toolsMatchStore, let tool = PanelApp(rawValue: entry.id), store.panelApps.contains(tool) {
                        Button("Open Tool".cobaltText) { store.panel = tool }
                            .accessibilityLabel(InterfaceLanguage.format("Open {0} in Reader Tools", "\(entry.title.storeText)"))
                    }
                    if entry.isInstalled, store.appsTarget != nil {
                        Menu {
                            Button("Remove…".cobaltText, role: .destructive) { Questions.askToRemove(id: entry.id, title: entry.title.storeText, store: store) }
                                .disabled(store.appsBusy || locked)
                        } label: {
                            Image(systemName: "ellipsis.circle")
                                .imageScale(.large)
                        }
                        .menuStyle(.borderlessButton)
                        .menuIndicator(.hidden)
                        .fixedSize()
                        .help(InterfaceLanguage.format("More for {0}", "\(entry.title.storeText)"))
                        .accessibilityLabel(InterfaceLanguage.format("More for {0}", "\(entry.title.storeText)"))
                    }
                    if store.appsInFlight.contains(entry.id) || store.apps.removing == entry.id {
                        ProgressView().controlSize(.small)
                    }
                }
                .padding(.top, 12)
                if !obstacle.isEmpty {
                    Label(obstacle, systemImage: "info.circle")
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.top, 8)
                }
                Text(StoreWords.facts(entry))
                    .font(.callout)
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                    .padding(.top, 8)
            }
            Spacer(minLength: 0)
        }
    }

    private func install() {
        Task { await store.installApps([entry.id]) }
    }

    /// What the app does, what is new, and how to set it up: everything
    /// that is read and not pressed.
    @ViewBuilder
    private var reading: some View {
        VStack(alignment: .leading, spacing: 20) {
            if !entry.description.isEmpty, entry.description != entry.summary {
                VStack(alignment: .leading, spacing: 9) {
                    ForEach(Array(entry.description.storeText.components(separatedBy: "\n\n").enumerated()), id: \.offset) { _, paragraph in
                        Prose(paragraph.replacingOccurrences(of: "\n", with: " "))
                            .lineSpacing(2)
                    }
                }
            }
            if !entry.releaseNotes.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    Heading("What’s New", font: .title3.weight(.semibold)) {
                        if !entry.version.isEmpty {
                            Text(InterfaceLanguage.format("Version {0}", "\(entry.version)"))
                                .monospacedDigit()
                                .foregroundStyle(.secondary)
                        }
                    }
                    Prose(entry.releaseNotes.storeText)
                        .lineSpacing(2)
                }
            }
            if !entry.setup.isEmpty {
                VStack(alignment: .leading, spacing: 8) {
                    Heading("Setup", font: .title3.weight(.semibold))
                    ForEach(Array(entry.setup.enumerated()), id: \.offset) { index, step in
                        Marked("\(index + 1).") {
                            VStack(alignment: .leading, spacing: 5) {
                                Prose(step.text.storeText)
                                if let command = step.command, entry.account != nil,
                                   command.hasPrefix("kobo connect ") || (command.hasPrefix("kobo secret set ") && command.contains(" --app ")) {
                                    // The step that was a command to copy is
                                    // a form here, which runs that command.
                                    Button("Connect…".cobaltText) { store.openConnect(app: entry.id) }
                                        .accessibilityLabel(InterfaceLanguage.format("Connect {0} to its account", "\(entry.title.storeText)"))
                                } else if step.command == "kobo setup" {
                                    Button("Set Up Reader".cobaltText) { store.place = .reader }
                                } else if let command = step.command, entry.isInstalled, store.toolsMatchStore,
                                          let tool = PanelApp.setupTool(command), store.readerTools.contains(tool) {
                                    Button(InterfaceLanguage.format("Open {0}", "\(tool.title.cobaltText)")) { store.panel = tool }
                                } else if let command = step.command, !command.isEmpty {
                                    CodeLine(command)
                                }
                                if let link = step.link, let url = URL(string: link.url), url.scheme == "https" {
                                    Link(link.label, destination: url)
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    @ViewBuilder
    private var information: some View {
        let rows = StoreWords.information(entry)
        if !rows.isEmpty {
            Sections {
                Section("Information".cobaltText) {
                    ForEach(rows) { row in
                        LabeledContent(row.label.cobaltText) {
                            VStack(alignment: .trailing, spacing: 2) {
                                ForEach(row.values, id: \.self) { value in
                                    Text(value)
                                        .monospacedDigit()
                                        .multilineTextAlignment(.trailing)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                            }
                            .textSelection(.enabled)
                        }
                    }
                }
            }
        }
    }
}

/// An app's screens, side by side at one height. Nothing moves unless the
/// owner moves it.
///
/// The row is one stop for the keyboard, and the left and right arrows step
/// through it a picture at a time, stopping at the ends: a row that went
/// round from the last picture to the first would leave somebody pressing an
/// arrow unsure whether they had seen them all. A click on a picture opens
/// it large in the system's own preview, with the others behind the arrows
/// there.
private struct Gallery: View {
    @EnvironmentObject private var store: Companion
    @EnvironmentObject private var desk: Desk
    var entry: StoreEntry
    /// The picture the arrows last went to.
    @State private var at = 0
    /// The picture the preview is showing, when it is open.
    @State private var previewed: URL?
    @FocusState private var hasKeys: Bool
    @Environment(\.accessibilityReduceMotion) private var still

    private static let height: CGFloat = 340

    var body: some View {
        let shots = entry.shots
        ScrollViewReader { row in
            ScrollView(.horizontal) {
                HStack(alignment: .top, spacing: 14) {
                    ForEach(shots) { shot in
                        Button {
                            preview(shot)
                        } label: {
                            Picture(shot: shot, title: entry.title.storeText, width: Picture.width(for: Self.height), radius: 6)
                        }
                        .buttonStyle(.plain)
                        .help(shot.caption.storeCaption)
                        .id(shot.id)
                    }
                }
                .padding(.horizontal, Metrics.margin)
                .padding(.bottom, 12)
            }
            .focusable()
            .focused($hasKeys)
            .onMoveCommand { direction in
                let by: Int
                switch direction {
                case .left: by = -1
                case .right: by = 1
                default: return
                }
                let next = StoreWords.galleryStep(from: at, by: by, count: shots.count)
                guard next != at, shots.indices.contains(next) else { return }
                at = next
                withAnimation(still ? nil : .easeOut(duration: 0.2)) {
                    row.scrollTo(shots[next].id, anchor: .leading)
                }
            }
            // Another app's page has another row, which starts at its start.
            .onChange(of: entry.id) { _ in at = 0 }
        }
        .accessibilityLabel(InterfaceLanguage.format("Pictures of {0}", "\(entry.title.storeText)"))
        .modifier(Previewing(item: $previewed, among: Previews.files(for: shots, in: store), off: desk.rendering))
    }

    private func preview(_ shot: Shot) {
        hasKeys = true
        at = entry.shots.firstIndex(of: shot) ?? at
        // Every picture that has arrived is written, so the preview's own
        // arrows have the rest of the row to go to.
        for other in entry.shots { _ = Previews.file(for: other, in: store) }
        previewed = Previews.file(for: shot, in: store)
    }
}

/// The system's preview, hung on the row of pictures. Left off while the
/// window is being drawn to a file, where there is no screen to open it on.
private struct Previewing: ViewModifier {
    @Binding var item: URL?
    var among: [URL]
    var off: Bool

    func body(content: Content) -> some View {
        if off {
            content
        } else {
            content.quickLookPreview($item, in: among)
        }
    }
}

/// The pictures as files, which is what the system's preview opens.
///
/// The window holds each picture as the bytes the server sent. The preview
/// wants a file, so a picture that has arrived is written once to a folder
/// of the session's own in the temporary directory, which the system clears.
@MainActor
enum Previews {
    private static var written: [String: URL] = [:]

    static func file(for shot: Shot, in store: Companion) -> URL? {
        if let url = written[shot.name] { return url }
        guard case .loaded(let data) = store.store.shots[shot.name] else { return nil }
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("cobalt-pictures-\(ProcessInfo.processInfo.processIdentifier)", isDirectory: true)
        // A picture's name may have a folder in it, and the preview shows
        // the file's name as its title.
        let url = folder.appendingPathComponent(shot.name.replacingOccurrences(of: "/", with: " "))
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try data.write(to: url, options: .atomic)
        } catch {
            return nil
        }
        written[shot.name] = url
        return url
    }

    /// Takes the files away again, when the app is quitting.
    static func clear() {
        guard let folder = written.values.first?.deletingLastPathComponent() else { return }
        try? FileManager.default.removeItem(at: folder)
        written = [:]
    }

    /// Every picture of the row that has been written already, in the row's
    /// order. Nothing is written by asking, so drawing the page costs no
    /// files and only a click does.
    static func files(for shots: [Shot], in store: Companion) -> [URL] {
        shots.compactMap { written[$0.name] }
    }
}
