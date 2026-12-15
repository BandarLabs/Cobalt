import AppKit
import CobaltKit
import SwiftUI

struct DeckPanel: View {
    let target: ToolTarget
    @EnvironmentObject private var session: ToolSession
    @EnvironmentObject private var desk: Desk
    @EnvironmentObject private var store: Companion
    @State private var layout: DeckLayout?
    @State private var selected = ""
    @State private var editing: PadDraft?
    @State private var problem = ""

    private var page: DeckLayout.Page? {
        layout?.pages.first { $0.name == selected } ?? layout?.pages.first
    }

    var body: some View {
        Sections {
            Section("On This Mac") {
                if let page, let layout {
                    HStack {
                        Picker("Page", selection: $selected) {
                            ForEach(layout.pages) { Text($0.name).tag($0.name) }
                        }
                        Button("New Page…") { editing = PadDraft(page: "", number: 1, key: nil) }
                            .disabled(layout.pages.count >= 6)
                    }
                    pads(page)
                    Text("Changes are saved on this Mac. A paired Deck picks them up automatically.")
                        .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                } else if layout != nil {
                    Text("Start with your own pad or choose a set of shortcuts.")
                    HStack {
                        Button("Add First Pad…") { editing = PadDraft(page: "Home", number: 1, key: nil) }
                            .buttonStyle(.borderedProminent)
                        Menu("Use Preset") {
                            Button("Home Controls") { preset("home") }
                            Button("Build a Project…") { preset("build") }
                        }.fixedSize()
                    }
                } else if problem.isEmpty { ProgressView().controlSize(.small) }
                if !problem.isEmpty { Text(problem).foregroundStyle(.secondary) }
                HStack {
                    Button("Reload") { Task { await load() } }
                    Spacer()
                    Button("Send Layout to \(target.reader)") {
                        session.submit(target, "Sending layout…", ToolCommand(["deck", "push"], reader: target.reader),
                                       success: "Layout sent to \(target.reader).")
                    }.disabled(page == nil)
                }
            }
            Section("Connection") {
                Text("Deck uses the Sidekick helper to run actions on this Mac.").foregroundStyle(.secondary)
                HStack {
                    PairSidekick(target: target)
                    if store.readerTools.contains(.sidekick) {
                        Button("Open Sidekick") { store.panel = .sidekick }
                    } else {
                        Button("Start Helper") { session.submit(target, "Starting…", ToolCommand(["sidekick", "run"]), success: "Sidekick is running.") }
                    }
                }
            }
        }
        .task(id: session.active) { if session.active == nil { await load() } }
        .sheet(item: $editing) { draft in
            PadEditor(draft: draft, pages: layout?.pages.map(\.name) ?? []) { updated in
                selected = updated.page
                session.submit(target, "Saving pad…", ToolCommand(updated.arguments), success: "Pad saved on this Mac.")
                editing = nil
            }
        }
    }

    private func pads(_ page: DeckLayout.Page) -> some View {
        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 6), count: 5), spacing: 6) {
            ForEach(1...15, id: \.self) { number in
                let pad = number <= page.keys.count ? page.keys[number - 1] : nil
                let next = number == page.keys.count + 1
                Button {
                    editing = PadDraft(page: page.name, number: number, key: pad)
                } label: {
                    VStack(spacing: 4) {
                        if let pad {
                            Text(pad.label).font(.body.weight(.medium)).lineLimit(2)
                            if pad.confirm { Image(systemName: "checkmark.shield").font(.caption) }
                        } else {
                            Image(systemName: next ? "plus" : "circle.fill").font(next ? .body : .system(size: 3))
                        }
                    }.frame(maxWidth: .infinity, minHeight: 56)
                }
                .disabled(pad == nil && !next)
                .accessibilityLabel("Pad \(number), \(pad?.label ?? (next ? "Add pad" : "Empty"))")
                .help(pad?.detail ?? (next ? "Add a pad" : "Fill the preceding pads first"))
            }
        }.padding(.vertical, 6)
    }

    private func preset(_ name: String) {
        let folder = name == "build" ? chooseFiles([], many: false, folders: true, prompt: "Choose Project").first : nil
        guard name != "build" || folder != nil else { return }
        session.submit(target, "Creating layout…", ToolCommand(["deck", "init", "--preset", name], in: folder),
                       success: "Layout created. Select a pad to review its action.")
    }

    private func load() async {
        do {
            let data = desk.rendering ? Data(#"{"command":"deck show","version":1,"data":{"pages":[{"name":"Home","keys":[{"label":"Play","detail":"Start music","run":"","confirm":false},{"label":"Pause","detail":"Pause music","run":"","confirm":false},{"label":"Next","detail":"Next song","run":"","confirm":false}]}]}}"#.utf8)
                : try await ToolCommand(["deck", "show", "--editor"]).run()
            let value: DeckLayout = try ToolCommand.decode(data, for: "deck show")
            guard !Task.isCancelled else { return }
            layout = value
            selected = page?.name ?? ""
            problem = ""
        } catch { layout = nil; problem = error.localizedDescription }
    }
}

private struct PadEditor: View {
    @Environment(\.dismiss) private var dismiss
    @State private var pad: PadDraft
    let pages: [String]
    let save: (PadDraft) -> Void
    init(draft: PadDraft, pages: [String], save: @escaping (PadDraft) -> Void) {
        _pad = State(initialValue: draft)
        self.pages = pages
        self.save = save
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Pad \(pad.number)").font(.title2.weight(.semibold))
            Form {
                if pad.newPage {
                    TextField("New page", text: $pad.page)
                    if pages.contains(pad.page) { Text("Choose a different page name.").foregroundStyle(.secondary) }
                }
                else { LabeledContent("Page", value: pad.page) }
                TextField("Label", text: $pad.label, prompt: Text("Up to 16 characters"))
                TextField("Description", text: $pad.detail, prompt: Text("Optional, up to 40 characters"))
                Picker("Action", selection: $pad.kind) {
                    Text("Open App").tag("launch")
                    Text("Open Website").tag("url")
                    Text("Run Command").tag("run")
                }.onChange(of: pad.kind) { _ in pad.value = "" }
                TextField(pad.kind == "launch" ? "App name" : pad.kind == "url" ? "Web address" : "Command", text: $pad.value)
                Toggle("Ask before running", isOn: $pad.confirm)
            }
            Text("Anyone using a paired Kobo can run this action on your Mac. Only save actions you trust.")
                .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Save Pad") { save(pad) }.keyboardShortcut(.defaultAction).disabled(!pad.valid || (pad.newPage && pages.contains(pad.page)))
            }
        }.padding(22).frame(width: 450)
    }
}
