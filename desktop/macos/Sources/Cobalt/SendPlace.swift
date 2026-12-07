import AppKit
import CobaltKit
import SwiftUI
import UniformTypeIdentifiers

/// The Browser place: Send to Kobo in each browser found, and the one step
/// each still needs.
struct BrowserPlace: View {
    @EnvironmentObject private var store: Companion

    var body: some View {
        Pane {
            if let problem = store.browser.problem {
                Note(problem.sentence, kind: .caution)
            }
            if let refusal = store.browser.refusal {
                Note(refusal.sentence, kind: .caution)
            }
            if let list = store.browser.list {
                if list.isEmpty {
                    Note("Install Chrome, Edge, Brave, Chromium or Firefox to use Send to Kobo.")
                } else {
                    VStack(spacing: 0) {
                        ForEach(list) { browser in
                            Divider().overlay(Paper.rule)
                            BrowserRow(browser: browser)
                        }
                        Divider().overlay(Paper.rule)
                    }
                }
            } else if store.browser.problem == nil {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Looking for browsers.").foregroundStyle(.secondary)
                }
            }
        }
        .task { await store.loadBrowsers() }
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button {
                    Task { await store.loadBrowsers() }
                } label: {
                    Label("Check Again", systemImage: "arrow.clockwise")
                }
                .help("Look for browsers again")
            }
        }
    }
}

private struct BrowserRow: View {
    @EnvironmentObject private var store: Companion
    var browser: Browser
    @State private var copied = false

    var body: some View {
        let step = Advice.browserStep(browser.step, title: browser.title)
        let said = store.browser.said[browser.id] ?? ""
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Text(browser.title)
                    .font(Paper.serif(17))
                Text(browser.setUp ? "Set up" : "Not set up")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                Spacer(minLength: 8)
                if store.browser.busy == browser.id {
                    ProgressView().controlSize(.small)
                }
                Button(browser.setUp ? "Remove" : "Set Up") {
                    Task { await store.change(browser: browser, setUp: !browser.setUp) }
                }
                .disabled(store.browser.busy != nil)
                // What is being set up is said here, where it is set up,
                // and nowhere above the list.
                .help(browser.setUp ? "Take Send to Kobo out of \(browser.title)" : "Add Send to Kobo to \(browser.title)’s right-click menu: send this page, this link or the selection to the reader")
                .accessibilityLabel(browser.setUp ? "Remove Send to Kobo from \(browser.title)" : "Set up Send to Kobo in \(browser.title)")
            }
            if browser.setUp, !step.instruction.isEmpty {
                Prose(step.paths.isEmpty ? step.instruction : "One step is left, in \(browser.title) itself. \(step.instruction)")
                ForEach(step.paths, id: \.self) { path in
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text(path)
                            .font(.system(.callout, design: .monospaced))
                            .textSelection(.enabled)
                            .fixedSize(horizontal: false, vertical: true)
                        Spacer(minLength: 8)
                        Button(copied ? "Copied" : "Copy") {
                            NSPasteboard.general.clearContents()
                            NSPasteboard.general.setString(path, forType: .string)
                            copied = true
                            Task {
                                try? await Task.sleep(nanoseconds: 2_000_000_000)
                                copied = false
                            }
                        }
                        .controlSize(.small)
                        .accessibilityLabel("Copy the folder’s path")
                    }
                    .padding(.horizontal, 10)
                    .padding(.vertical, 7)
                    .background(Paper.inset, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                }
                ForEach(step.notes, id: \.self) { note in
                    Text(note)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            if !said.isEmpty {
                Text(said)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.vertical, 11)
    }
}

/// The Send place: the reader things go to, a tray to put them in, and what
/// is waiting for the reader to wake.
///
/// Sending is the one thing here that an owner does without the reader in
/// their hand, so the place is arranged around the reader not being there.
/// What is put in the tray goes at once when the reader answers and waits
/// when it does not, and what waits is listed under it with nothing to do
/// but leave it: it goes by itself when the reader is next on Wi-Fi.
struct SendPlace: View {
    @EnvironmentObject private var store: Companion
    @EnvironmentObject private var desk: Desk
    @State private var address = ""
    @FocusState private var addressFocused: Bool

    private var busy: Bool { store.send.job?.running == true }

    var body: some View {
        Pane {
            destination
            Tray {
                VStack(alignment: .leading, spacing: 10) {
                    Caption("A book or a file")
                    FilePart()
                }
            } second: {
                VStack(alignment: .leading, spacing: 10) {
                    Caption("A web article")
                    HStack(spacing: 8) {
                        TextField("The page’s address", text: $address, prompt: Text("https://"))
                            .textFieldStyle(.roundedBorder)
                            .focused($addressFocused)
                            .onSubmit(sendAddress)
                            .accessibilityLabel("The page’s address")
                        Button("Send", action: sendAddress)
                            .disabled(busy || address.trimmingCharacters(in: .whitespaces).isEmpty)
                            .accessibilityLabel("Send the article")
                    }
                    if !store.send.addressProblem.isEmpty {
                        Note(store.send.addressProblem, kind: .caution)
                    }
                    if store.send.jobFor == .address, let job = store.send.job {
                        SendStatus(job: job)
                    }
                }
            }
            WaitingList()
            SentList()
                .padding(.top, 8)
        }
        .task { await store.loadSend() }
        .onChange(of: desk.addressFocus) { _ in addressFocused = true }
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button {
                    Questions.chooseFile(store: store)
                } label: {
                    Label("Send a File", systemImage: "doc.badge.plus")
                }
                .help("Choose a file to send to the reader")
                .disabled(busy)
            }
        }
    }

    /// The reader things are sent to, drawn and named, with when it last
    /// took something if this computer has seen that happen.
    @ViewBuilder
    private var destination: some View {
        if let info = store.send.info {
            HStack(alignment: .center, spacing: 16) {
                ReaderDrawing(
                    model: store.chosen.reader?.model ?? "",
                    screen: info.readers.isEmpty ? .blank : .page,
                    present: !info.readers.isEmpty,
                    cabled: false,
                    scale: 0.62
                )
                VStack(alignment: .leading, spacing: 4) {
                    if info.readers.isEmpty {
                        Text("No reader saved")
                            .font(Paper.serif(24))
                    } else if info.readers.count == 1 {
                        Text("To “\(info.readers[0].name)”")
                            .font(Paper.serif(24))
                            .fixedSize(horizontal: false, vertical: true)
                    } else {
                        HStack(alignment: .firstTextBaseline, spacing: 8) {
                            Text("To")
                                .font(Paper.serif(24))
                            Picker("Send to", selection: Binding(get: { store.send.reader }, set: { store.sendTo(reader: $0) })) {
                                ForEach(info.readers) { reader in
                                    Text(reader.name).tag(reader.name)
                                }
                            }
                            .labelsHidden()
                            .fixedSize()
                        }
                    }
                    if let reached = info.reached, !info.readers.isEmpty {
                        Text(Advice.lastReached(reached, readers: info.readers.count, now: store.clock))
                            .font(.callout)
                            .foregroundStyle(.secondary)
                    }
                }
            }
            .accessibilityElement(children: .combine)
            if info.readers.isEmpty {
                Note("A file cannot be sent until a reader is saved, and an article waits for one. Installing Cobalt from Reader saves it.")
            }
        } else if let problem = store.send.infoProblem {
            Note(problem.sentence, kind: .caution) {
                Button("Try Again") { Task { await store.loadSend() } }.controlSize(.small)
            }
        } else {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text("Looking for saved readers.").foregroundStyle(.secondary)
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

/// Where things to send are put: one sheet with a part for a file and a
/// part for a web address, ruled between like a form.
private struct Tray<First: View, Second: View>: View {
    @ViewBuilder var first: First
    @ViewBuilder var second: Second

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 8, style: .continuous)
        VStack(alignment: .leading, spacing: 0) {
            first
                .padding(16)
                .frame(maxWidth: .infinity, alignment: .leading)
            Rectangle().fill(Paper.rule).frame(height: 1)
            second
                .padding(16)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(Paper.sheet, in: shape)
        .overlay(shape.strokeBorder(Paper.rule, lineWidth: 1))
    }
}

/// What was sent to the reader, and what could not be, newest first.
///
/// Something sent from a browser that landed at once, or never landed, used
/// to leave nothing here to say so. Each article links back to its page, so
/// the one that could not be made into a book can be opened and sent again
/// another way.
private struct SentList: View {
    @EnvironmentObject private var store: Companion
    @State private var all = false

    /// How many are shown before Show All.
    private static let first = 10

    var body: some View {
        let history = store.send.info?.history ?? []
        if !history.isEmpty {
            VStack(alignment: .leading, spacing: 10) {
                HStack(alignment: .firstTextBaseline, spacing: 10) {
                    Heading("Sent")
                    Spacer(minLength: 8)
                    if history.count > Self.first {
                        Button(all ? "Show Fewer" : "Show All") { all.toggle() }
                            .controlSize(.small)
                    }
                }
                VStack(spacing: 0) {
                    ForEach(all ? history : Array(history.prefix(Self.first))) { item in
                        Divider().overlay(Paper.rule)
                        row(item)
                    }
                    Divider().overlay(Paper.rule)
                }
            }
            .padding(.top, 14)
        }
    }

    @ViewBuilder
    private func title(_ item: SentItem) -> some View {
        if let address = item.url, let page = URL(string: address),
           ["http", "https"].contains(page.scheme?.lowercased() ?? "") {
            // Plain, with the colour given to the words, as the app's other
            // links are: the window's button style otherwise draws each title
            // in a button's outline.
            Link(destination: page) {
                Text(item.title)
                    .font(Paper.serif(17))
                    .foregroundStyle(Paper.link)
                    .multilineTextAlignment(.leading)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .buttonStyle(.plain)
            .help(address)
        } else {
            Text(item.title)
                .font(Paper.serif(17))
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func row(_ item: SentItem) -> some View {
        VStack(alignment: .leading, spacing: 3) {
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
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.vertical, 9)
    }
}

/// What is waiting for the reader, each with what it is and a way to take
/// it back, and whether it goes with the window closed.
private struct WaitingList: View {
    @EnvironmentObject private var store: Companion

    private var busy: Bool { store.send.job?.running == true }

    var body: some View {
        let info = store.send.info
        let waiting = info?.waiting ?? []
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Heading("Waiting for the reader")
                Spacer(minLength: 8)
                if !waiting.isEmpty {
                    Button("Send Now") { Task { await store.sendQueue() } }
                        .leading()
                        .disabled(busy)
                        .help("Send what is waiting. The reader has to be awake and on Wi-Fi.")
                }
            }
            if waiting.isEmpty {
                Text("Nothing is waiting.")
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                VStack(spacing: 0) {
                    ForEach(waiting) { item in
                        Divider().overlay(Paper.rule)
                        row(item, readers: info?.readers.count ?? 0)
                    }
                    Divider().overlay(Paper.rule)
                }
            }
            if !store.send.queueProblem.isEmpty {
                Note(store.send.queueProblem, kind: .caution)
            }
            if store.send.jobFor == .queue, let job = store.send.job {
                SendStatus(job: job)
            }
            if let background = info?.background, background.supported {
                // The list's last rule is this row's first. With no list
                // there is none, so the row brings its own.
                if waiting.isEmpty { Divider().overlay(Paper.rule).padding(.top, 6) }
                HStack(alignment: .firstTextBaseline, spacing: 10) {
                    Text("Keep sending when Cobalt is closed")
                    Spacer(minLength: 8)
                    if store.send.settingBackground {
                        ProgressView().controlSize(.small)
                    }
                    Toggle("Keep sending when Cobalt is closed", isOn: Binding(
                        get: { background.on },
                        set: { on in Task { await store.setBackgroundSending(on) } }
                    ))
                    .toggleStyle(.switch)
                    .controlSize(.small)
                    .labelsHidden()
                    .tint(Paper.accent)
                    .disabled(store.send.settingBackground)
                }
                .padding(.top, 2)
                if !store.send.backgroundProblem.isEmpty {
                    Note(store.send.backgroundProblem, kind: .caution)
                }
            }
        }
    }

    private func row(_ item: WaitingItem, readers: Int) -> some View {
        HStack(alignment: .center, spacing: 12) {
            VStack(alignment: .leading, spacing: 3) {
                Text(item.title)
                    .font(Paper.serif(17))
                    .fixedSize(horizontal: false, vertical: true)
                Text(Advice.waitingFacts(item, readers: readers, now: store.clock))
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .accessibilityElement(children: .combine)
            Spacer(minLength: 8)
            if item.removable {
                Button("Remove") { Task { await store.forget(waiting: item) } }
                    .controlSize(.small)
                    .disabled(busy || store.send.removing != nil)
                    .help("Take it out of the queue. It is not sent.")
                    .accessibilityLabel("Remove \(item.title) from the queue")
            }
        }
        .padding(.vertical, 9)
    }
}

/// How far a file has got, and whatever it is waiting on the owner for.
private struct FilePart: View {
    @EnvironmentObject private var store: Companion

    private var busy: Bool { store.send.job?.running == true }

    var body: some View {
        if store.send.jobFor == .file, let job = store.send.job {
            if !(job.ok == true && Advice.keptWaiting(job.text) != nil) {
                Text(job.running ? job.title : job.ok == true ? "Sent." : "\(job.title) did not finish.")
                    .font(Paper.serif(17))
            }
            SendStatus(job: job)
            if !job.running {
                Button("Send Another File") { store.cancelFile() }
            }
        } else {
            switch store.send.file {
            case .idle(let problem):
                if !problem.isEmpty {
                    Note(problem, kind: .caution)
                }
                HStack(spacing: 10) {
                    Button("Choose a File…") { Questions.chooseFile(store: store) }
                        .disabled(busy)
                    Text("or drop one anywhere on this window.")
                        .foregroundStyle(.secondary)
                }
            case .uploading(let name, let size, let sent):
                Text("Handing over \(name), \(Advice.fileSize(size)).")
                ProgressView(value: Double(sent), total: Double(max(size, 1)))
                    .tint(Paper.accent)
                    .accessibilityLabel("Handing over \(name)")
            case .asking(let upload, let to):
                ask(upload, to: to)
            }
        }
    }

    @ViewBuilder
    private func ask(_ upload: Upload, to: String?) -> some View {
        if let choices = upload.choices, !choices.isEmpty {
            let chosen = choices.first { $0.name == to }
            Text("\(upload.name) could go to more than one app.")
                .font(Paper.serif(17))
                .fixedSize(horizontal: false, vertical: true)
            Picker("Send it to", selection: Binding(get: { to ?? "" }, set: { store.choose(app: $0) })) {
                ForEach(choices) { app in
                    Text(app.purpose.map { "\(app.title), for \($0)" } ?? app.title).tag(app.name)
                }
            }
            .pickerStyle(.radioGroup)
            .labelsHidden()
            .tint(Paper.accent)
            if let chosen, let replaces = chosen.replaces {
                Text("\(chosen.title) keeps one \(replaces) at a time, so this replaces the \(replaces) on the reader.")
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack(spacing: 10) {
                Spacer()
                Button("Cancel", role: .cancel) { store.cancelFile() }
                Button(chosen?.replaces == nil ? "Send" : "Replace and Send") { Task { await store.confirmFile() } }
                    .leading()
                    .disabled(chosen == nil || busy)
            }
        } else if let app = upload.app {
            let replaces = app.replaces ?? "file"
            Text("\(app.title) keeps one \(replaces) at a time, so sending \(upload.name) replaces the \(replaces) on the reader.")
                .font(Paper.serif(17))
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 10) {
                Spacer()
                Button("Cancel", role: .cancel) { store.cancelFile() }
                Button("Replace and Send") { Task { await store.confirmFile() } }
                    .leading()
                    .disabled(busy)
            }
        }
    }
}

/// How a send is going, or how it went, under the part that started it.
private struct SendStatus: View {
    @EnvironmentObject private var store: Companion
    var job: FollowedJob

    var body: some View {
        if job.running {
            ProgressView()
                .progressViewStyle(.linear)
                .accessibilityLabel(job.title)
            SaidView(blocks: Said.reflow(job.text))
        } else if job.ok == true, let kept = Advice.keptWaiting(job.text) {
            // Kept and not gone. The command's own last sentence is how to
            // send the queue from a terminal; here that is the list below.
            Prose(kept, font: Paper.serif(15))
        } else if job.ok == true {
            SaidView(blocks: Said.reflow(job.text))
        } else {
            Note(job.whyFailed, kind: .caution)
            if Privacy.looksKeptOffNetwork(job.text) {
                let advice = Privacy.localNetwork(origin: store.origin)
                Note(advice.headline, detail: advice.detail) {
                    Button(advice.button) { NSWorkspace.shared.open(advice.settings) }
                        .controlSize(.small)
                }
            }
            Folded(title: "Details") { SaidView(blocks: Said.reflow(job.text)) }
        }
    }
}
