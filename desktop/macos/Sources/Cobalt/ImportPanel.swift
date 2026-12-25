import AppKit
import CobaltKit
import SwiftUI
import UniformTypeIdentifiers

struct ImportPanel: View {
    let target: ToolTarget
    @EnvironmentObject private var session: ToolSession
    @State private var file: URL?
    @State private var name = ""
    @State private var section = ""
    @State private var puzzles: PuzzleSizes?
    @State private var size = 0
    @State private var summary = ""
    @State private var cover: NSImage?
    @State private var replace = false
    @State private var confirming = false
    @State private var converter = false
    @State private var checkedOptions: [String]?
    @State private var hovering = false

    private var app: PanelApp { target.app }
    private var command: String { app == .feeds ? "feeds" : app.rawValue }
    private var formats: [String] {
        switch app {
        case .feeds: ["opml", "xml"]
        case .panels: ["cbz"]
        case .parser: ["z3", "z5", "z8", "zcode"]
        case .needles: ["pdf", "md", "txt"]
        default: ["jpg", "jpeg", "png"]
        }
    }
    private var replacement: String {
        switch app {
        case .panels: "Replace comics waiting for import"
        case .needles: "Replace all patterns"
        case .nonograms: "Replace all photo puzzles"
        default: "Replace the matching story"
        }
    }
    private var options: [String] {
        if app == .nonograms { return ["--name", name, "--size", String(size)] }
        guard app == .needles else { return [] }
        return (name.isEmpty ? [] : ["--title", name]) + (section.isEmpty ? [] : ["--section", section])
    }

    var body: some View {
        Sections {
            Section("On This Mac".cobaltText) {
                if let file {
                    ToolFileRow(label: "File", file: file, action: choose)
                } else {
                    VStack(spacing: 10) {
                        Image(systemName: "arrow.down.doc").font(.title).foregroundStyle(.secondary)
                            .accessibilityHidden(true)
                        Text("Drop a file here".cobaltText).font(.headline)
                        Text(formats.joined(separator: ", ").uppercased()).foregroundStyle(.secondary)
                        Button("Choose File…".cobaltText, action: choose).buttonStyle(.borderedProminent)
                    }
                    .padding(.vertical, 18).frame(maxWidth: .infinity)
                    .background(hovering ? Color.accentColor.opacity(0.1) : .clear, in: RoundedRectangle(cornerRadius: 8))
                    .dropDestination(for: URL.self) { urls, _ in
                        guard urls.count == 1, let url = urls.first, url.isFileURL, session.active == nil else { return false }
                        select(url)
                        return true
                    } isTargeted: { hovering = $0 }
                }
                if app == .needles, let file {
                    TextField("Pattern title".cobaltText, text: $name)
                    TextField("Section".cobaltText, text: $section, prompt: Text("Optional heading".cobaltText))
                    HStack {
                        Button("Update Preview".cobaltText) { preview(file) }
                        Button("Save Markdown…".cobaltText) {
                            guard let out = saveToolFile("Pattern.md") else { return }
                            session.submit(target, "Preparing pattern…", ToolCommand(["needles", "prepare", file.path] + options + ["--out", out.path]),
                                           success: "Pattern saved.", show: out)
                        }
                    }
                }
                if app == .nonograms, let puzzles {
                    TextField("Puzzle name".cobaltText, text: $name)
                    Picker("Grid".cobaltText, selection: $size) {
                        ForEach(puzzles.sizes, id: \.self) { side in Text("\(side) × \(side)").tag(side) }
                    }
                    if let index = puzzles.sizes.firstIndex(of: size), puzzles.grids.indices.contains(index) {
                        PuzzlePreview(side: size, cells: puzzles.grids[index])
                    }
                }
                if let cover {
                    Image(nsImage: cover).resizable().scaledToFit().frame(maxHeight: 195).accessibilityLabel("Comic cover".cobaltText)
                }
                if !summary.isEmpty {
                    Text(summary).fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                }
                if let file {
                    if app != .feeds { Toggle(replacement, isOn: $replace) }
                    HStack {
                        Spacer()
                        Button(replace ? "Review and Send…".cobaltText : InterfaceLanguage.format("Send to {0}", "\(target.reader)")) {
                            if replace { confirming = true } else { send(file) }
                        }.buttonStyle(.borderedProminent)
                            .disabled(checkedOptions == nil || (app == .needles && checkedOptions != options)
                                      || (app == .nonograms && (size == 0 || name.isEmpty || name.count > 48)))
                            .confirmationDialog(InterfaceLanguage.format("{0} on {1}?", "\(replacement)", "\(target.reader)"), isPresented: $confirming) {
                                Button("Replace and Send".cobaltText, role: .destructive) { send(file) }
                            } message: {
                                Text(app == .parser ? "Other stories will stay on your Kobo." :
                                     app == .panels ? "Other comics waiting for import will be removed. Your library won’t change.".cobaltText :
                                     "Only this item will remain. This can’t be undone.".cobaltText)
                            }
                    }
                }
            }
            if app == .needles {
                Section("PDF Converter".cobaltText) {
                    HStack {
                        Button("Check Installation".cobaltText) { session.submit(target, "Checking converter…", ToolCommand(["needles", "converter", "status"])) }
                        Button("Install…".cobaltText) { converter = true }
                    }.confirmationDialog("Install the PDF converter on this Mac?", isPresented: $converter) {
                        Button("Install".cobaltText) { session.submit(target, "Installing converter…", ToolCommand(["needles", "converter", "install"])) }
                    }
                }
            }
        }
    }

    private func choose() {
        let types = formats.compactMap { UTType(filenameExtension: $0) }
        if let url = chooseFiles(types, many: false).first { select(url) }
    }

    private func select(_ url: URL) {
        file = url
        name = String(url.deletingPathExtension().lastPathComponent.prefix(48))
        section = ""
        replace = false
        preview(url)
    }

    private func send(_ file: URL) {
        let args = [command, "push", file.path] + options + (replace ? ["--replace"] : [])
        let done = app == .feeds ? InterfaceLanguage.format("Sent to {0}. Open Feeds and choose Import OPML.", "\(target.reader)") : InterfaceLanguage.format("Sent to {0}.", "\(target.reader)")
        session.submit(target, InterfaceLanguage.format("Sending to {0}…", "\(target.reader)"), ToolCommand(args, reader: target.reader), success: done)
    }

    private func preview(_ url: URL) {
        checkedOptions = nil
        summary = ""
        cover = nil
        puzzles = nil
        size = 0
        session.perform(target, InterfaceLanguage.format("Checking {0}…", "\(url.lastPathComponent)")) {
            let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            defer { try? FileManager.default.removeItem(at: folder) }
            switch app {
            case .nonograms:
                let data = try await ToolCommand(["nonograms", "preview", url.path, "--out", folder.path, "--json"]).run()
                let options: PuzzleSizes = try ToolCommand.decode(data, for: "nonograms preview")
                puzzles = options
                size = options.sizes.min(by: { abs($0 - 9) < abs($1 - 9) }) ?? 0
            case .panels:
                _ = try await ToolCommand(["panels", "preview", url.path, "--out", folder.path]).run()
                cover = NSImage(data: try Data(contentsOf: folder.appendingPathComponent("cover.png")))
                summary = try await inspect(["panels", "inspect", url.path])
            case .needles: summary = try await inspect(["needles", "preview", url.path] + options)
            case .parser: summary = try await inspect(["parser", "inspect", url.path])
            default: summary = try await inspect(["feeds", "check", url.path])
            }
            checkedOptions = options
            return ("Ready to send.", nil)
        }
    }

    private func inspect(_ words: [String]) async throws -> String {
        let output = try await ToolCommand(words).run()
        return String(String(decoding: output, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines).prefix(1500))
    }
}

private struct PuzzlePreview: View {
    let side: Int
    let cells: [Bool]
    var body: some View {
        Canvas { context, bounds in
            let step = bounds.width / CGFloat(max(1, side))
            for (index, filled) in cells.enumerated() where filled && side > 0 {
                let rect = CGRect(x: CGFloat(index % side) * step, y: CGFloat(index / side) * step, width: step, height: step)
                context.fill(Path(rect.insetBy(dx: 0.4, dy: 0.4)), with: .color(.primary))
            }
        }.frame(width: 184, height: 184).frame(maxWidth: .infinity).padding(.vertical, 8)
            .accessibilityLabel(InterfaceLanguage.format("Solution preview, {0} rows and columns", "\(side)"))
    }
}
