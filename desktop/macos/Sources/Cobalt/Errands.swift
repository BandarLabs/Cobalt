import AppKit
import CobaltKit
import SwiftUI

/// An errand in the Reader place: what it will do, the wait, and how it
/// came out.
///
/// It takes the place over the way a plan and an install do, and for the
/// same reason. It is one thing with a beginning and an end, and the reader
/// behind it is not what the owner is looking at until it is over.
struct ErrandPane: View {
    @EnvironmentObject private var store: Companion
    var errand: Errand

    private var readers: [SavedReader] { store.send.info?.readers ?? [] }

    var body: some View {
        // Read through a timeline so the count of seconds moves while
        // nothing else in the record is changing.
        TimelineView(.periodic(from: .now, by: 1)) { _ in
            let scene = ErrandScene.scene(for: store.errand, computer: store.computer, now: store.clock)
            Pane {
                Text(scene.heading)
                    .font(Paper.serif(24))
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityAddTraits(.isHeader)
                switch scene.phase {
                case .asking: asking(scene)
                case .running: running(scene)
                case .done: done(scene)
                case .failed: failed(scene)
                }
            }
        }
        // Which readers are saved is the Send place's to know, and a check
        // is addressed the way a send is.
        .task { if errand == .check { await store.loadSend() } }
    }

    @ViewBuilder
    private func asking(_ scene: ErrandScene) -> some View {
        let nobody = errand == .check && store.send.info != nil && readers.isEmpty
        if errand == .update, let update = store.computer?.update {
            FactGrid(facts: [("Installed", "\(update.installed), \(update.channel) channel")])
        }
        if errand == .check, readers.count > 1 {
            FactGrid(facts: []) {
                GridRow {
                    Text("Reader").foregroundStyle(.secondary)
                    SavedReaderPicker(readers: readers)
                }
            }
        } else if errand == .check, let only = readers.first {
            FactGrid(facts: [("Reader", only.name)])
        }
        if nobody {
            Note("No reader is saved on this computer, so there is none to check. Installing Cobalt on one from here saves it.")
        } else {
            SaidView(blocks: scene.points.map { .item($0) })
        }
        if !store.errand.problem.isEmpty {
            Note(store.errand.problem, kind: .caution)
        }
        HStack(spacing: 10) {
            Spacer()
            if store.errand.starting {
                ProgressView().controlSize(.small)
            }
            Button("Cancel", role: .cancel) { store.closeErrand() }
                .keyboardShortcut(.cancelAction)
            Button(scene.verb) { Task { await store.startErrand() } }
                .leading()
                .keyboardShortcut(.defaultAction)
                .disabled(store.errand.starting || nobody)
        }
        .padding(.top, 4)
    }

    @ViewBuilder
    private func running(_ scene: ErrandScene) -> some View {
        ProgressView()
            .progressViewStyle(.linear)
            .tint(Paper.accent)
            .accessibilityLabel(scene.heading)
        Text(scene.elapsed)
            .font(.callout)
            .monospacedDigit()
            .foregroundStyle(.secondary)
            .accessibilityLabel("Running for \(scene.elapsed)")
        if !scene.said.isEmpty {
            Folded(title: "Details") { SaidView(blocks: scene.said) }
        }
    }

    @ViewBuilder
    private func done(_ scene: ErrandScene) -> some View {
        if let newer = scene.newer {
            // The window that ran the update is the release it replaced.
            // Nothing is wrong with it; it is only not the new one.
            Note("This window is still Cobalt \(store.computer?.kobo ?? "").")
            if !scene.said.isEmpty {
                Folded(title: "Details") { SaidView(blocks: scene.said) }
            }
            HStack(spacing: 10) {
                if newer.app != nil {
                    Button("Open Cobalt \(newer.installed)") { Relaunch.open(newer) }
                        .leading()
                        .keyboardShortcut(.defaultAction)
                }
                Button("Not Now") { store.closeErrand() }
            }
        } else {
            if errand == .check, scene.outcome.isEmpty {
                // A report this window cannot pick the answer out of is the
                // answer, all of it, and is not folded away behind a word.
                SaidView(blocks: scene.said)
            } else if !scene.said.isEmpty {
                if !scene.outcome.isEmpty { SaidView(blocks: scene.outcome) }
                Folded(title: "Details") { SaidView(blocks: scene.said) }
            }
            Button("Done") { store.closeErrand() }
                .leading()
                .keyboardShortcut(.defaultAction)
        }
    }

    @ViewBuilder
    private func failed(_ scene: ErrandScene) -> some View {
        Note(scene.reason, kind: .caution)
        if !scene.said.isEmpty {
            Folded(title: "Details") { SaidView(blocks: scene.said) }
        }
        HStack(spacing: 10) {
            Spacer()
            Button("Back") { store.closeErrand() }
                .keyboardShortcut(.cancelAction)
            Button("Try Again") { Task { await store.startErrand() } }
                .leading()
                .keyboardShortcut(.defaultAction)
                .disabled(store.errand.starting)
        }
    }
}

/// Names and their values in two columns, as the reader's own facts are
/// set, with room for a row that is a control and not a value.
struct FactGrid<Rows: View>: View {
    var facts: [(String, String)]
    @ViewBuilder var rows: Rows

    var body: some View {
        Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: 14, verticalSpacing: 6) {
            ForEach(facts, id: \.0) { fact in
                GridRow {
                    Text(fact.0)
                        .foregroundStyle(.secondary)
                        .gridColumnAlignment(.leading)
                    Text(fact.1)
                        .monospacedDigit()
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                }
                .accessibilityElement(children: .combine)
            }
            rows
        }
        .font(.callout)
    }
}

extension FactGrid where Rows == EmptyView {
    init(facts: [(String, String)]) {
        self.init(facts: facts) { EmptyView() }
    }
}

/// Which saved reader something goes to, when there is more than one. It is
/// the choice the Send place keeps, so a reader chosen there is the one
/// chosen here.
struct SavedReaderPicker: View {
    @EnvironmentObject private var store: Companion
    var readers: [SavedReader]

    var body: some View {
        Picker("Reader", selection: Binding(get: { store.send.reader }, set: { store.sendTo(reader: $0) })) {
            ForEach(readers) { reader in
                Text(reader.name).tag(reader.name)
            }
        }
        .labelsHidden()
        .fixedSize()
    }
}

/// Connecting an app's account: the form `kobo connect` asks at a terminal,
/// and what the command said when it was run.
///
/// A server address and a forty-character token are the two things nobody
/// should have to type on an e-ink keyboard, and until now the page for an
/// app that needs them printed a command to copy. This asks for them where
/// there is a clipboard and hands them to that command.
struct ConnectPane: View {
    @EnvironmentObject private var store: Companion
    var entry: StoreEntry
    var form: AccountForm
    var desk: ConnectDesk
    @State private var server = ""
    @State private var username = ""
    @State private var token = ""

    private var readers: [SavedReader] { store.send.info?.readers ?? [] }

    var body: some View {
        TimelineView(.periodic(from: .now, by: 1)) { _ in
            Pane {
                Text(heading)
                    .font(Paper.serif(24))
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityAddTraits(.isHeader)
                if let job = desk.job, job.running {
                    ProgressView()
                        .progressViewStyle(.linear)
                        .tint(Paper.accent)
                        .accessibilityLabel(heading)
                    Text(Said.elapsed(store.clock.timeIntervalSince(job.began)))
                        .font(.callout)
                        .monospacedDigit()
                        .foregroundStyle(.secondary)
                } else if let job = desk.job, job.ok == true {
                    SaidView(blocks: Said.reflow(job.text))
                    Button("Done") { store.closeConnect() }
                        .leading()
                        .keyboardShortcut(.defaultAction)
                } else {
                    asking
                }
            }
        }
        .task { await store.loadSend() }
    }

    private var heading: String {
        if let job = desk.job, job.running { return job.title }
        if desk.job?.ok == true { return "\(entry.title) is connected." }
        return "Connect \(entry.title) to \(form.service)"
    }

    private var secret: String { form.asksUsername ? "Password" : "Token" }

    private var nobody: Bool { store.send.info != nil && readers.isEmpty }

    private var ready: Bool {
        let filled = { (text: String) in !text.trimmingCharacters(in: .whitespaces).isEmpty }
        return filled(token) && (!form.asksServer || filled(server)) && (!form.asksUsername || filled(username))
    }

    @ViewBuilder
    private var asking: some View {
        if let job = desk.job, job.failed {
            // The command's own sentence: it says whether the service
            // refused the token or the reader could not be reached, and
            // that nothing was installed.
            Note(job.whyFailed, kind: .caution)
        }
        if nobody {
            Note("No reader is saved on this computer, so there is nowhere to send the account. Installing Cobalt on one from Reader saves it.")
        }
        Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: 14, verticalSpacing: 10) {
            if form.asksServer {
                GridRow {
                    label("Server")
                    TextField("Server", text: $server, prompt: Text(form.serverExample))
                        .textFieldStyle(.roundedBorder)
                        .accessibilityLabel("The address of your \(form.service) server")
                }
            }
            if form.asksUsername {
                GridRow {
                    label("Username")
                    // The name is beside the field, so it is not written
                    // inside it as well.
                    TextField("", text: $username)
                        .textFieldStyle(.roundedBorder)
                        .textContentType(.username)
                        .accessibilityLabel("Username")
                }
            }
            GridRow {
                label(secret)
                VStack(alignment: .leading, spacing: 5) {
                    SecureField("", text: $token)
                        .textFieldStyle(.roundedBorder)
                        .onSubmit(connect)
                        .accessibilityLabel(secret)
                    // Where the token is found, at the field it goes in.
                    Caption(form.hint)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            if readers.count > 1 {
                GridRow {
                    label("Reader")
                    SavedReaderPicker(readers: readers)
                }
            } else if let only = readers.first {
                GridRow {
                    label("Reader")
                    Text(only.name)
                }
            }
        }
        .frame(maxWidth: 460, alignment: .leading)
        if !desk.problem.isEmpty {
            Note(desk.problem, kind: .caution)
        }
        HStack(spacing: 10) {
            Spacer()
            if desk.starting {
                ProgressView().controlSize(.small)
            }
            Button("Cancel", role: .cancel) { store.closeConnect() }
                .keyboardShortcut(.cancelAction)
            Button("Connect", action: connect)
                .leading()
                .keyboardShortcut(.defaultAction)
                .disabled(!ready || desk.starting || nobody)
        }
        .frame(maxWidth: 460)
        .padding(.top, 4)
    }

    private func label(_ text: String) -> some View {
        Text(text)
            .font(.callout)
            .foregroundStyle(.secondary)
            .gridColumnAlignment(.leading)
    }

    private func connect() {
        guard ready, !desk.starting else { return }
        Task { await store.connect(server: server, username: username, token: token) }
    }
}

/// Opening the release an update installed, in place of the window that
/// ran the update.
@MainActor
enum Relaunch {
    /// Opens the newly selected app as a second copy and quits this one
    /// once it has started. In that order, so that an app which fails to
    /// open leaves the owner with the window they had and not with nothing.
    static func open(_ update: HostUpdate) {
        guard let path = update.app else { return }
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.createsNewApplicationInstance = true
        NSWorkspace.shared.openApplication(at: URL(fileURLWithPath: path, isDirectory: true), configuration: configuration) { _, error in
            guard error == nil else { return }
            Task { @MainActor in NSApp.terminate(nil) }
        }
    }
}
