import AppKit
import CobaltKit
import SwiftUI

struct CommandReference: View {
    @EnvironmentObject private var store: Companion
    @EnvironmentObject private var desk: Desk
    @State private var commands: [CommandGuide] = []
    @State private var query = ""
    @FocusState private var searchFocused: Bool
    @State private var selected: String?
    @State private var help = ""
    @State private var problem = ""
    private let executable = ProcessInfo.processInfo.environment["COBALT_UI_KOBO"].map { URL(fileURLWithPath: $0) }
        ?? InstalledCommand.locate(beside: Bundle.main.bundleURL, environment: ProcessInfo.processInfo.environment,
                                   home: FileManager.default.homeDirectoryForCurrentUser)

    private var matches: [CommandGuide] {
        let search = query.trimmingCharacters(in: .whitespacesAndNewlines)
        return search.isEmpty ? commands : commands.filter {
            $0.id.localizedCaseInsensitiveContains(search) || $0.summary.localizedCaseInsensitiveContains(search)
        }
    }

    private var entry: CommandGuide? { matches.first { $0.id == selected } ?? matches.first }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text("Command Reference").font(.headline)
                Spacer()
                HStack(spacing: 6) {
                    Image(systemName: "magnifyingglass").foregroundStyle(.secondary).accessibilityHidden(true)
                    TextField("Find a command or task", text: $query)
                        .textFieldStyle(.plain)
                        .focused($searchFocused)
                    if !query.isEmpty {
                        Button {
                            query = ""
                            searchFocused = true
                        } label: { Image(systemName: "xmark.circle.fill") }
                        .buttonStyle(.plain)
                        .foregroundStyle(.secondary)
                        .accessibilityLabel("Clear search")
                    }
                }
                .padding(.horizontal, 8).padding(.vertical, 5)
                .frame(width: 244)
                .background(.quaternary, in: RoundedRectangle(cornerRadius: 7))
            }.padding(14)
            Divider()
            HStack(spacing: 0) {
                List(matches, selection: $selected) { command in
                    Text(command.id).font(.body.monospaced()).tag(command.id)
                }
                .frame(width: 160)
                Divider()
                ScrollView {
                    VStack(alignment: .leading, spacing: 12) {
                        if let entry {
                            Text("kobo \(entry.id)").font(.title2.monospaced())
                            Text(help.isEmpty ? entry.summary : help)
                                .font(.callout.monospaced()).textSelection(.enabled)
                                .fixedSize(horizontal: false, vertical: true)
                        } else if !problem.isEmpty {
                            Text(problem)
                        } else if commands.isEmpty {
                            ProgressView().controlSize(.small)
                        } else {
                            Text("No matching commands").font(.headline)
                            Button("Clear Search") { query = ""; searchFocused = true }
                        }
                    }.frame(maxWidth: .infinity, alignment: .leading).padding(18)
                }
                .id(entry?.id)
            }
            Divider()
            HStack {
                if let entry {
                    if let panel = panel(for: entry.id), store.panelApps.contains(panel) {
                        Button("Open \(panel.title)") { desk.showCommands = false; store.panel = panel }
                    } else if let place = place(for: entry.id) {
                        Button("Open \(place.title)") {
                            desk.showCommands = false
                            store.panel = nil
                            store.place = place
                        }
                    }
                    Button("Copy Command") {
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(TerminalWindow.quoted(executable.path) + " " + entry.id + " ", forType: .string)
                    }
                    .help("Copy the path and command name. Add arguments in Terminal before pressing Return.")
                    Button("Open in Terminal…") {
                        do { try TerminalWindow.prompt(launcher: executable.path, command: entry.id) }
                        catch { problem = "Couldn’t open Terminal. Copy the command and paste it into Terminal." }
                    }
                    .help("Show usage and enter arguments in Terminal. Nothing runs until you press Return.")
                }
                Spacer()
                Button("Done") { desk.showCommands = false }.keyboardShortcut(.cancelAction)
            }.padding(12)
        }
        .frame(width: 740, height: 490)
        .task {
            searchFocused = true
            do {
                commands = CommandGuide.parse(try await CommandGuide.help(at: executable))
                if commands.isEmpty { problem = "This version of kobo has no command reference." }
                selected = commands.first?.id
            } catch { problem = "Couldn’t read help from \(executable.path)." }
        }
        .onChange(of: query) { _ in selected = entry?.id }
        .task(id: entry?.id) {
            help = ""
            guard let entry else { return }
            let text = try? await CommandGuide.help(at: executable, for: entry)
            if !Task.isCancelled { help = text ?? entry.summary }
        }
        .alert("Terminal unavailable", isPresented: Binding(get: { !commands.isEmpty && !problem.isEmpty },
                                                            set: { if !$0 { problem = "" } })) {
            Button("OK") { problem = "" }
        } message: { Text(problem) }
    }

    private func place(for command: String) -> Place? {
        switch command {
        case "apps", "connect": .apps
        case "send", "clip", "queue": .send
        case "setup", "pair", "readers", "updates", "sleep", "appearance", "timezone",
             "wallpaper", "backup", "repair", "restore", "dict": .reader
        default: nil
        }
    }

    private func panel(for command: String) -> PanelApp? {
        switch command {
        case "stream": .paperterm
        case "sync": .syncthing
        default: PanelApp(rawValue: command)
        }
    }
}
