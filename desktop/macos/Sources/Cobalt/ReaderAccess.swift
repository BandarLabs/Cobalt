import AppKit
import CobaltKit
import SwiftUI
import UniformTypeIdentifiers

struct WallabagPanel: View {
    let target: ToolTarget
    @EnvironmentObject private var session: ToolSession
    @State private var server = "https://app.wallabag.it"
    @State private var client = ""
    @State private var secret = ""
    @State private var username = ""
    @State private var password = ""

    var body: some View {
        Sections {
            Section("Wallabag Server".cobaltText) {
                TextField("Server".cobaltText, text: $server, prompt: Text("https://"))
                TextField("Client ID".cobaltText, text: $client)
                SecureField("Client secret".cobaltText, text: $secret)
            }
            Section("Account".cobaltText) {
                TextField("Username or email".cobaltText, text: $username)
                SecureField("Password".cobaltText, text: $password)
                HStack {
                    Text("Your Kobo receives a sign-in token.".cobaltText).foregroundStyle(.secondary)
                    Spacer()
                    Button("Sign In".cobaltText) {
                        let command = ToolCommand(["connect", "readlater", "--stdin", "--server", server,
                                                   "--client-id", client, "--username", username],
                                                  reader: target.reader, input: try? JSONEncoder().encode([secret, password]))
                        password = ""
                        secret = ""
                        session.submit(target, "Signing in…", command, success: "Signed in. Open Read Later on \(target.reader).")
                    }.buttonStyle(.borderedProminent)
                        .disabled([secret, password, username, client].contains("") || !server.hasPrefix("https://") || URL(string: server)?.host == nil)
                }
            }
        }
    }
}

struct AccessPanel: View {
    let target: ToolTarget
    @EnvironmentObject private var session: ToolSession
    @State private var certificate = false
    @State private var name = ""
    @State private var value = ""
    @State private var pem: URL?
    @State private var installing = false
    @State private var removing = false
    private let names = ["openai", "anthropic", "gemini", "exa", "elevenlabs", "lichess", "ravelry"]
    private var command: String { certificate ? "trust" : "secret" }
    private var validName: Bool {
        !name.isEmpty && !name.hasPrefix("-") && name.count <= 64 &&
        name.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-" || $0 == "_") }
    }

    var body: some View {
        Sections {
            Section {
                Picker("Manage".cobaltText, selection: $certificate) {
                    Text("API Keys".cobaltText).tag(false)
                    Text("Certificates".cobaltText).tag(true)
                }.pickerStyle(.segmented).labelsHidden()
                HStack {
                    TextField("Name".cobaltText, text: $name, prompt: Text(certificate ? "e.g. homeassistant" : "e.g. openai"))
                    if !certificate {
                        Menu("Service".cobaltText) {
                            ForEach(names, id: \.self) { key in Button(key) { name = key } }
                        }.fixedSize()
                    }
                }
                if certificate {
                    ToolFileRow(label: "PEM certificate", file: pem) {
                        if let file = chooseFiles([.data], many: false).first { pem = file }
                    }
                    Text("Only trust a certificate from a server you manage or an administrator you know.".cobaltText)
                        .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                } else {
                    SecureField("API key".cobaltText, text: $value)
                    Text("Chat uses openai, anthropic or gemini. Audiobooks uses exa, openai and elevenlabs. Use lichess for Lichess and ravelry for Needles.".cobaltText)
                        .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                HStack {
                    Button("Remove…".cobaltText, role: .destructive) { removing = true }.disabled(!validName)
                    Spacer()
                    Button(certificate ? "Trust Certificate…" : "Save Key…") { installing = true }
                        .buttonStyle(.borderedProminent)
                        .disabled(!validName || (certificate ? pem == nil : value.isEmpty))
                }
            }
            Section("On \(target.reader)") {
                Button(certificate ? "List Trusted Certificates" : "List Key Names") {
                    session.submit(target, "Checking \(target.reader)…", ToolCommand([command, "list"], reader: target.reader))
                }
            }
        }
        .onChange(of: certificate) { _ in name = ""; value = ""; pem = nil; session.clear(target) }
        .onChange(of: name) { _ in value = "" }
        .alert("Save “\(name)” on \(target.reader)?", isPresented: $installing) {
            Button("Cancel".cobaltText, role: .cancel) {}
            Button(certificate ? "Trust" : "Save") { save() }
        } message: {
            Text(certificate ? "Your Kobo will trust this certificate for secure connections. This replaces any certificate with the same name." : "This replaces any existing key with the same name.")
        }
        .alert("Remove “\(name)” from \(target.reader)?", isPresented: $removing) {
            Button("Cancel".cobaltText, role: .cancel) {}
            Button("Remove".cobaltText, role: .destructive) {
                session.submit(target, "Removing…", ToolCommand([command, "remove", name], reader: target.reader), success: "Removed \(name).")
            }
        } message: { Text("Apps that use it may stop connecting.".cobaltText) }
    }

    private func save() {
        let request: ToolCommand
        if certificate, let pem {
            request = ToolCommand(["trust", "set", name, "--from", pem.path], reader: target.reader)
        } else {
            guard !certificate else { return }
            request = ToolCommand(["secret", "set", name, "--stdin"], reader: target.reader, input: Data(value.utf8))
            value = ""
        }
        session.submit(target, "Saving…", request, success: "Saved \(name) on \(target.reader).")
    }
}

struct ReceivePanel: View {
    let target: ToolTarget
    @EnvironmentObject private var store: Companion
    @EnvironmentObject private var session: ToolSession
    @State private var app = ""

    private var candidates: [String] {
        PanelApp.exportSources(installed: store.installedToolIDs)
    }

    private func title(_ id: String) -> String {
        store.store.store?.apps[id]?.title ?? store.apps.installed?.first(where: { $0.id == id })?.title ?? id.capitalized
    }

    var body: some View {
        Sections {
            Section("From \(target.reader)") {
                Picker("App".cobaltText, selection: $app) {
                    Text("Choose an app".cobaltText).tag("")
                    ForEach(candidates, id: \.self) { id in Text(title(id)).tag(id) }
                }
                if store.panelApps.contains(.fieldbook) {
                    Button("Save a Fieldbook Checklist…".cobaltText) { store.panel = .fieldbook }
                }
                HStack {
                    Button("Refresh Apps".cobaltText) { Task { await store.loadPanelApps() } }
                    Spacer()
                    Button("Save a Copy…".cobaltText) {
                        guard let folder = chooseFiles([], many: false, folders: true, prompt: "Save Here").first else { return }
                        session.submit(target, "Receiving from \(title(app))…",
                                       ToolCommand(["export", "--app", app, "--out", folder.path], reader: target.reader),
                                       success: "Saved a copy in \(folder.lastPathComponent).", show: folder)
                    }.buttonStyle(.borderedProminent).disabled(!candidates.contains(app))
                }
            }
        }
    }
}
