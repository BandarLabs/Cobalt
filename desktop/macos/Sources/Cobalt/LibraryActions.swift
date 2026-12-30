import CobaltKit
import SwiftUI
import UniformTypeIdentifiers

extension ToolSession {
    /// Use the read-only CLI verb directly. An older window server can
    /// ignore an unfamiliar option on a push, which must never send a preview.
    func previewChanges(_ app: PanelApp, reader: String, options: [String],
                        prepare: @escaping @Sendable (URL) async throws -> [String]) {
        perform(ToolTarget(app: app, reader: reader), InterfaceLanguage.format("Comparing with {0}…", "\(reader)")) {
            let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
            defer { try? FileManager.default.removeItem(at: directory) }
            let paths = try await prepare(directory)
            let data = try await ToolCommand([app.rawValue, "plan"] + paths + options, reader: reader).run()
            return (String(String(decoding: data, as: UTF8.self).prefix(1500)), nil)
        }
    }
}

struct LibraryActions: View {
    let target: ToolTarget
    @EnvironmentObject private var store: Companion
    @EnvironmentObject private var session: ToolSession
    @State private var restore = false
    @State private var synced: URL?
    @State private var snapshot: URL?
    @State private var picture: URL?
    @State private var removingNote = false

    var body: some View {
        Sections {
            switch target.app {
            case .frame:
                Section("Photo Library".cobaltText) {
                    Button("Save Album Preview…".cobaltText) {
                        guard let album = chooseFiles([], many: false, folders: true, prompt: "Choose Album").first,
                              let out = saveToolFile("Album Preview") else { return }
                        session.submit(target, "Preparing preview…", ToolCommand(["frame", "preview", album.path, "--out", out.path]),
                                       success: "Album preview saved.", show: out.appendingPathComponent("index.html"))
                    }
                    Button("Restore Previous Photos…".cobaltText) { restore = true }
                        .confirmationDialog(InterfaceLanguage.format("Restore the previous photos on {0}?", "\(target.reader)"), isPresented: $restore) {
                            Button("Restore Photos".cobaltText, role: .destructive) {
                                session.perform(target, "Restoring photos…") {
                                    _ = try await ToolCommand(["frame", "restore"], reader: target.reader).run()
                                    if store.panelReader == target.reader { await store.loadFrame() }
                                    return ("Previous photos restored.", nil)
                                }
                            }
                        } message: { Text("This undoes the last transfer or removal in Frame. Photos added in that transfer will be removed.".cobaltText) }
                }
            case .birds:
                Section("Send a Saved Sighting".cobaltText) {
                    ToolFileRow(label: "Snapshot", file: snapshot) {
                        if let url = chooseFiles([.json], many: false).first { snapshot = url }
                    }
                    ToolFileRow(label: "Collage", file: picture) {
                        if let url = chooseFiles([.png], many: false).first { picture = url }
                    }
                    if let snapshot, let picture {
                        Button(InterfaceLanguage.format("Send to {0}", "\(target.reader)")) {
                            session.submit(target, "Sending sighting…",
                                           ToolCommand(["birds", "push", snapshot.path, picture.path], reader: target.reader),
                                           success: InterfaceLanguage.format("Sighting sent to {0}.", "\(target.reader)"))
                        }
                    }
                }
            case .syncthing:
                if let sync = store.panels.sync.value, sync.setUp {
                    Section("Sync on This Mac".cobaltText) {
                        Button("Review Folders".cobaltText) {
                            session.perform(target, "Checking folders…") {
                                let data = try await ToolCommand(["sync", "plan", "--json"]).run()
                                let plan = try JSONDecoder().decode(FolderPlan.self, from: data)
                                return (plan.folders.map { "\($0.path)\n\($0.ingest)" }.joined(separator: "\n\n"), nil)
                            }
                        }
                        ForEach(sync.folders.filter { ["vault", "frame"].contains($0.which) }) { folder in
                            Button(folder.which == "vault" ? "Prepare Notes for Sync".cobaltText : "Prepare Photos for Sync".cobaltText) {
                                session.submit(target, "Preparing files…", ToolCommand(["sync", "publish", "--folder", folder.which]),
                                               success: "Files ready for the next sync.")
                            }
                        }
                    }
                }
            case .vault:
                Section("Other Notes".cobaltText) {
                    if let notes = store.panels.notes.value?.notes.filter({ !$0.synced }), !notes.isEmpty {
                        Button("Remove a Note…".cobaltText) { removingNote = true }
                            .sheet(isPresented: $removingNote) { RemoveNote(target: target, notes: notes) }
                    }
                    Button("Preview Markdown File…".cobaltText) {
                        guard let file = chooseFiles([UTType(filenameExtension: "md") ?? .plainText], many: false).first else { return }
                        session.submit(target, "Reading note…", ToolCommand(["vault", "preview", file.path]))
                    }
                    ToolFileRow(label: "Synced folder", file: synced) {
                        if let url = chooseFiles([], many: false, folders: true).first { synced = url }
                    }
                    if let synced {
                        Text("This updates the separate synced shelf. It leaves notes sent above alone.".cobaltText)
                            .foregroundStyle(.secondary)
                        Button(InterfaceLanguage.format("Update Synced Shelf on {0}", "\(target.reader)")) {
                            session.submit(target, "Updating synced notes…",
                                           ToolCommand(["vault", "ingest", synced.path], reader: target.reader),
                                           success: "Synced notes updated.")
                        }
                    }
                }
            case .flashcards:
                Section("Local Collection".cobaltText) { CollectionActions(target: target) }
            default: EmptyView()
            }
        }
    }
}

private struct CollectionActions: View {
    let target: ToolTarget
    @EnvironmentObject private var store: Companion
    @EnvironmentObject private var session: ToolSession
    @State private var collection: URL?
    @State private var replacing = false
    @State private var useCable = false

    private var mount: String? { store.saved.first { $0.name == target.reader }?.volume }

    var body: some View {
        ToolFileRow(label: "Cobalt collection", file: collection) {
            guard let file = chooseFiles([UTType(filenameExtension: "cobfc") ?? .data], many: false).first else { return }
            session.perform(target, "Checking collection…") {
                _ = try await ToolCommand(["flashcards", "verify", file.path]).run()
                collection = file
                return ("Collection verified.", nil)
            }
        }
        HStack {
            Button("Create from Anki…".cobaltText) { convert(merge: false) }
            if collection != nil { Button("Merge Deck into Copy…".cobaltText) { convert(merge: true) } }
        }
        if let collection {
            HStack {
                Button("Save Preview…".cobaltText) {
                    guard let out = saveToolFile("Card.html", type: .html) else { return }
                    session.submit(target, "Preparing preview…",
                                   ToolCommand(["flashcards", "preview", collection.path, "--out", out.path]),
                                   success: "Preview saved.", show: out)
                }
                Spacer()
                Button("Send over Wi-Fi…".cobaltText) { useCable = false; replacing = true }
                if mount != nil { Button("Copy over USB…".cobaltText) { useCable = true; replacing = true } }
            }.confirmationDialog(InterfaceLanguage.format("Replace the collection on {0}?", "\(target.reader)"), isPresented: $replacing) {
                Button("Replace Collection".cobaltText, role: .destructive) {
                    let command: ToolCommand
                    if useCable {
                        guard let mount else { return }
                        command = ToolCommand(["flashcards", "stage", collection.path, "--kobo-root", mount])
                    } else {
                        command = ToolCommand(["flashcards", "push", collection.path], reader: target.reader)
                    }
                    session.submit(target, "Copying collection…", command, success: InterfaceLanguage.format("Collection copied to {0}.", "\(target.reader)"))
                }
            } message: { Text("This replaces every deck on the reader. Grades are kept.".cobaltText) }
        }
        HStack {
            Button("Check Importer".cobaltText) { session.submit(target, "Checking importer…", ToolCommand(["flashcards", "status"])) }
            Spacer()
            Button("Save Review Log…".cobaltText) {
                guard let mount, let out = saveToolFile("Reviews.ndjson") else { return }
                session.submit(target, "Saving reviews…", ToolCommand(["flashcards", "export-review-log", "--kobo-root", mount, out.path]),
                               success: "Review log saved.", show: out)
            }.disabled(mount == nil)
        }
        if mount == nil { Text(InterfaceLanguage.format("Connect {0} over USB to save its review log.", "\(target.reader)")).foregroundStyle(.secondary) }
    }

    private func convert(merge: Bool) {
        let types = (merge ? ["apkg"] : ["apkg", "colpkg"]).compactMap { UTType(filenameExtension: $0) }
        guard let input = chooseFiles(types, many: false).first,
              let out = saveToolFile("Collection.cobfc"), out != collection, out != input else { return }
        let mode = input.pathExtension.lowercased() == "colpkg" ? "--replace" : "--merge"
        var words = ["flashcards", "import", input.path, mode, out.path]
        if merge, let collection { words += ["--merge-into", collection.path] }
        let request = ToolCommand(words)
        session.perform(target, "Converting collection…") {
            _ = try await request.run()
            collection = out
            return ("Collection saved.", out)
        }
    }
}

private struct FolderPlan: Decodable {
    struct Folder: Decodable {
        let path: String
        let ingest: String
    }
    let folders: [Folder]
}

private struct RemoveNote: View {
    @EnvironmentObject private var store: Companion
    @EnvironmentObject private var session: ToolSession
    @Environment(\.dismiss) private var dismiss
    let target: ToolTarget
    let notes: [Note]
    @State private var query = ""
    @State private var selection: String?
    @State private var confirming = false

    var body: some View {
        let matches = notes.filter { query.isEmpty || $0.path.localizedCaseInsensitiveContains(query) }
        VStack(alignment: .leading, spacing: 12) {
            Text(InterfaceLanguage.format("Notes on {0}", "\(target.reader)")).font(.title2.weight(.semibold))
            TextField("Find a note".cobaltText, text: $query)
            List(matches, selection: $selection) { note in Text(note.path).tag(note.id) }
            HStack {
                Spacer()
                Button("Cancel".cobaltText) { dismiss() }.keyboardShortcut(.cancelAction)
                if let note = matches.first(where: { $0.id == selection }) {
                    Button("Remove…".cobaltText, role: .destructive) { confirming = true }
                        .confirmationDialog(InterfaceLanguage.format("Remove “{0}” from {1}?", "\(note.path)", "\(target.reader)"), isPresented: $confirming) {
                            Button("Remove Note".cobaltText, role: .destructive) {
                                session.perform(target, "Removing note…") {
                                    _ = try await ToolCommand(["vault", "rm", note.id], reader: target.reader).run()
                                    if store.panelReader == target.reader { await store.loadNotes() }
                                    return (InterfaceLanguage.format("Removed {0}.", "\(note.path)"), nil)
                                }
                                dismiss()
                            }
                        } message: { Text("The file on this Mac stays in place. Sending the folder again will add it back.".cobaltText) }
                }
            }
        }.padding(20).frame(width: 470, height: 390)
    }
}
