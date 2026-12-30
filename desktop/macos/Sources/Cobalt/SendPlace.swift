import AppKit
import CobaltKit
import SwiftUI
import UniformTypeIdentifiers

/// The Send to Kobo place: somewhere to put a thing, what is waiting for
/// the reader to wake, what has gone, and the browsers that can send too.
///
/// Sending is the one thing here that an owner does without the reader in
/// their hand, so the place is arranged around the reader not being there.
/// What is put in goes at once when the reader answers and waits when it
/// does not, and what waits is listed with nothing to do but leave it: it
/// goes by itself when the reader is next on Wi-Fi.
struct SendPlace: View {
    @EnvironmentObject private var store: Companion
    @EnvironmentObject private var desk: Desk
    @State private var address = ""
    @FocusState private var addressFocused: Bool

    private var busy: Bool {
        if case .uploading = store.send.file { return true }
        return store.send.job?.running == true
    }

    var body: some View {
        Page {
            if let info = store.send.info {
                VStack(alignment: .leading, spacing: 16) {
                    destination(info)
                    FileWell(readers: info.readers.count)
                    addressRow
                    if let job = store.send.job, store.send.jobFor != .file || !job.running {
                        SendStatus(job: job)
                            .id(job.id)
                    }
                    if !store.send.queueProblem.isEmpty {
                        Notice(store.send.queueProblem, kind: .caution)
                    }
                    if let said = store.send.helperSaid {
                        if said.trouble {
                            Notice(said.said, kind: .caution)
                        } else {
                            Folded(title: "Sync details") { Prose(said.said) }
                        }
                    }
                }
                .padding(.horizontal, Metrics.margin)
                .padding(.top, 24)
                Sections {
                    if !info.waiting.isEmpty { WaitingSection(info: info) }
                    SentSection(history: info.history)
                    PrintingSection()
                    BrowsersSection()
                }
            } else if let problem = store.send.infoProblem {
                Sections {
                    Section {
                        Notice(problem.sentence, kind: .caution) {
                            Button("Try Again".cobaltText) { Task { await store.loadSend() } }
                        }
                    }
                }
            } else {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Looking for saved readers…".cobaltText).foregroundStyle(.secondary)
                }
                .padding(Metrics.margin)
            }
        }
        .task {
            await store.loadSend()
            await store.loadBrowsers()
        }
        .onDisappear { store.helperSaidShown() }
        .onChange(of: desk.addressFocus) { _ in addressFocused = true }
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button {
                    Questions.chooseFile(store: store)
                } label: {
                    Label("Send File".cobaltText, systemImage: "doc.badge.plus")
                }
                .help("Choose a file to send to your Kobo".cobaltText)
                .disabled(busy || store.send.info?.readers.isEmpty != false)
            }
        }
    }

    /// A web address and the button that sends its page, with whatever came
    /// of the last one under them.
    @ViewBuilder
    private var addressRow: some View {
        HStack(spacing: 8) {
            Image(systemName: "link").foregroundStyle(.secondary).accessibilityHidden(true)
            TextField("Article URL".cobaltText, text: $address, prompt: Text("Paste an article link".cobaltText))
                .textFieldStyle(.roundedBorder)
                .focused($addressFocused)
                .onSubmit(sendAddress)
                .accessibilityLabel("The page’s address".cobaltText)
            Button("Send Article".cobaltText, action: sendAddress)
                .buttonStyle(.bordered)
                .disabled(busy || address.trimmingCharacters(in: .whitespaces).isEmpty)
                .accessibilityLabel("Send the article".cobaltText)
        }
        .controlSize(.large)
        if !store.send.addressProblem.isEmpty {
            Notice(store.send.addressProblem, kind: .caution)
        }
    }

    @ViewBuilder
    private func destination(_ info: SendInfo) -> some View {
        if info.readers.isEmpty {
            Notice("Set up a reader to send files.".cobaltText, detail: "You can save article links here until your Kobo is ready.") {
                Button("Set Up Reader".cobaltText) { store.place = .reader }
            }
        } else {
            HStack(spacing: 10) {
                Image(systemName: "ipad.gen1").foregroundStyle(.secondary)
                if info.readers.count > 1 {
                    Picker("Send to".cobaltText, selection: Binding(get: { store.send.reader }, set: { store.sendTo(reader: $0) })) {
                        ForEach(info.readers) { reader in
                            Text(reader.name).tag(reader.name)
                        }
                    }
                    .disabled(busy)
                    .frame(maxWidth: 320)
                } else if let reader = info.readers.first {
                    Text(reader.name.lowercased() == "kobo" ? "Send to your Kobo".cobaltText : InterfaceLanguage.format("Send to {0}", "\(reader.name)")).font(Faces.reader(22))
                }
                Spacer(minLength: 0)
            }
            let target = info.readers.count == 1 ? info.readers.first?.name : store.send.reader
            if store.wifiAppsReader == nil || store.wifiAppsReader != target {
                Text("If your Kobo is offline, items wait here until it reconnects.".cobaltText)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func sendAddress() {
        guard !busy else { return }
        let typed = address
        Task {
            if await store.send(address: typed), address == typed { address = "" }
        }
    }
}

/// Printing uses macOS and the Kobo’s own permission prompt, independently of pairing.
private struct PrintingSection: View {
    var body: some View {
        Section {
            DisclosureGroup {
                VStack(alignment: .leading, spacing: 8) {
                    Text("1. On your Kobo, open Cobalt Settings → Wi-Fi and turn on Print to Kobo. Keep it awake on the same network as this Mac.".cobaltText)
                    Text("2. Add your Kobo in Printers & Scanners. In the app you’re printing from, choose File → Print and fit the page to the paper size.".cobaltText)
                    Text("3. Tap Allow on your Kobo if you recognize this Mac. Find the pages in Books → Printed.".cobaltText)
                    if let settings = URL(string: "x-apple.systempreferences:com.apple.Print-Scan-Settings.extension") {
                        Link("Open Printers & Scanners", destination: settings)
                    }
                }
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
                .padding(.vertical, 4)
            } label: {
                Label("Print to Kobo".cobaltText, systemImage: "printer")
            }
        }
    }
}

/// Keep the drop target available after a send. Its receipt lives below the inputs.
private struct FileWell: View {
    @EnvironmentObject private var store: Companion
    var readers: Int

    private var busy: Bool { store.send.job?.running == true }

    private var resting: Bool {
        if store.send.jobFor == .file, busy { return false }
        if case .idle = store.send.file { return true }
        return false
    }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 10, style: .continuous)
        Group {
            if store.send.jobFor == .file, let job = store.send.job, job.running {
                SendStatus(job: job)
            } else {
                switch store.send.file {
                case .pdf(let file):
                    PDFChoice(file: file).id(file)
                case .idle(let problem):
                    idle(problem)
                case .uploading(let name, let size, let sent):
                    VStack(alignment: .leading, spacing: 8) {
                        Text(InterfaceLanguage.format("Preparing {0}, {1}", "\(name)", "\(Advice.fileSize(size))"))
                            .font(.headline)
                        ProgressView(value: Double(sent), total: Double(max(size, 1)))
                            .accessibilityLabel(InterfaceLanguage.format("Preparing {0}", "\(name)"))
                    }
                case .asking(let upload, let to):
                    ask(upload, to: to)
                }
            }
        }
        .padding(20)
        .frame(maxWidth: .infinity, minHeight: 126, alignment: resting ? .center : .leading)
        .background(Color.primary.opacity(0.025), in: shape)
        .overlay {
            shape.strokeBorder(Color.secondary.opacity(0.45), style: StrokeStyle(lineWidth: 1.25, dash: resting ? [6, 4] : []))
        }
    }

    private func idle(_ problem: String) -> some View {
        VStack(spacing: 12) {
            HStack(spacing: 16) {
                Image(systemName: "doc.badge.plus")
                    .font(.system(size: 34, weight: .light))
                    .foregroundStyle(.secondary)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 5) {
                    Text(readers == 0 ? "Drop an article link".cobaltText : "Drop a file or link here".cobaltText)
                        .font(.title3.bold())
                    Text(readers == 0 ? "Links are saved for later.".cobaltText : "Books, PDFs, comics and web articles".cobaltText)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
                if readers > 0 {
                    Button("Choose File…".cobaltText) { Questions.chooseFile(store: store) }
                        .controlSize(.large)
                        .buttonStyle(.borderedProminent)
                        .disabled(busy)
                }
            }
            if !problem.isEmpty { Notice(problem, kind: .caution) }
        }
    }

    @ViewBuilder
    private func ask(_ upload: Upload, to: String?) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            if let choices = upload.choices, !choices.isEmpty {
                let chosen = choices.first { $0.name == to }
                Text(InterfaceLanguage.format("{0} could go to more than one app.", "\(upload.name)"))
                    .font(.headline)
                    .fixedSize(horizontal: false, vertical: true)
                Picker("Send it to".cobaltText, selection: Binding(get: { to ?? "" }, set: { store.choose(app: $0) })) {
                    ForEach(choices) { app in
                        Text(app.purpose.map { InterfaceLanguage.format("{0}, for {1}", app.title.storeText, $0.cobaltText) } ?? app.title.storeText).tag(app.name)
                    }
                }
                .pickerStyle(.radioGroup)
                .labelsHidden()
                if let chosen, let replaces = chosen.replaces {
                    Text(InterfaceLanguage.format("Sending this file replaces the current {0} in {1}.", replaces.cobaltText, chosen.title.storeText))
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                HStack(spacing: 8) {
                    Spacer(minLength: 0)
                    Button("Cancel".cobaltText, role: .cancel) { store.cancelFile() }
                    Button(chosen?.replaces == nil ? "Send".cobaltText : "Replace and Send".cobaltText) { Task { await store.confirmFile() } }
                        .buttonStyle(.borderedProminent)
                        .disabled(chosen == nil || busy)
                }
            } else if let app = upload.app {
                let replaces = app.replaces ?? "file"
                Text(InterfaceLanguage.format("Sending {0} replaces the current {1} in {2}.", upload.name, replaces.cobaltText, app.title.storeText))
                    .font(.headline)
                    .fixedSize(horizontal: false, vertical: true)
                HStack(spacing: 8) {
                    Spacer(minLength: 0)
                    Button("Cancel".cobaltText, role: .cancel) { store.cancelFile() }
                    Button("Replace and Send".cobaltText) { Task { await store.confirmFile() } }
                        .buttonStyle(.borderedProminent)
                        .disabled(busy)
                }
            }
        }
    }
}

/// What is waiting for the reader, each with what it is and a way to take
/// it back.
private struct WaitingSection: View {
    @EnvironmentObject private var store: Companion
    var info: SendInfo

    private var busy: Bool { store.send.job?.running == true }

    var body: some View {
        Section {
            ForEach(info.waiting) { item in
                row(item)
            }
        } header: {
            HStack(alignment: .firstTextBaseline) {
                Text(Chrome.waitingHeading(readers: info.readers, chosen: store.send.reader, language: InterfaceLanguage.presentation))
                Spacer(minLength: 8)
                if info.canSendWaiting(to: store.send.reader) {
                    Button("Send Now".cobaltText) { Task { await store.sendQueue() } }
                        .controlSize(.small)
                        .disabled(busy)
                        .help("Send queued items now. Wake your Kobo and open Cobalt first.".cobaltText)
                }
            }
        } footer: {
            if let background = info.background, background.supported, info.waiting.contains(where: { !$0.readerMissing }) {
                // When it goes without being asked, which is the one thing
                // somebody looking at a list of waiting things wants to know.
                Text(background.on ? "Sends automatically when your Kobo reconnects, even if Cobalt is closed.".cobaltText : "Keep Cobalt open to send these items when your Kobo reconnects.".cobaltText)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    private func row(_ item: WaitingItem) -> some View {
        HStack(alignment: .center, spacing: 10) {
            Image(systemName: symbol(for: item))
                .font(.title3)
                .foregroundStyle(.secondary)
                .frame(width: 22)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(item.title)
                    .fixedSize(horizontal: false, vertical: true)
                Text(Advice.waitingFacts(item, readers: info.readers.count, now: store.clock, language: InterfaceLanguage.presentation))
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .accessibilityElement(children: .combine)
            Spacer(minLength: 8)
            if item.removable {
                Button {
                    Task { await store.forget(waiting: item) }
                } label: {
                    Image(systemName: "xmark.circle.fill")
                        .symbolRenderingMode(.hierarchical)
                        .foregroundStyle(.secondary)
                }
                .buttonStyle(.borderless)
                .disabled(busy || store.send.removing != nil)
                .help("Remove this item without sending it.".cobaltText)
                .accessibilityLabel(InterfaceLanguage.format("Remove {0} from the queue", "\(item.title)"))
            }
        }
        .contextMenu {
            if item.removable {
                Button("Remove from Queue".cobaltText) { Task { await store.forget(waiting: item) } }
                    .disabled(busy || store.send.removing != nil)
            }
        }
    }

    private func symbol(for item: WaitingItem) -> String {
        switch item.kind {
        case .article: return "doc.text"
        case .book: return (item.file ?? "").lowercased().hasSuffix(".epub") ? "book.closed" : "doc"
        case .app: return PanelApp(rawValue: item.app ?? "")?.symbol ?? "square.and.arrow.up"
        }
    }
}

/// What was sent to the reader, and what could not be, newest first.
///
/// Something sent from a browser that landed at once, or never landed, used
/// to leave nothing here to say so. Each article links back to its page, so
/// the one that could not be made into a book can be opened and sent again
/// another way.
private struct SentSection: View {
    @EnvironmentObject private var store: Companion
    var history: [SentItem]
    @State private var all = false

    /// How many are shown before Show All.
    private static let first = 4

    var body: some View {
        if !history.isEmpty {
            Section {
                ForEach(all ? history : Array(history.prefix(Self.first))) { item in
                    row(item)
                }
            } header: {
                HStack(alignment: .firstTextBaseline) {
                    Text("Recent Transfers".cobaltText)
                    Spacer(minLength: 8)
                    if history.count > Self.first {
                        Button(all ? "Show Fewer".cobaltText : "Show All".cobaltText) { all.toggle() }
                            .buttonStyle(.link)
                            .font(.callout)
                    }
                }
            } footer: {
                if history.prefix(Self.first).contains(where: { $0.kind == "book" && !$0.failed }) {
                    Text("On your Kobo, look for new books in Books → Recent.".cobaltText)
                }
            }
        }
    }

    private func row(_ item: SentItem) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Image(systemName: item.failed ? "exclamationmark.circle.fill" : (item.url == nil ? "book" : "doc.text"))
                .symbolRenderingMode(.hierarchical)
                .foregroundStyle(item.failed ? Color.orange : Color.secondary)
                .frame(width: 22)
                .accessibilityLabel(item.failed ? "Not sent".cobaltText : "Sent".cobaltText)
            VStack(alignment: .leading, spacing: 2) {
                title(item)
                Text(Advice.sentFacts(item, now: store.clock, language: InterfaceLanguage.presentation))
                    .font(.callout)
                    .foregroundStyle(.secondary)
                if let note = item.note, !note.isEmpty {
                    Text(note)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            Spacer(minLength: 0)
        }
    }

    @ViewBuilder
    private func title(_ item: SentItem) -> some View {
        if let address = item.url, let page = URL(string: address),
           ["http", "https"].contains(page.scheme?.lowercased() ?? "") {
            Link(destination: page) {
                (Text(item.title) + Text(" ") + Text(Image(systemName: "arrow.up.right")).font(.caption).foregroundColor(.secondary))
                    .multilineTextAlignment(.leading)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .foregroundStyle(.primary)
            .help(address)
        } else {
            Text(item.title)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}

/// The browsers that can send to the reader from a right-click, each with
/// where it stands. Setting one up is done once and lives in Settings; this
/// is the reminder that it exists, in the place sending is done from.
private struct BrowsersSection: View {
    @EnvironmentObject private var store: Companion

    var body: some View {
        if let list = store.browser.list {
            Section("From Your Browser".cobaltText) {
                if list.isEmpty {
                    Text("Install Chrome, Edge, Brave, Chromium or Firefox to use Send to Kobo.".cobaltText)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                ForEach(list) { browser in
                    LabeledContent {
                        Text(Chrome.browserState(browser).cobaltText)
                    } label: {
                        BrowserLabel(browser: browser)
                    }
                }
                if !list.isEmpty {
                    HStack {
                        Spacer(minLength: 0)
                        Button("Browser Settings…".cobaltText) {
                            NSApp.sendAction(#selector(AppDelegate.showBrowserSettings(_:)), to: nil, from: nil)
                        }
                    }
                }
            }
        }
    }
}

/// A browser's name beside its own icon, as the system lists an application
/// anywhere it lists one.
struct BrowserLabel: View {
    var browser: Browser

    var body: some View {
        HStack(spacing: 8) {
            if let icon = Self.icon(for: browser.id) {
                Image(nsImage: icon)
                    .resizable()
                    .interpolation(.high)
                    .frame(width: 20, height: 20)
                    .accessibilityHidden(true)
            } else {
                Image(systemName: "globe")
                    .font(.title3)
                    .foregroundStyle(.secondary)
                    .frame(width: 20, height: 20)
                    .accessibilityHidden(true)
            }
            Text(browser.title)
        }
    }

    /// The icon of the browser as it is installed here. One that cannot be
    /// found, because the server knows of a browser this build does not or
    /// because it has been moved since, gets the plain symbol.
    @MainActor
    private static func icon(for id: String) -> NSImage? {
        guard let bundle = Chrome.browserBundle(id),
              let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundle) else { return nil }
        return NSWorkspace.shared.icon(forFile: url.path)
    }
}

/// How a send is going, or how it went, under the part that started it.
struct SendStatus: View {
    @EnvironmentObject private var store: Companion
    var job: FollowedJob

    var body: some View {
        if job.running {
            VStack(alignment: .leading, spacing: 8) {
                Text(job.title.cobaltText).font(.headline)
                ProgressView().progressViewStyle(.linear).accessibilityLabel(job.title.cobaltText)
                details
            }
        } else if job.ok == true, let kept = store.stillWaiting(job) {
            Notice(kept)
        } else if job.ok == true {
            VStack(alignment: .leading, spacing: 6) {
                Notice(Advice.deliverySummary(job.text), kind: .done)
                details
            }
        } else {
            Notice(job.whyFailed, kind: .caution)
            if Privacy.looksKeptOffNetwork(job.text) {
                let advice = Privacy.localNetwork(origin: store.origin, language: InterfaceLanguage.presentation)
                Notice(advice.headline, detail: advice.detail) {
                    Button(advice.button.cobaltText) { NSWorkspace.shared.open(advice.settings) }
                }
            }
            details
        }
    }

    @ViewBuilder
    private var details: some View {
        if !job.text.isEmpty {
            Folded(title: "Transfer details") { SaidView(blocks: Said.reflow(job.text)) }
                .font(.callout)
        }
    }
}

extension Companion {
    /// What a finished send says still waits for the reader, or nothing
    /// once the queue has sent it.
    func stillWaiting(_ job: FollowedJob) -> String? {
        guard let kept = Advice.keptWaiting(job.text) else { return nil }
        if let info = send.info,
           Advice.keptAndSinceSent(job.text, began: job.began, waiting: info.waiting, history: info.history) {
            return nil
        }
        return kept
    }
}
