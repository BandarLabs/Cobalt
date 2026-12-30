import AppKit
import CobaltKit
import SwiftUI

private let deckIcons: [(name: String, symbol: String)] = [
    ("default", "square.grid.2x2"),
    ("play", "play"),
    ("pause", "pause"),
    ("next", "forward.end"),
    ("previous", "backward.end"),
    ("volume-up", "speaker.wave.3"),
    ("volume-down", "speaker.wave.1"),
    ("headphones", "headphones"),
    ("music", "music.note"),
    ("timer", "clock"),
    ("power", "power"),
    ("lock", "lock"),
    ("app", "app"),
    ("web", "globe"),
    ("mail", "envelope"),
    ("note", "note.text"),
    ("calendar", "calendar"),
    ("folder", "folder"),
    ("terminal", "terminal"),
    ("test", "testtube.2"),
    ("check", "checkmark.circle"),
    ("keyboard", "keyboard"),
    ("build", "square.stack"),
    ("status", "chart.bar"),
    ("download", "arrow.down.circle"),
    ("refresh", "arrow.clockwise"),
    ("light", "lightbulb"),
    ("book", "book"),
    ("photo", "photo"),
    ("settings", "gearshape"),
    ("search", "magnifyingglass"),
    ("chat", "bubble.left"),
]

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
            Section("On This Mac".cobaltText) {
                if let page, let layout {
                    pagePicker(layout).pickerStyle(.menu)
                    HStack {
                        Button("New Page…".cobaltText) { editing = PadDraft(page: "", number: 1, key: nil) }
                            .disabled(layout.pages.count >= 32)
                        presets
                    }
                    pads(page)
                    Text("Changes are saved on this Mac. A paired Deck picks them up automatically.".cobaltText)
                        .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                } else if layout != nil {
                    Text("Start with your own pad or choose a set of shortcuts.".cobaltText)
                    HStack {
                        Button("Add First Pad…".cobaltText) { editing = PadDraft(page: "Home", number: 1, key: nil) }
                            .buttonStyle(.borderedProminent)
                        presets
                    }
                } else if problem.isEmpty { ProgressView().controlSize(.small) }
                if !problem.isEmpty { Text(problem).foregroundStyle(.secondary) }
                HStack {
                    Button("Reload".cobaltText) { Task { await load() } }
                    Spacer()
                    Button(InterfaceLanguage.format("Send Layout to {0}", "\(target.reader)")) {
                        session.submit(target, "Sending layout…", ToolCommand(["deck", "push"], reader: target.reader),
                                       success: InterfaceLanguage.format("Layout sent to {0}.", "\(target.reader)"))
                    }.disabled(page == nil)
                }
            }
            Section("Connection".cobaltText) {
                Text("Deck uses the Sidekick helper to run actions on this Mac.".cobaltText).foregroundStyle(.secondary)
                HStack {
                    PairSidekick(target: target)
                    if store.readerTools.contains(.sidekick) {
                        Button("Open Sidekick".cobaltText) { store.panel = .sidekick }
                    } else {
                        Button("Start Helper".cobaltText) { session.submit(target, "Starting…", ToolCommand(["sidekick", "run"]), success: "Sidekick is running.") }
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

    private func pagePicker(_ layout: DeckLayout) -> some View {
        Picker("Page".cobaltText, selection: $selected) {
            ForEach(layout.pages) { Text($0.name).tag($0.name) }
        }
    }

    private var presets: some View {
        Menu("Add Preset".cobaltText) {
            ForEach(["Media", "Focus", "Apps", "Home", "Build"], id: \.self) { name in
                Button(name == "Build" ? "Build a Project…" : name == "Home" ? "Home Controls".cobaltText : name) {
                    preset(name)
                }
                .disabled(layout?.pages.contains { $0.name.caseInsensitiveCompare(name) == .orderedSame } == true)
            }
        }
        .fixedSize()
        .disabled((layout?.pages.count ?? 0) >= 32)
        .help("Add a new page of editable shortcuts. Existing pages stay as they are.".cobaltText)
    }

    private func pads(_ page: DeckLayout.Page) -> some View {
        let count = page.keys.count
        let columns = count <= 4 ? 2 : count <= 9 ? 3 : 4
        let gap: CGFloat = columns == 2 ? 14 : columns == 3 ? 10 : 8
        let height: CGFloat = columns == 2 ? 126 : columns == 3 ? 100 : 78
        return VStack(alignment: .leading, spacing: 10) {
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: gap), count: columns), spacing: gap) {
                ForEach(page.keys.indices, id: \.self) { index in
                    let pad = page.keys[index]
                    let symbol = deckIcons.first { $0.name == pad.icon }?.symbol ?? "square.grid.2x2"
                    Button {
                        editing = PadDraft(page: page.name, number: index + 1, key: pad)
                    } label: {
                        VStack(alignment: .leading, spacing: 8) {
                            HStack(alignment: .top, spacing: 3) {
                                Image(systemName: symbol).font(.title2)
                                Spacer(minLength: 0)
                                if pad.confirm { Image(systemName: "checkmark.shield").font(.caption2) }
                                Text(String(format: "%02d", index + 1)).font(.caption.monospacedDigit())
                            }
                            Spacer(minLength: 0)
                            Text(pad.label).font(.body.bold()).lineLimit(2).minimumScaleFactor(0.75)
                        }
                        .padding(9)
                        .frame(maxWidth: .infinity, minHeight: height, alignment: .leading)
                        .foregroundStyle(index == 0 ? Color(nsColor: .windowBackgroundColor) : Color.primary)
                        .background(index == 0 ? Color.primary : Color(nsColor: .controlBackgroundColor),
                                    in: RoundedRectangle(cornerRadius: 9))
                        .overlay(RoundedRectangle(cornerRadius: 9).stroke(.primary, lineWidth: 1))
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Pad \(index + 1), \(pad.label)\(pad.confirm ? ", confirmation required" : "")")
                    .help(pad.detail)
                }
            }
            if count < 15 {
                Button("Add Pad…".cobaltText) { editing = PadDraft(page: page.name, number: count + 1, key: nil) }
            }
        }.padding(.vertical, 6)
    }

    private func preset(_ name: String) {
        let folder = name == "Build" ? chooseFiles([], many: false, folders: true, prompt: "Choose Project").first : nil
        guard name != "Build" || folder != nil else { return }
        selected = name
        session.submit(target, "Adding page…", ToolCommand(["deck", "add-page", "--preset", name.lowercased()], in: folder),
                       success: "Page added. Select a pad to review its action.")
    }

    private func load() async {
        do {
            let data = desk.rendering ? Data(#"{"command":"deck show","version":1,"data":{"pages":[{"name":"Home","keys":[{"label":"Play","icon":"play","detail":"Start music","run":"","confirm":false},{"label":"Pause","icon":"pause","detail":"Pause music","run":"","confirm":false},{"label":"Next","icon":"next","detail":"Next song","run":"","confirm":false}]}]}}"#.utf8)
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
                    TextField("New page".cobaltText, text: $pad.page)
                    if pages.contains(pad.page) { Text("Choose a different page name.".cobaltText).foregroundStyle(.secondary) }
                }
                else { LabeledContent("Page".cobaltText, value: pad.page) }
                TextField("Label".cobaltText, text: $pad.label, prompt: Text("Up to 16 characters".cobaltText))
                TextField("Description".cobaltText, text: $pad.detail, prompt: Text("Optional, up to 40 characters".cobaltText))
                Picker("Icon".cobaltText, selection: $pad.icon) {
                    ForEach(deckIcons, id: \.name) { icon in
                        Label(icon.name.replacingOccurrences(of: "-", with: " ").capitalized,
                              systemImage: icon.symbol).tag(icon.name)
                    }
                }
                Picker("Action".cobaltText, selection: $pad.kind) {
                    Text("Open App".cobaltText).tag("launch")
                    Text("Open Website".cobaltText).tag("url")
                    Text("Run Command".cobaltText).tag("run")
                }.onChange(of: pad.kind) { _ in pad.value = "" }
                TextField(pad.kind == "launch" ? "App name" : pad.kind == "url" ? "Web address".cobaltText : "Command".cobaltText, text: $pad.value)
                Toggle("Ask before running".cobaltText, isOn: $pad.confirm)
            }
            Text("Anyone using a paired Kobo can run this action on your Mac. Only save actions you trust.".cobaltText)
                .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            HStack {
                Spacer()
                Button("Cancel".cobaltText) { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Save Pad".cobaltText) { save(pad) }.keyboardShortcut(.defaultAction).disabled(!pad.valid || (pad.newPage && pages.contains(pad.page)))
            }
        }.padding(22).frame(width: 450)
    }
}
