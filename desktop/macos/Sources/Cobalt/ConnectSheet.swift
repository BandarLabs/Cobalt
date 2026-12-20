import AppKit
import CobaltKit
import SwiftUI

/// Connecting an app's account: the form `kobo connect` asks at a terminal,
/// and what the command said when it was run.
///
/// A server address and a forty-character token are the two things nobody
/// should have to type on an e-ink keyboard, and the page for an app that
/// needs them once printed a command to copy. This asks for them where
/// there is a clipboard and hands them to that command. It is a sheet over
/// the app's page because it is a question with two answers, asked about
/// that page, and the page is still what the owner comes back to.
struct ConnectSheet: View {
    @EnvironmentObject private var store: Companion
    @State private var server = ""
    @State private var username = ""
    @State private var token = ""

    private var desk: ConnectDesk? { store.connecting }
    private var entry: StoreEntry? { desk.flatMap { store.storefront(unfiltered: $0.app) } }
    private var readers: [SavedReader] { store.send.info?.readers ?? [] }

    var body: some View {
        // Read through a timeline so the count of seconds moves while the
        // command is running and nothing else is changing.
        TimelineView(.periodic(from: .now, by: 1)) { _ in
            if let desk, let entry, entry.usesBrowserSignIn {
                VStack(alignment: .leading, spacing: 12) {
                    Text("Connect \(entry.title)").font(.headline)
                    if let job = desk.job, job.running {
                        Text("Complete sign-in in your browser. Keep your reader awake.")
                        running(job)
                    } else if let job = desk.job, job.ok == true {
                        done(job)
                    } else {
                        Text("Use your browser to sign in once. The reader can then download books over Wi-Fi without this Mac.")
                        if entry.id == "google-drive" {
                            Text("Google grants read access to all Drive files. Create one Cobalt folder at the top of My Drive. Cobalt looks for books there and in its subfolders.")
                        }
                        if readers.count > 1 {
                            Picker("Reader", selection: Binding(get: { store.send.reader }, set: { store.sendTo(reader: $0) })) {
                                ForEach(readers) { reader in
                                    Text(reader.name).tag(reader.name)
                                }
                            }
                        }
                        if nobody { Notice("Set up your reader first.") }
                        if let job = desk.job, job.failed { Notice(job.whyFailed, kind: .caution) }
                        if !desk.problem.isEmpty { Notice(desk.problem, kind: .caution) }
                        HStack {
                            Button("Cancel", role: .cancel) { store.closeConnect() }
                            Spacer()
                            Button("Continue in Browser") {
                                Task { await store.connect(server: "", username: "", token: "") }
                            }
                            .disabled(desk.starting || nobody || store.send.info == nil)
                            .keyboardShortcut(.defaultAction)
                        }
                    }
                }
                .padding(Metrics.margin)
                .frame(width: 460)
            } else if let desk, let entry, let form = entry.account {
                VStack(alignment: .leading, spacing: 0) {
                    Text(heading(desk, entry, form))
                        .font(.headline)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                        .padding(.horizontal, Metrics.margin)
                        .padding(.top, Metrics.margin)
                    if let job = desk.job, job.running {
                        running(job)
                    } else if let job = desk.job, job.ok == true {
                        done(job)
                    } else {
                        asking(desk, form)
                    }
                }
                .frame(width: 460)
            }
        }
        .task { await store.loadSend() }
    }

    private func heading(_ desk: ConnectDesk, _ entry: StoreEntry, _ form: AccountForm) -> String {
        if let job = desk.job, job.running { return job.title }
        if desk.job?.ok == true { return "\(entry.title) is connected." }
        return "Connect \(entry.title) to \(form.service)"
    }

    private var nobody: Bool { store.send.info != nil && readers.isEmpty }

    private func ready(_ form: AccountForm) -> Bool {
        let filled = { (text: String) in !text.trimmingCharacters(in: .whitespaces).isEmpty }
        return filled(token) && (!form.asksServer || filled(server)) && (!form.asksUsername || filled(username))
    }

    private func running(_ job: FollowedJob) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            ProgressView()
                .progressViewStyle(.linear)
                .accessibilityLabel(job.title)
            Elapsed(Said.elapsed(store.clock.timeIntervalSince(job.began)))
        }
        .padding(Metrics.margin)
    }

    private func done(_ job: FollowedJob) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            SaidView(blocks: Said.reflow(job.text))
            HStack {
                Spacer(minLength: 0)
                Button("Done") { store.closeConnect() }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
            }
        }
        .padding(Metrics.margin)
    }

    @ViewBuilder
    private func asking(_ desk: ConnectDesk, _ form: AccountForm) -> some View {
        let secret = form.asksUsername ? "Password" : "Token"
        Form {
            if nobody || desk.job?.failed == true || !desk.problem.isEmpty {
                Section {
                    if let job = desk.job, job.failed {
                        // The command's own sentence: it says whether the
                        // service refused the token or the reader could not
                        // be reached, and that nothing was installed.
                        Notice(job.whyFailed, kind: .caution)
                    }
                    if !desk.problem.isEmpty {
                        Notice(desk.problem, kind: .caution)
                    }
                    if nobody {
                        Notice("Set up your Kobo in Reader before connecting this account.")
                    }
                }
            }
            Section {
                if form.asksServer {
                    TextField("Server", text: $server, prompt: Text(form.serverExample))
                        .accessibilityLabel("The address of your \(form.service) server")
                }
                if form.asksUsername {
                    TextField("Username", text: $username)
                        .textContentType(.username)
                }
                SecureField(secret, text: $token)
                    .onSubmit { connect(form) }
                if readers.count > 1 {
                    Picker("Reader", selection: Binding(get: { store.send.reader }, set: { store.sendTo(reader: $0) })) {
                        ForEach(readers) { reader in
                            Text(reader.name).tag(reader.name)
                        }
                    }
                } else if let only = readers.first {
                    LabeledContent("Reader", value: only.name)
                }
            } footer: {
                // Where the token is found, under the fields it goes in.
                Text(form.hint)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .formStyle(.grouped)
        .scrollDisabled(true)
        .fixedSize(horizontal: false, vertical: true)
        HStack(spacing: 8) {
            if desk.starting {
                ProgressView().controlSize(.small)
            }
            Spacer(minLength: 0)
            Button("Cancel", role: .cancel) { store.closeConnect() }
                .keyboardShortcut(.cancelAction)
            Button("Connect") { connect(form) }
                .buttonStyle(.borderedProminent)
                .keyboardShortcut(.defaultAction)
                .disabled(!ready(form) || desk.starting || nobody)
        }
        .padding(.horizontal, Metrics.margin)
        .padding(.bottom, Metrics.margin)
    }

    private func connect(_ form: AccountForm) {
        guard ready(form), store.connecting?.starting != true else { return }
        Task { await store.connect(server: server, username: username, token: token) }
    }
}

extension StoreEntry {
    var usesBrowserSignIn: Bool { id == "dropbox" || id == "google-drive" }
}
