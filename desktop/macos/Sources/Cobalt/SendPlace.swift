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

    private var busy: Bool { store.send.job?.running == true }

    var body: some View {
        Page {
            if let info = store.send.info {
                VStack(alignment: .leading, spacing: 10) {
                    FileWell(readers: info.readers.count)
                    addressRow
                }
                .padding(.horizontal, Metrics.margin)
                .padding(.top, 20)
                Sections {
                    destination(info)
                    WaitingSection(info: info)
                    SentSection(history: info.history)
                    BrowsersSection()
                }
            } else if let problem = store.send.infoProblem {
                Sections {
                    Section {
                        Notice(problem.sentence, kind: .caution) {
                            Button("Try Again") { Task { await store.loadSend() } }
                        }
                    }
                }
            } else {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Looking for saved readers.").foregroundStyle(.secondary)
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
                    Label("Send File", systemImage: "doc.badge.plus")
                }
                .help("Choose a file to send to the reader")
                .disabled(busy)
            }
        }
    }

    /// A web address and the button that sends its page, with whatever came
    /// of the last one under them.
    @ViewBuilder
    private var addressRow: some View {
        HStack(spacing: 8) {
            TextField("Web address", text: $address, prompt: Text("Web address of an article"))
                .textFieldStyle(.roundedBorder)
                .focused($addressFocused)
                .onSubmit(sendAddress)
                .accessibilityLabel("The page’s address")
            Button("Send", action: sendAddress)
                .disabled(busy || address.trimmingCharacters(in: .whitespaces).isEmpty)
                .accessibilityLabel("Send the article")
        }
        if !store.send.addressProblem.isEmpty {
            Notice(store.send.addressProblem, kind: .caution)
        }
        if store.send.jobFor == .address, let job = store.send.job {
            SendStatus(job: job)
        }
    }

    /// Which reader things go to, when that is a choice, and what is in the
    /// way when there is none to send to.
    @ViewBuilder
    private func destination(_ info: SendInfo) -> some View {
        if info.readers.isEmpty {
            Section {
                Notice("A file cannot be sent until a reader is saved, and an article waits for one. Installing Cobalt from Reader saves it.")
            }
        } else if info.readers.count > 1 {
            Section {
                Picker("Send to", selection: Binding(get: { store.send.reader }, set: { store.sendTo(reader: $0) })) {
                    ForEach(info.readers) { reader in
                        Text(reader.name).tag(reader.name)
                    }
                }
            }
        }
    }

    private func sendAddress() {
        let typed = address
        Task {
            if await store.send(address: typed) { address = "" }
        }
    }
}

/// Where a file is put, and what becomes of it.
///
/// Empty, it is a well with a dashed edge, the shape the system gives a
/// place that takes a dropped file, with the reader drawn in it because the
/// reader is where the file is going. Once a file is in it the dashes close
/// into a plain edge and the same space says how far the file has got, or
/// asks the one thing only the owner can answer.
private struct FileWell: View {
    @EnvironmentObject private var store: Companion
    /// How many readers are saved. With none the reader is drawn in dashes.
    var readers: Int

    private var busy: Bool { store.send.job?.running == true }

    private var resting: Bool {
        if store.send.jobFor == .file, store.send.job != nil { return false }
        if case .idle = store.send.file { return true }
        return false
    }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 10, style: .continuous)
        Group {
            if store.send.jobFor == .file, let job = store.send.job {
                outcome(job)
            } else {
                switch store.send.file {
                case .idle(let problem):
                    idle(problem)
                case .uploading(let name, let size, let sent):
                    VStack(alignment: .leading, spacing: 8) {
                        Text("Handing over \(name), \(Advice.fileSize(size))")
                            .font(.headline)
                        ProgressView(value: Double(sent), total: Double(max(size, 1)))
                            .accessibilityLabel("Handing over \(name)")
                    }
                case .asking(let upload, let to):
                    ask(upload, to: to)
                }
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, minHeight: 104, alignment: resting ? .center : .leading)
        .background(resting ? AnyShapeStyle(.clear) : AnyShapeStyle(.quaternary.opacity(0.4)), in: shape)
        .overlay {
            shape.strokeBorder(Color(nsColor: .separatorColor), style: StrokeStyle(lineWidth: 1.5, dash: resting ? [6, 4] : []))
        }
    }

    private func idle(_ problem: String) -> some View {
        VStack(spacing: 10) {
            HStack(spacing: 16) {
                ReaderDrawing(model: store.chosen.reader?.model ?? "", screen: readers == 0 ? .blank : .page, present: readers > 0, cabled: false, scale: 0.7)
                VStack(alignment: .leading, spacing: 8) {
                    Text("Drop a book, PDF, comic or link")
                        .font(.headline)
                    Button("Choose File…") { Questions.chooseFile(store: store) }
                        .disabled(busy)
                }
            }
            if !problem.isEmpty {
                Notice(problem, kind: .caution)
                    .frame(maxWidth: 460)
            }
        }
    }

    @ViewBuilder
    private func outcome(_ job: FollowedJob) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            if !(job.ok == true && store.stillWaiting(job) != nil) {
                Text(job.running ? job.title : job.ok == true ? "Sent." : "\(job.title) did not finish.")
                    .font(.headline)
            }
            SendStatus(job: job)
            if !job.running {
                HStack {
                    Spacer(minLength: 0)
                    Button("Send Another File") { store.cancelFile() }
                }
            }
        }
    }

    @ViewBuilder
    private func ask(_ upload: Upload, to: String?) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            if let choices = upload.choices, !choices.isEmpty {
                let chosen = choices.first { $0.name == to }
                Text("\(upload.name) could go to more than one app.")
                    .font(.headline)
                    .fixedSize(horizontal: false, vertical: true)
                Picker("Send it to", selection: Binding(get: { to ?? "" }, set: { store.choose(app: $0) })) {
                    ForEach(choices) { app in
                        Text(app.purpose.map { "\(app.title), for \($0)" } ?? app.title).tag(app.name)
                    }
                }
                .pickerStyle(.radioGroup)
                .labelsHidden()
                if let chosen, let replaces = chosen.replaces {
                    Text("\(chosen.title) keeps one \(replaces) at a time, so this replaces the \(replaces) on the reader.")
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                HStack(spacing: 8) {
                    Spacer(minLength: 0)
                    Button("Cancel", role: .cancel) { store.cancelFile() }
                    Button(chosen?.replaces == nil ? "Send" : "Replace and Send") { Task { await store.confirmFile() } }
                        .buttonStyle(.borderedProminent)
                        .disabled(chosen == nil || busy)
                }
            } else if let app = upload.app {
                let replaces = app.replaces ?? "file"
                Text("\(app.title) keeps one \(replaces) at a time, so sending \(upload.name) replaces the \(replaces) on the reader.")
                    .font(.headline)
                    .fixedSize(horizontal: false, vertical: true)
                HStack(spacing: 8) {
                    Spacer(minLength: 0)
                    Button("Cancel", role: .cancel) { store.cancelFile() }
                    Button("Replace and Send") { Task { await store.confirmFile() } }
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
            if info.waiting.isEmpty {
                Text("Nothing is waiting.")
                    .foregroundStyle(.secondary)
            }
            ForEach(info.waiting) { item in
                row(item)
            }
            if !store.send.queueProblem.isEmpty {
                Notice(store.send.queueProblem, kind: .caution)
            }
            // What was done to keep Sync on the reader answered: the one
            // line the owner is told, under what Sync sends.
            if let said = store.send.helperSaid {
                Notice(said.said, kind: said.trouble ? .caution : .done)
            }
            if store.send.jobFor == .queue, let job = store.send.job {
                VStack(alignment: .leading, spacing: 8) {
                    SendStatus(job: job)
                }
            }
        } header: {
            HStack(alignment: .firstTextBaseline) {
                Text(Chrome.waitingHeading(readers: info.readers, chosen: store.send.reader))
                Spacer(minLength: 8)
                if !info.waiting.isEmpty {
                    Button("Send Now") { Task { await store.sendQueue() } }
                        .controlSize(.small)
                        .disabled(busy)
                        .help("Send what is waiting. The reader has to be awake and on Wi-Fi.")
                }
            }
        } footer: {
            if let background = info.background, background.supported, !info.waiting.isEmpty {
                // When it goes without being asked, which is the one thing
                // somebody looking at a list of waiting things wants to know.
                Text(background.on ? "Goes when the reader is next on Wi-Fi, with Cobalt open or closed." : "Goes when the reader is next on Wi-Fi while Cobalt is open.")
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
                Text(Advice.waitingFacts(item, readers: info.readers.count, now: store.clock))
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
                .help("Take it out of the queue. It is not sent.")
                .accessibilityLabel("Remove \(item.title) from the queue")
            }
        }
        .contextMenu {
            if item.removable {
                Button("Remove from Queue") { Task { await store.forget(waiting: item) } }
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
    private static let first = 10

    var body: some View {
        if !history.isEmpty {
            Section {
                ForEach(all ? history : Array(history.prefix(Self.first))) { item in
                    row(item)
                }
            } header: {
                HStack(alignment: .firstTextBaseline) {
                    Text("Recently Sent")
                    Spacer(minLength: 8)
                    if history.count > Self.first {
                        Button(all ? "Show Fewer" : "Show All") { all.toggle() }
                            .buttonStyle(.link)
                            .font(.callout)
                    }
                }
            }
        }
    }

    private func row(_ item: SentItem) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Image(systemName: item.failed ? "exclamationmark.circle.fill" : "checkmark.circle.fill")
                .symbolRenderingMode(.hierarchical)
                .foregroundStyle(item.failed ? Color.orange : Color.secondary)
                .frame(width: 22)
                .accessibilityLabel(item.failed ? "Not sent" : "Sent")
            VStack(alignment: .leading, spacing: 2) {
                title(item)
                Text(Advice.sentFacts(item, now: store.clock))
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
                Text(item.title)
                    .multilineTextAlignment(.leading)
                    .fixedSize(horizontal: false, vertical: true)
            }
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
            Section("From Your Browser") {
                if list.isEmpty {
                    Text("Install Chrome, Edge, Brave, Chromium or Firefox to use Send to Kobo.")
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                ForEach(list) { browser in
                    LabeledContent {
                        Text(Chrome.browserState(browser))
                    } label: {
                        BrowserLabel(browser: browser)
                    }
                }
                if !list.isEmpty {
                    HStack {
                        Spacer(minLength: 0)
                        Button("Browser Settings…") {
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
            ProgressView()
                .progressViewStyle(.linear)
                .accessibilityLabel(job.title)
            SaidView(blocks: Said.reflow(job.text))
        } else if job.ok == true, let kept = store.stillWaiting(job) {
            // Kept and not gone. The command's own last sentence is how to
            // send the queue from a terminal; here that is the list below.
            Notice(kept)
        } else if job.ok == true, Advice.keptWaiting(job.text) != nil {
            // Kept, and the queue has sent it since: the list below says so,
            // and a note that it still waits would contradict it.
            EmptyView()
        } else if job.ok == true {
            SaidView(blocks: Said.reflow(job.text))
        } else {
            Notice(job.whyFailed, kind: .caution)
            if Privacy.looksKeptOffNetwork(job.text) {
                let advice = Privacy.localNetwork(origin: store.origin)
                Notice(advice.headline, detail: advice.detail) {
                    Button(advice.button) { NSWorkspace.shared.open(advice.settings) }
                }
            }
            Folded(title: "Details") { SaidView(blocks: Said.reflow(job.text)) }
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
