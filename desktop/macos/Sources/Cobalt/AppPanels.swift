import AppKit
import CobaltKit
import ImageIO
import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

/// Reader operations use the same local kobo command as Terminal. The
/// existing server handles long transfers. Private input stays on the Mac.
struct AppPanel: View {
    @EnvironmentObject private var store: Companion
    @EnvironmentObject private var session: ToolSession
    var app: PanelApp

    var body: some View {
        Page {
            ToolHeader(app: app)
            let target = ToolTarget(app: app, reader: store.panelReader ?? "")
            ToolFeedback(target: target)
            Group {
                switch app {
                case .frame: FramePanel()
                case .musicstand: MusicStandPanel()
                case .vault: VaultPanel()
                case .flashcards: FlashcardsPanel()
                case .birds: BirdsPanel()
                case .paperterm: PapertermPanel()
                case .syncthing: SyncPanel()
                default: ReaderTool(app: app)
                }
            }
            .environment(\.panelApp, app)
            .disabled(session.active != nil)
            if [.frame, .vault, .flashcards, .birds, .syncthing].contains(app) {
                LibraryActions(target: target)
                    .disabled(session.active != nil || store.panels.job?.running == true || store.send.job?.running == true)
            }
        }
        .navigationTitle(app.title.cobaltText)
        .toolbar {
            if store.sendableReaders.count > 1 {
                Picker("Reader".cobaltText, selection: Binding(get: { store.panelReader ?? "" }, set: { name in
                    store.sendTo(reader: name)
                    store.settlePanels()
                })) {
                    ForEach(store.sendableReaders, id: \.self) { Text($0).tag($0) }
                }.pickerStyle(.menu)
            }
        }
    }
}

private struct ToolHeader: View {
    var app: PanelApp

    private var introduction: (title: String, detail: String) {
        switch app {
        case .mirror:
            return ("Screen mirroring", "Articles, documents and PDFs open on this Mac appear on your Kobo as pages.")
        case .frame:
            return ("Photo albums", "Create an album and choose how photos fit your Kobo’s screen.")
        case .musicstand:
            return ("Sheet music", "Add a PDF or images of sheet music, or turn a recording into a score.")
        case .stash:
            return ("Web Clipper articles", "Choose the folder where Obsidian Web Clipper saves articles on this Mac.")
        case .vault:
            return ("Markdown notes", "Preview and send Markdown files from a folder on this Mac.")
        case .flashcards:
            return ("Study decks", "Find a shared Anki deck or import one from this Mac.")
        case .birds:
            return ("Bird sightings", "Connect to a bird station to display its latest collage on your Kobo.")
        case .paperterm:
            return ("Terminal session", "Start a session here, then open Paperterm on your Kobo.")
        case .syncthing:
            return ("Folder sync", "Choose which folders to share with your Kobo, then turn on Sync.")
        case .sidekick: return ("Connect this Mac", "Pair your Kobo and answer requests from your coding tools.")
        case .deck: return ("Control this Mac", "Choose what happens on your Mac when you tap a pad on your Kobo.")
        case .fieldbook: return ("Bird checklists", "Make a field pack from a species list or save a checklist from your Kobo.")
        case .nonograms: return ("Photo puzzles", "Choose a picture to see which puzzle sizes you can solve without guessing.")
        case .needles: return ("Knitting patterns", "Preview a pattern and send it to Needles.")
        case .feeds: return ("Feed subscriptions", "Choose an OPML file exported from your feed reader.")
        case .panels: return ("Comics", "Check the pages and cover of a CBZ comic before sending it.")
        case .parser: return ("Interactive fiction", "Check whether a story plays in Parser before sending it.")
        case .readlater: return ("Sign in to Wallabag", "Find your client ID and secret in Wallabag under Settings → API clients.")
        case .access: return ("App access", "Manage the keys and trusted certificates stored on your Kobo.")
        case .receive: return ("Save a copy on this Mac", "Sync your Draft library or receive a copy prepared on your Kobo. Originals stay on your reader.")
        }
    }

    var body: some View {
        let intro = introduction
        HStack(spacing: 16) {
            Image(systemName: app.symbol)
                .font(.system(size: 29, weight: .light))
                .foregroundStyle(.secondary)
                .frame(width: 40)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 4) {
                Text(intro.title.cobaltText).font(Faces.reader(23)).accessibilityAddTraits(.isHeader)
                Text(intro.detail.cobaltText)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, Metrics.margin)
        .padding(.top, 26)
        .padding(.bottom, 4)
    }
}

private struct PanelAppKey: EnvironmentKey {
    static let defaultValue: PanelApp = .frame
}

extension EnvironmentValues {
    var panelApp: PanelApp {
        get { self[PanelAppKey.self] }
        set { self[PanelAppKey.self] = newValue }
    }
}

// MARK: - Shared rows

/// The job a panel started, as one row: going, done with what the command
/// said last, or stopped with why.
struct PanelJobRow: View {
    @EnvironmentObject private var store: Companion
    var forSettings = false
    /// Music Stand has two places that start jobs; each row shows its own.
    var forListening = false
    var forBackup = false
    @Environment(\.panelApp) private var app

    private var job: FollowedJob? {
        guard let job = store.panels.job else { return nil }
        if forSettings { return store.panels.jobForSettings ? job : nil }
        if forBackup { return store.panels.jobForBackup ? job : nil }
        guard store.panels.jobForListening == forListening else { return nil }
        return store.panels.jobFor == app ? job : nil
    }

    var body: some View {
        if let job {
            if job.running {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text(job.title.cobaltText)
                    Spacer(minLength: 8)
                    Elapsed(Said.elapsed(store.clock.timeIntervalSince(job.began)))
                }
            } else if job.ok == true {
                // A send kept for a reader that did not answer says so in
                // the words Send to Kobo uses, not the command's own advice
                // on sending the queue from a terminal.
                Notice(Advice.keptWaiting(job.text) ?? lastLine(job.text) ?? "Done.", kind: .done) {
                    Button("OK") { store.dismissPanelJob() }
                }
            } else {
                Notice(InterfaceLanguage.format("{0} failed.", "\(job.title)"), detail: job.whyFailed, kind: .caution) {
                    Button("OK") { store.dismissPanelJob() }
                }
            }
        }
    }

    /// The command's own last sentence, which is what it says it did.
    private func lastLine(_ text: String) -> String? {
        text.split(separator: "\n").map { $0.trimmingCharacters(in: .whitespaces) }.last { !$0.isEmpty }
    }
}

/// When a reading was made, and a way to make it again.
struct ReadAtRow<Value: Equatable & Sendable>: View {
    @EnvironmentObject private var store: Companion
    var reading: Reading<Value>
    var again: () async -> Void

    private func readAt(_ at: Date) -> String {
        let seconds = store.clock.timeIntervalSince(at)
        return seconds < 60 ? "Updated just now".cobaltText : InterfaceLanguage.format("Updated {0} ago", "\(Said.elapsed(seconds))")
    }

    var body: some View {
        if !reading.busy, !reading.problem.isEmpty {
            let last = reading.at.map {
                InterfaceLanguage.format("Last updated {0}", InterfaceLanguage.timestamp($0))
            } ?? ""
            Notice(reading.problem, detail: last, kind: .caution) {
                Button("Try Again".cobaltText) { Task { await again() } }
            }
        } else {
            HStack(spacing: 8) {
                if reading.busy {
                    ProgressView().controlSize(.small)
                    Text(reading.at == nil ? "Loading…".cobaltText : "Refreshing…".cobaltText)
                } else if let at = reading.at {
                    Text(readAt(at))
                }
                Spacer(minLength: 8)
                if !reading.busy {
                    Button {
                        Task { await again() }
                    } label: {
                        Label("Refresh".cobaltText, systemImage: "arrow.clockwise")
                    }
                    .buttonStyle(.borderless)
                    .fixedSize()
                }
            }
            .font(.callout)
            .foregroundStyle(.secondary)
        }
    }
}

/// The reason something could not be read or changed, when there is one.
struct ProblemRow: View {
    var text: String

    var body: some View {
        if !text.isEmpty {
            Notice(text, kind: .caution)
        }
    }
}

/// Files chosen in an open panel, or nothing when it was cancelled.
@MainActor
func chooseFiles(_ types: [UTType], many: Bool = true, folders: Bool = false, prompt: String = "Choose") -> [URL] {
    let panel = NSOpenPanel()
    panel.allowedContentTypes = types
    panel.allowsMultipleSelection = many
    panel.canChooseDirectories = folders
    panel.canChooseFiles = !folders
    panel.prompt = prompt.cobaltText
    return panel.runModal() == .OK ? panel.urls : []
}

/// Copies files into a folder, keeping their names and numbering any that
/// would land on a name already taken.
func copy(_ files: [URL], into folder: URL) throws {
    let manager = FileManager.default
    for file in files {
        var target = folder.appendingPathComponent(file.lastPathComponent)
        var number = 2
        while manager.fileExists(atPath: target.path) {
            let stem = file.deletingPathExtension().lastPathComponent
            target = folder.appendingPathComponent("\(stem) \(number)").appendingPathExtension(file.pathExtension)
            number += 1
        }
        try manager.copyItem(at: file, to: target)
    }
}

/// Writes photos chosen in the Photos picker out as files Frame can read.
///
/// A JPEG or PNG is written as it came. Anything else, such as the HEIC an
/// iPhone takes, is written as a JPEG with its metadata kept, because the
/// date the camera took it is what Frame sorts and labels by.
enum PhotoExport {
    static func write(_ items: [PhotosPickerItem], into folder: URL) async throws {
        for (index, item) in items.enumerated() {
            guard let data = try await item.loadTransferable(type: Data.self) else { continue }
            try write(data, number: index + 1, into: folder)
        }
    }

    static func write(_ data: Data, number: Int, into folder: URL) throws {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
              let type = CGImageSourceGetType(source) as String? else { return }
        let stem = name(of: source) ?? "Photo \(number)"
        if type == UTType.jpeg.identifier || type == UTType.png.identifier {
            let ending = type == UTType.png.identifier ? "png" : "jpg"
            try data.write(to: unique(stem, ending, in: folder))
            return
        }
        let target = unique(stem, "jpg", in: folder)
        guard let destination = CGImageDestinationCreateWithURL(target as CFURL, UTType.jpeg.identifier as CFString, 1, nil) else { return }
        CGImageDestinationAddImageFromSource(destination, source, 0, [kCGImageDestinationLossyCompressionQuality: 0.92] as CFDictionary)
        CGImageDestinationFinalize(destination)
    }

    /// The date and time the camera took it, as a file name.
    private static func name(of source: CGImageSource) -> String? {
        let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any]
        let exif = properties?[kCGImagePropertyExifDictionary] as? [CFString: Any]
        guard let taken = exif?[kCGImagePropertyExifDateTimeOriginal] as? String else { return nil }
        // "2024:08:12 18:04:33" as "2024-08-12 18.04.33".
        let parts = taken.split(separator: " ")
        guard parts.count == 2 else { return nil }
        return parts[0].replacingOccurrences(of: ":", with: "-") + " " + parts[1].replacingOccurrences(of: ":", with: ".")
    }

    private static func unique(_ stem: String, _ ending: String, in folder: URL) -> URL {
        var target = folder.appendingPathComponent(stem).appendingPathExtension(ending)
        var number = 2
        while FileManager.default.fileExists(atPath: target.path) {
            target = folder.appendingPathComponent("\(stem) \(number)").appendingPathExtension(ending)
            number += 1
        }
        return target
    }
}

// MARK: - Frame

private struct FramePanel: View {
    @EnvironmentObject private var store: Companion
    @EnvironmentObject private var session: ToolSession
    @State private var photos: [PhotosPickerItem] = []
    @State private var files: [URL] = []
    @State private var album = ""
    @State private var fit = "crop"
    @State private var replace = false
    /// Set while the owner is asked to agree to a send that replaces what
    /// the reader holds, the one send that takes photos off it.
    @State private var confirmingReplace = false
    @State private var askingReader = false

    private var chosen: Int { photos.count + files.count }
    private var busy: Bool { store.panels.job?.running == true }

    var body: some View {
        Sections {
            Section("Add Photos".cobaltText) {
                HStack(spacing: 8) {
                    PhotosPicker(selection: $photos, maxSelectionCount: 200, matching: .images, photoLibrary: .shared()) {
                        Label("Choose from Photos…".cobaltText, systemImage: "photo.on.rectangle")
                    }
                    .buttonStyle(.borderedProminent)
                    Button {
                        files = chooseFiles([.image], folders: false)
                    } label: {
                        Label("Choose Files…".cobaltText, systemImage: "folder")
                    }
                    Spacer(minLength: 0)
                }
                .controlSize(.large)
                .disabled(busy)
                if chosen > 0 {
                    LabeledContent("Selected".cobaltText, value: chosen == 1 ? "1 photo" : InterfaceLanguage.format("{0} photos", "\(chosen)"))
                    TextField("Album".cobaltText, text: $album, prompt: Text(today))
                    Picker("Scaling".cobaltText, selection: $fit) {
                        Text("Fill Screen".cobaltText).tag("crop")
                        Text("Fit to Screen".cobaltText).tag("pad")
                    }
                    .pickerStyle(.segmented)
                    Toggle("Replace all photos on your Kobo".cobaltText, isOn: $replace)
                    HStack {
                        Button("Preview Changes".cobaltText) { preview() }
                        Spacer(minLength: 0)
                        Button("Cancel".cobaltText) { reset() }
                        Button(chosen == 1 ? "Send 1 Photo".cobaltText : InterfaceLanguage.format("Send {0} Photos", "\(chosen)")) {
                            if store.sendableReaders.count > 1 {
                                askingReader = true
                            } else if replace {
                                confirmingReplace = true
                            } else {
                                send()
                            }
                        }
                        .buttonStyle(.borderedProminent)
                        .keyboardShortcut(.defaultAction)
                    }
                    .disabled(busy)
                    // With several readers saved, which one is asked with
                    // the replacing in the same question, so the owner
                    // answers once.
                    .whichKobo(
                        asking: $askingReader,
                        title: replace ? "Replace the photos on which Kobo?" : WhichKobo.sendTitle,
                        message: replace ? Self.replacing(nil) : nil,
                        destructive: replace
                    ) { reader in send(to: reader) }
                    .confirmationDialog("Replace the photos on your Kobo?", isPresented: $confirmingReplace) {
                        Button("Replace".cobaltText, role: .destructive) { send() }
                        Button("Cancel".cobaltText, role: .cancel) {}
                    } message: {
                        Text(Self.replacing(store.panels.frame.value?.photos.count))
                    }
                }
                PanelJobRow()
                ProblemRow(text: store.panels.problem)
            }
            FrameShelfSection()
        }
        .task(id: store.panels.reader) { await store.loadFrame() }
    }

    private func reset() {
        photos = []
        files = []
        album = ""
        replace = false
    }

    /// What a replacing send takes off the reader, counted when the
    /// panel knows what is there.
    static func replacing(_ onReader: Int?) -> String {
        switch onReader {
        case .some(1): return "This replaces the current photo with your selection."
        case .some(let count) where count > 1: return InterfaceLanguage.format("Only the photos you’re sending will remain. Your Kobo currently has {0} photos.", "\(count)")
        default: return "Only the photos you’re sending will remain on your Kobo."
        }
    }

    /// The album photos go into when none is named: the day they were
    /// sent, so each sending stays together on the reader.
    private var today: String {
        store.clock.formatted(.dateTime.day().month(.wide).year().locale(InterfaceLanguage.locale))
    }

    private func preview() {
        let items = photos
        let urls = files
        let typed = album.trimmingCharacters(in: .whitespaces)
        let options = ["--fit", fit, "--album", typed.isEmpty ? today : typed] + (replace ? ["--replace"] : [])
        session.previewChanges(.frame, reader: store.panels.reader, options: options) { folder in
            try copy(urls, into: folder)
            try await PhotoExport.write(items, into: folder)
            return [folder.path]
        }
    }

    private func send(to reader: String? = nil) {
        let items = photos
        let urls = files
        let typed = album.trimmingCharacters(in: .whitespaces)
        let options = PushOptions(fit: fit, album: typed.isEmpty ? today : typed, replace: replace)
        reset()
        Task {
            await store.push(.frame, server: "frame", options: options, to: reader) { folder in
                try copy(urls, into: folder)
                try await PhotoExport.write(items, into: folder)
            }
        }
    }
}

/// What Frame holds on the reader: its photos, album by album, as small
/// pictures that can be chosen and deleted.
///
/// While the reader is asleep it shows what Frame held when it was last
/// read, and the row under it says when that was.
private struct FrameShelfSection: View {
    @EnvironmentObject private var store: Companion
    @State private var selection: Set<String> = []
    @State private var confirmingDelete = false

    private let columns = [GridItem(.adaptive(minimum: 92, maximum: 104), spacing: 10)]
    private var changing: Bool { store.panels.changing != nil }

    var body: some View {
        Section {
            if let shelf = store.panels.frame.value {
                if shelf.photos.isEmpty, store.panels.frame.problem.isEmpty, !store.panels.frame.busy {
                    Text("No photos on your Kobo yet.".cobaltText).foregroundStyle(.secondary)
                }
                ForEach(shelf.albums, id: \.name) { album in
                    VStack(alignment: .leading, spacing: 8) {
                        LabeledContent(album.name, value: album.photos.count == 1 ? "1 photo" : InterfaceLanguage.format("{0} photos", "\(album.photos.count)"))
                        LazyVGrid(columns: columns, alignment: .leading, spacing: 12) {
                            ForEach(album.photos) { photo in
                                FrameTile(photo: photo, data: store.panels.thumbnails[photo.id], selected: selection.contains(photo.id)) {
                                    if selection.contains(photo.id) { selection.remove(photo.id) } else { selection.insert(photo.id) }
                                }
                                .contextMenu {
                                    Button(selection.contains(photo.id) && selection.count > 1 ? InterfaceLanguage.format("Delete {0} Photos…", "\(selection.count)") : "Delete…".cobaltText) {
                                        if !selection.contains(photo.id) { selection = [photo.id] }
                                        confirmingDelete = true
                                    }
                                }
                                .task { await store.loadThumbnail(photo) }
                            }
                        }
                    }
                    .padding(.vertical, 4)
                }
                if !selection.isEmpty {
                    HStack {
                        Text(selection.count == 1 ? "1 photo selected".cobaltText : InterfaceLanguage.format("{0} photos selected", "\(selection.count)"))
                            .foregroundStyle(.secondary)
                        Spacer(minLength: 8)
                        Button("Deselect All".cobaltText) { selection = [] }
                        Button(selection.count == 1 ? "Delete 1 Photo…".cobaltText : InterfaceLanguage.format("Delete {0} Photos…", "\(selection.count)")) { confirmingDelete = true }
                    }
                    .disabled(changing)
                }
            }
            if let waiting = store.panels.frameWaiting {
                Text(InterfaceLanguage.format("{0} is queued in Send to Kobo until your Kobo reconnects.", "\(waiting)"))
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            ReadAtRow(reading: store.panels.frame) { await store.loadFrame() }
        } header: {
            Text("On Your Kobo".cobaltText)
        }
        .confirmationDialog(selection.count == 1 ? "Delete 1 photo from your Kobo?" : InterfaceLanguage.format("Delete {0} photos from your Kobo?", "\(selection.count)"), isPresented: $confirmingDelete) {
            Button("Delete".cobaltText, role: .destructive) {
                let chosen = Array(selection)
                Task { await store.removeFramePhotos(chosen) }
            }
            Button("Cancel".cobaltText, role: .cancel) {}
        }
        .onChange(of: store.panels.frame.value) { shelf in
            // A photo that is gone, by this change or another, is no
            // longer chosen.
            let ids = Set(shelf?.photos.map(\.id) ?? [])
            selection.formIntersection(ids)
        }
        .onChange(of: store.panels.reader) { _ in selection = [] }
    }
}

/// One photo on the reader, in the shape of the reader's screen, ringed
/// in the accent colour while it is chosen, as a sleep picture is.
private struct FrameTile: View {
    var photo: FramePhoto
    var data: Data?
    var selected: Bool
    var toggle: () -> Void

    var body: some View {
        Button(action: toggle) {
            VStack(spacing: 4) {
                ZStack {
                    RoundedRectangle(cornerRadius: 6)
                        .fill(Color(nsColor: .controlBackgroundColor))
                    if let data, let image = NSImage(data: data) {
                        Image(nsImage: image)
                            .resizable()
                            .scaledToFill()
                    } else {
                        Image(systemName: "photo")
                            .font(.title3)
                            .foregroundStyle(.secondary)
                    }
                }
                .frame(width: 84, height: 112)
                .clipShape(RoundedRectangle(cornerRadius: 6))
                .animation(.easeOut(duration: 0.2), value: data != nil)
                .overlay {
                    RoundedRectangle(cornerRadius: 6)
                        .strokeBorder(selected ? Color.accentColor : Color.secondary.opacity(0.3), lineWidth: selected ? 3 : 1)
                }
                Text(taken)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .frame(width: 92)
            }
        }
        .buttonStyle(.plain)
        .help((photo.name as NSString).deletingPathExtension)
        .accessibilityLabel((photo.name as NSString).deletingPathExtension)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private var taken: String {
        guard let seconds = photo.taken, seconds > 0 else { return " " }
        return Date(timeIntervalSince1970: TimeInterval(seconds)).formatted(.dateTime.day().month(.abbreviated).year(.twoDigits).locale(InterfaceLanguage.locale))
    }
}

// MARK: - Music Stand

private struct MusicStandPanel: View {
    @EnvironmentObject private var store: Companion
    @EnvironmentObject private var session: ToolSession
    @State private var files: [URL] = []
    @State private var title = ""
    @State private var replace = false
    @State private var askingReader = false

    private var busy: Bool { store.panels.job?.running == true }
    @State private var confirmingReplace = false
    private let replaceWarning = "Scores on your Kobo that aren’t in this selection will be deleted."

    private var pages: [URL] { files.filter { $0.pathExtension.lowercased() != "pdf" } }

    var body: some View {
        Sections {
            Section("Add Scores".cobaltText) {
                HStack {
                    Button("Choose Sheet Music…".cobaltText) {
                        files = chooseFiles([.pdf, .png, .jpeg])
                    }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.large)
                    .disabled(busy)
                    Spacer(minLength: 0)
                }
                if !files.isEmpty {
                    LabeledContent("Chosen".cobaltText, value: summary)
                    if !pages.isEmpty {
                        TextField("Title".cobaltText, text: $title, prompt: Text("Required for images".cobaltText))
                    }
                    Toggle("Replace all scores on your Kobo".cobaltText, isOn: $replace)
                    HStack {
                        Button("Preview Changes".cobaltText) { preview() }
                        .disabled(!pages.isEmpty && cleanTitle.isEmpty)
                        Spacer(minLength: 0)
                        Button("Cancel".cobaltText) { reset() }
                        Button(replace ? "Review and Send…".cobaltText : "Send Scores".cobaltText) {
                            if store.sendableReaders.count > 1 { askingReader = true }
                            else if replace { confirmingReplace = true }
                            else { send() }
                        }
                        .buttonStyle(.borderedProminent)
                        .keyboardShortcut(.defaultAction)
                        .disabled(!pages.isEmpty && cleanTitle.isEmpty)
                    }
                    .disabled(busy)
                    .whichKobo(asking: $askingReader, title: replace ? "Replace scores on which Kobo?" : WhichKobo.sendTitle,
                               message: replace ? replaceWarning : nil, destructive: replace) { reader in send(to: reader) }
                    .confirmationDialog("Replace all scores on your Kobo?", isPresented: $confirmingReplace) {
                        Button("Replace Scores".cobaltText, role: .destructive) { send() }
                        Button("Cancel".cobaltText, role: .cancel) {}
                    } message: { Text(replaceWarning) }
                }
                PanelJobRow()
                ProblemRow(text: store.panels.problem)
            }
            ListenSection()
            Section("On Your Kobo".cobaltText) {
                if let shelf = store.panels.scores.value {
                    if shelf.scores.isEmpty, store.panels.scores.problem.isEmpty, !store.panels.scores.busy {
                        Text("No scores on your Kobo yet.".cobaltText).foregroundStyle(.secondary)
                    }
                    ForEach(shelf.scores) { score in
                        LabeledContent(score.title, value: score.pages == 1 ? "1 page".cobaltText : InterfaceLanguage.format("{0} pages", "\(score.pages)"))
                            .contextMenu {
                                Button("Remove from Music Stand".cobaltText) {
                                    Task { await store.changeReader("musicstand.rm", to: score.id) }
                                }
                            }
                    }
                    ForEach(shelf.failures, id: \.input) { failure in
                        Notice(InterfaceLanguage.format("Couldn’t open {0}.", "\(failure.input)"), detail: failure.reason, kind: .caution)
                    }
                }
                ReadAtRow(reading: store.panels.scores) { await store.loadScores() }
            }
        }
        .task(id: store.panels.reader) { await store.loadScores() }
    }

    private var summary: String {
        let pdfs = files.count - pages.count
        var parts: [String] = []
        if pdfs > 0 { parts.append(pdfs == 1 ? "1 PDF" : InterfaceLanguage.format("{0} PDFs", "\(pdfs)")) }
        if !pages.isEmpty { parts.append(pages.count == 1 ? "1 page picture" : InterfaceLanguage.format("{0} page pictures", "\(pages.count)")) }
        return parts.joined(separator: ", ")
    }

    /// The title the page pictures are kept under: a folder name, so
    /// nothing a folder name cannot hold.
    private var cleanTitle: String {
        title.trimmingCharacters(in: .whitespaces)
            .replacingOccurrences(of: "/", with: "-")
            .replacingOccurrences(of: ":", with: "-")
            .trimmingCharacters(in: CharacterSet(charactersIn: "."))
    }

    private func reset() {
        files = []
        title = ""
        replace = false
    }

    private func preview() {
        let pdfs = files.filter { $0.pathExtension.lowercased() == "pdf" }
        let pictures = pages
        let name = cleanTitle
        session.previewChanges(.musicstand, reader: store.panels.reader, options: replace ? ["--replace"] : []) { folder in
            var scores = pdfs.map(\.path)
            if !pictures.isEmpty {
                let score = folder.appendingPathComponent(name, isDirectory: true)
                try FileManager.default.createDirectory(at: score, withIntermediateDirectories: true)
                try copy(pictures, into: score)
                scores.append(score.path)
            }
            return scores
        }
    }

    private func send(to reader: String? = nil) {
        let pdfs = files.filter { $0.pathExtension.lowercased() == "pdf" }
        let pictures = pages
        let name = cleanTitle
        let options = PushOptions(replace: replace)
        reset()
        Task {
            await store.push(.musicstand, server: "musicstand", options: options, to: reader) { folder in
                try copy(pdfs, into: folder)
                if !pictures.isEmpty {
                    // Page pictures in one folder are one score, named
                    // after the folder.
                    let score = folder.appendingPathComponent(name, isDirectory: true)
                    try FileManager.default.createDirectory(at: score, withIntermediateDirectories: true)
                    try copy(pictures, into: score)
                }
            }
        }
    }
}

// MARK: - Vault

private struct VaultPanel: View {
    @EnvironmentObject private var store: Companion
    @State private var folder: String?
    @State private var leaveOut = ""
    @State private var replace = false
    @State private var askingReader = false

    @State private var confirmingDeletion = false

    private var busy: Bool { store.panels.job?.running == true }

    var body: some View {
        Sections {
            Section("Notes on This Mac".cobaltText) {
                if !store.panels.vaults.isEmpty {
                    Picker("Vault".cobaltText, selection: Binding(get: { folder ?? "" }, set: { choose($0.isEmpty ? nil : $0) })) {
                        if folder == nil { Text("Choose a vault".cobaltText).tag("") }
                        ForEach(store.panels.vaults) { vault in
                            Text(vault.name).tag(vault.path)
                        }
                        if let folder, !store.panels.vaults.contains(where: { $0.path == folder }) {
                            Text((folder as NSString).lastPathComponent).tag(folder)
                        }
                    }
                }
                if let folder {
                    HStack {
                        Label((folder as NSString).abbreviatingWithTildeInPath, systemImage: "folder")
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .help(folder)
                        Spacer(minLength: 8)
                        Button("Change Folder…".cobaltText, action: pickFolder)
                    }
                    TextField("Exclude folders".cobaltText, text: $leaveOut, prompt: Text("Names separated by commas".cobaltText))
                    Toggle("Delete notes on Kobo that are missing from this folder".cobaltText, isOn: $replace)
                    HStack {
                        Spacer(minLength: 0)
                        Button("Preview Changes".cobaltText) { send(plan: true) }
                        Button(replace ? "Review and Send…".cobaltText : "Send Notes".cobaltText) {
                            if store.sendableReaders.count > 1 { askingReader = true }
                            else if replace { confirmingDeletion = true }
                            else { send(plan: false) }
                        }
                        .buttonStyle(.borderedProminent)
                    }
                    .disabled(busy)
                    .whichKobo(asking: $askingReader, title: replace ? "Replace notes on which Kobo?" : WhichKobo.sendTitle,
                               message: replace ? removalWarning : nil, destructive: replace) { reader in
                        send(plan: false, to: reader)
                    }
                    .confirmationDialog("Send notes and delete missing notes?", isPresented: $confirmingDeletion) {
                        Button("Send and Delete".cobaltText, role: .destructive) { send(plan: false) }
                        Button("Cancel".cobaltText, role: .cancel) {}
                    } message: { Text(removalWarning) }
                } else {
                    Button("Choose Folder…".cobaltText, action: pickFolder)
                        .controlSize(.large)
                        .buttonStyle(.borderedProminent)
                }
                PanelJobRow()
                ProblemRow(text: store.panels.problem)
            }
            Section("On Your Kobo".cobaltText) {
                if let shelf = store.panels.notes.value {
                    if shelf.notes.isEmpty {
                        if store.panels.notes.problem.isEmpty, !store.panels.notes.busy {
                            Text("No notes on your Kobo yet.".cobaltText).foregroundStyle(.secondary)
                        }
                    } else {
                        LabeledContent("Notes".cobaltText, value: "\(shelf.notes.count)")
                        // Folder by folder only when there is more than one.
                        ForEach(shelf.folders.count > 1 ? shelf.folders : [], id: \.name) { folder in
                            LabeledContent(folder.name.isEmpty ? "Top Level".cobaltText : folder.name, value: "\(folder.count)")
                        }
                    }
                }
                ReadAtRow(reading: store.panels.notes) { await store.loadNotes() }
            }
        }
        .task(id: store.panels.reader) {
            replace = false
            folder = PanelMemory.notesFolder(of: store.panels.reader)
            await store.loadVaults()
            if folder == nil, let first = store.panels.vaults.first { choose(first.path) }
            await store.loadNotes()
        }
    }

    private var removalWarning: String {
        "Notes on the Kobo that aren’t in the selected folder will be deleted. Files on this Mac stay unchanged."
    }

    private func pickFolder() {
        if let picked = chooseFiles([.folder], many: false, folders: true).first {
            choose(picked.path)
        }
    }

    private func choose(_ path: String?) {
        replace = false
        folder = path
        PanelMemory.setNotesFolder(path, of: store.panels.reader)
    }

    private func send(plan: Bool, to reader: String? = nil) {
        guard let folder else { return }
        let exclude = leaveOut.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
        let options = PushOptions(replace: replace, exclude: exclude, plan: plan)
        Task { await store.pushNotes(folder: folder, options: options, to: reader) }
    }
}

// MARK: - Which Kobo

/// Asks which saved reader a send from a panel goes to.
///
/// Asked only when more than one reader is saved, before each send, with
/// the panel's own reader first. One saved reader is the answer already.
struct WhichKobo: ViewModifier {
    static let sendTitle = "Send to which Kobo?"

    @EnvironmentObject private var store: Companion
    @Binding var asking: Bool
    var title: String
    var message: String?
    var destructive: Bool
    var send: (String) -> Void

    func body(content: Content) -> some View {
        content.confirmationDialog(title, isPresented: $asking) {
            ForEach(store.sendableReaders, id: \.self) { name in
                Button(name, role: destructive ? .destructive : nil) { send(name) }
            }
            Button("Cancel".cobaltText, role: .cancel) {}
        } message: {
            if let message { Text(message) }
        }
    }
}

extension View {
    func whichKobo(asking: Binding<Bool>, title: String = WhichKobo.sendTitle, message: String? = nil, destructive: Bool = false, send: @escaping (String) -> Void) -> some View {
        modifier(WhichKobo(asking: asking, title: title, message: message, destructive: destructive, send: send))
    }
}

// MARK: - Flashcards

private struct FlashcardsPanel: View {
    @EnvironmentObject private var store: Companion
    @ObservedObject private var downloads = DeckWatch.shared
    @State private var search = ""

    private var sending: FollowedJob? {
        guard let job = store.send.job, store.send.jobFor == .file,
              Self.isDeck(job.title) else { return nil }
        return job
    }

    private static func isDeck(_ name: String) -> Bool {
        ["apkg", "colpkg"].contains((name as NSString).pathExtension.lowercased())
    }

    private var busy: Bool {
        if case .uploading = store.send.file { return true }
        if case .asking = store.send.file { return true }
        return store.send.job?.running == true
    }

    var body: some View {
        Sections {
            Section("Import from Anki".cobaltText) {
                HStack {
                    Button("Import Deck…".cobaltText) {
                        if let deck = chooseFiles(Self.decks, many: false).first {
                            Task { await store.offer(file: deck) }
                        }
                    }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.large)
                    .disabled(busy)
                    Text("Choose a deck (.apkg) or a collection (.colpkg).".cobaltText)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                ForEach(downloads.arrived, id: \.self) { deck in
                    LabeledContent(deck.lastPathComponent) {
                        HStack {
                            Button("Import".cobaltText) {
                                downloads.take(deck)
                                Task { await store.offer(file: deck) }
                            }
                            .disabled(busy)
                            Button("Ignore".cobaltText) { downloads.take(deck) }
                        }
                    }
                }
                if case .uploading(let name, let size, let sent) = store.send.file, Self.isDeck(name) {
                    ProgressView(InterfaceLanguage.format("Preparing {0}", "\(name)"), value: Double(sent), total: Double(max(size, 1)))
                }
                if case .asking(let upload, _) = store.send.file, upload.app?.name == "flashcards" {
                    Text(InterfaceLanguage.format("Sending {0} replaces every deck on your Kobo. Your review log is kept.", "\(upload.name)"))
                        .fixedSize(horizontal: false, vertical: true)
                    HStack {
                        Button("Cancel".cobaltText, role: .cancel) { store.cancelFile() }
                        Button("Replace All Decks".cobaltText, role: .destructive) { Task { await store.confirmFile() } }
                    }
                }
                if let job = sending {
                    if job.running {
                        HStack(spacing: 8) {
                            ProgressView().controlSize(.small)
                            Text(job.title.cobaltText)
                        }
                    } else if job.ok == true {
                        let result = job.text.split(separator: "\n").last { $0.hasPrefix("Flashcards: ") }
                        let summary = result.map { String($0.dropFirst("Flashcards: ".count)) }
                        Notice(summary ?? "Flashcards updated on your Kobo",
                               detail: "Open Flashcards, select your decks and tap Start review.",
                               kind: .done)
                        if let note = job.text.split(separator: "\n").last(where: { $0.hasPrefix("Study note: ") }) {
                            Text(String(note.dropFirst("Study note: ".count)))
                                .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        }
                    } else {
                        Notice(InterfaceLanguage.format("{0} failed.", "\(job.title)"), detail: job.whyFailed, kind: .caution)
                    }
                }
                if case .idle(let problem) = store.send.file, !problem.isEmpty {
                    Notice(problem, kind: .caution)
                }
            }
            Section("Find Decks".cobaltText) {
                HStack(spacing: 8) {
                    TextField("Search AnkiWeb".cobaltText, text: $search, prompt: Text("Search decks by topic".cobaltText))
                        .textFieldStyle(.roundedBorder)
                        .labelsHidden()
                        .onSubmit(find)
                    Button("Search AnkiWeb".cobaltText, action: find)
                }
                Text("Download a deck from AnkiWeb, then choose Import Deck.".cobaltText)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                Toggle("Suggest decks from Downloads".cobaltText, isOn: $downloads.on)
            }
        }
    }

    static let decks: [UTType] = ["apkg", "colpkg"].compactMap { UTType(filenameExtension: $0) }

    private func find() {
        var parts = URLComponents(string: "https://ankiweb.net/shared/decks")
        let words = search.trimmingCharacters(in: .whitespaces)
        if !words.isEmpty { parts?.queryItems = [URLQueryItem(name: "search", value: words)] }
        if let url = parts?.url { NSWorkspace.shared.open(url) }
    }
}

/// Decks that land in Downloads while the owner has asked to be offered
/// them. Only names ending .apkg or .colpkg that were not there when
/// watching began are offered; nothing is imported without a click.
@MainActor
final class DeckWatch: ObservableObject {
    /// One for the app: the folder is watched while the app runs, whichever
    /// panel is open.
    static let shared = DeckWatch()

    @Published var arrived: [URL] = []
    @Published var on: Bool {
        didSet {
            UserDefaults.standard.set(on, forKey: "offerDownloadedDecks")
            on ? start() : stop()
        }
    }

    private var seen: Set<String> = []
    private var source: DispatchSourceFileSystemObject?
    private let folder = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first

    private init() {
        on = UserDefaults.standard.bool(forKey: "offerDownloadedDecks")
        if on { start() }
    }

    func take(_ deck: URL) {
        arrived.removeAll { $0 == deck }
    }

    private func decks() -> [URL] {
        guard let folder else { return [] }
        let names = (try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)) ?? []
        return names.filter { ["apkg", "colpkg"].contains($0.pathExtension.lowercased()) }
    }

    private func start() {
        guard source == nil, let folder else { return }
        seen = Set(decks().map(\.path))
        let descriptor = open(folder.path, O_EVTONLY)
        guard descriptor >= 0 else { return }
        let watch = DispatchSource.makeFileSystemObjectSource(fileDescriptor: descriptor, eventMask: .write, queue: .main)
        watch.setEventHandler { [weak self] in
            MainActor.assumeIsolated { self?.look() }
        }
        watch.setCancelHandler { close(descriptor) }
        watch.resume()
        source = watch
    }

    private func stop() {
        source?.cancel()
        source = nil
        arrived = []
    }

    private func look() {
        for deck in decks() where !seen.contains(deck.path) {
            seen.insert(deck.path)
            arrived.append(deck)
        }
    }
}

// MARK: - Birds

private struct BirdsPanel: View {
    @EnvironmentObject private var store: Companion
    @State private var address = ""

    private var listener: BirdsListener? { store.panels.birds.value }
    private var busy: Bool { store.panels.job?.running == true }

    var body: some View {
        Sections {
            Section("Station".cobaltText) {
                TextField("Address".cobaltText, text: $address, prompt: Text("http://localhost:8080"))
                    .disabled(listener?.running == true)
                Toggle("Send new collages automatically".cobaltText, isOn: Binding(
                    get: { listener?.running == true },
                    set: { on in
                        Task {
                            if on {
                                await store.helper(.birds, "listen", fields: ["source": source])
                            } else {
                                await store.helper(.birds, "stop")
                            }
                        }
                    }
                ))
                .disabled(busy || listener == nil)
                if let listener, listener.running {
                    LabeledContent("Status".cobaltText, value: status(listener))
                    if listener.state == "failing", let cause = listener.cause {
                        Notice("Couldn’t update the collage.".cobaltText, detail: cause, kind: .caution)
                    }
                }
                PanelJobRow()
                ProblemRow(text: store.panels.problem)
                ReadAtRow(reading: store.panels.birds) { await store.loadBirds() }
            }
            // The station draws the collage the reader is sent, so while
            // deliveries work it is the same picture.
            if let listener, listener.running, listener.state == "working",
               let url = URL(string: (listener.source ?? source) + "/collage.png") {
                Section("Preview".cobaltText) {
                    AsyncImage(url: url) { phase in
                        switch phase {
                        case .success(let image):
                            image.resizable().scaledToFit()
                                .accessibilityLabel("Bird collage".cobaltText)
                        case .failure:
                            Text("Preview unavailable.".cobaltText).foregroundStyle(.secondary)
                        default:
                            ProgressView().frame(maxWidth: .infinity, minHeight: 120)
                        }
                    }
                    .frame(maxHeight: 360)
                }
            }
        }
        .task {
            await store.loadBirds()
            if address.isEmpty { address = listener?.source ?? "" }
        }
    }

    private var source: String {
        let typed = address.trimmingCharacters(in: .whitespaces)
        return typed.isEmpty ? "http://localhost:8080" : typed
    }

    private func status(_ listener: BirdsListener) -> String {
        switch listener.state {
        case "starting": return "Starting"
        case "failing": return "Update failed"
        default:
            guard let at = listener.deliveredAt else { return "Listening" }
            let ago = store.clock.timeIntervalSince(Date(timeIntervalSince1970: TimeInterval(at)))
            return InterfaceLanguage.format("Last sent {0} ago", "\(Said.elapsed(ago))")
        }
    }
}

// MARK: - Paperterm

/// Paperterm mirrors a terminal session this Mac serves. The panel says
/// whether the reader is paired with this Mac and whether a stream is
/// already sharing, and opens a Terminal window running
/// `kobo stream terminal`, pairing first when it has to.
private struct PapertermPanel: View {
    @EnvironmentObject private var store: Companion

    private var state: PapertermState? { store.panels.paperterm.value }
    private var busy: Bool { store.panels.job?.running == true }

    var body: some View {
        Sections {
            Section("On This Mac".cobaltText) {
                if let state {
                    LabeledContent("Pairing".cobaltText, value: pairing(state))
                    LabeledContent("Stream".cobaltText, value: stream(state))
                    DisclosureGroup("Connection details".cobaltText) {
                        if let hosts = pairedHosts(state) {
                            LabeledContent("Paired addresses".cobaltText) {
                                Text(hosts).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                            }
                        }
                        LabeledContent("Port".cobaltText, value: String(state.port))
                    }
                    if heldByAnother {
                        Notice(InterfaceLanguage.format("Port {0} is in use. Close the app using it, then refresh.", "\(String(state.port))"), kind: .caution)
                    }
                    if store.panels.streamInTheWay, state.running != nil {
                        Notice(InterfaceLanguage.format("A session is using port {0}.", "\(String(state.port))"), detail: "Stop it to open a new one.", kind: .caution) {
                            Button("Stop Stream".cobaltText) { Task { await store.stopStreamAndOpen() } }
                            Button("Cancel".cobaltText) { store.keepStream() }
                        }
                    }
                }
                HStack {
                    Spacer(minLength: 0)
                    Button(state?.reaches == false ? "Pair and Open Terminal".cobaltText : "Open Terminal".cobaltText) {
                        Task { await store.openPaperterm() }
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(busy || state == nil || heldByAnother)
                }
                PanelJobRow()
                ProblemRow(text: store.panels.problem)
                ReadAtRow(reading: store.panels.paperterm) { await store.loadPaperterm() }
            }
        }
        .task { await store.loadPaperterm() }
        // The stream runs in Terminal. Coming back from it is when what it
        // did, started or stopped, is worth reading again.
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            Task { await store.loadPaperterm() }
        }
    }

    /// Something other than a stream holds the port, which only its owner
    /// can free.
    private var heldByAnother: Bool {
        guard let listener = state?.listener else { return false }
        return !listener.stream
    }

    private func pairing(_ state: PapertermState) -> String {
        if !state.paired { return "Not paired" }
        return state.reaches ? "Paired" : "Needs pairing again"
    }

    private func pairedHosts(_ state: PapertermState) -> String? {
        guard state.paired, !state.pairedHosts.isEmpty else { return nil }
        let hosts = state.pairedHosts.joined(separator: ", ")
        if state.reaches { return hosts }
        guard let now = state.address else { return InterfaceLanguage.format("Paired at {0}", "\(hosts)") }
        return InterfaceLanguage.format("Paired at {0}, this Mac is now at {1}", "\(hosts)", "\(now)")
    }

    private func stream(_ state: PapertermState) -> String {
        guard let listener = state.listener else { return "Not running" }
        guard listener.stream else {
            return listener.name.map { InterfaceLanguage.format("In use by {0}", "\($0)") } ?? "In use"
        }
        guard let since = listener.since else { return "Running" }
        let start = Date(timeIntervalSince1970: TimeInterval(since))
        let today = Calendar.current.isDate(start, inSameDayAs: store.clock)
        return InterfaceLanguage.format("Running since {0}", InterfaceLanguage.timestamp(start, today: today))
    }
}

// MARK: - Sync

private struct SyncPanel: View {
    @EnvironmentObject private var store: Companion

    private var sync: SyncState? { store.panels.sync.value }
    private var busy: Bool { store.panels.job?.running == true }

    private static let folders: [(which: String, title: String)] = [
        ("vault", "Notes for Vault"),
        ("frame", "Photos for Frame"),
        ("books", "Books"),
        ("out", "From Your Kobo"),
    ]

    var body: some View {
        Sections {
            Section("Folders on This Mac".cobaltText) {
                ForEach(Self.folders, id: \.which) { folder in
                    let linked = sync?.folders.first { $0.which == folder.which }
                    LabeledContent {
                        HStack(spacing: 8) {
                            if let linked {
                                Text((linked.path as NSString).abbreviatingWithTildeInPath)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                            }
                            Button(linked == nil ? "Choose…".cobaltText : "Change…".cobaltText) { link(folder.which) }
                                .disabled(busy)
                        }
                    } label: {
                        Text(folder.title.cobaltText)
                        if let linked {
                            Text(state(linked))
                        }
                    }
                }
            }
            Section {
                Toggle("Sync".cobaltText, isOn: Binding(
                    get: { sync?.running == true },
                    set: { on in Task { await store.helper(.syncthing, on ? "run" : "stop") } }
                ))
                .disabled(busy || sync?.setUp != true)
                if sync?.running == true {
                    HStack {
                        Spacer(minLength: 0)
                        Button("Pause".cobaltText) { Task { await store.helper(.syncthing, "pause") } }
                        Button("Resume".cobaltText) { Task { await store.helper(.syncthing, "resume") } }
                    }
                    .disabled(busy)
                }
                PanelJobRow()
                ProblemRow(text: store.panels.problem)
                ReadAtRow(reading: store.panels.sync) { await store.loadSync() }
            }
        }
        .task { await store.loadSync() }
    }

    private func state(_ folder: SyncFolder) -> String {
        var parts = [folder.state.prefix(1).uppercased() + folder.state.dropFirst()]
        if let at = folder.lastChange {
            parts.append("changed \(Said.elapsed(store.clock.timeIntervalSince(Date(timeIntervalSince1970: TimeInterval(at))))) ago")
        }
        if folder.errors > 0 { parts.append(folder.errors == 1 ? "1 error" : InterfaceLanguage.format("{0} errors", "\(folder.errors)")) }
        return parts.joined(separator: ", ")
    }

    private func link(_ which: String) {
        guard let picked = chooseFiles([.folder], many: false, folders: true, prompt: "Choose").first else { return }
        Task { await store.helper(.syncthing, "setup", fields: ["folder": picked.path, "which": which]) }
    }
}
