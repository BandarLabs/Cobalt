import AppKit
import CobaltKit
import SwiftUI
import UniformTypeIdentifiers

/// Music Stand's Listen section: record what is playing or choose a
/// recording, have `kobo musicstand score` write it as a score, look at the
/// pages, and send them.
///
/// The models that hear notes are a separate download, so the section
/// offers them in plain words, with their size, when they are missing.
struct ListenSection: View {
    @EnvironmentObject private var store: Companion
    @ObservedObject private var listener = Listener.shared
    @State private var title = ""
    @State private var band = false
    @State private var part = "all"
    @State private var askingReader = false

    private var busy: Bool { store.panels.job?.running == true }
    private var models: ScoreModels? { store.panels.scoreModels.value }
    private var ready: Bool { models.map { band ? $0.solo && $0.band : $0.solo } ?? false }

    var body: some View {
        Section("Transcribe Audio".cobaltText) {
            if let made = store.panels.draft?.made {
                madeRows(made)
            } else {
                recordRows
                if listener.clip != nil, !listener.recording {
                    makeRows
                }
            }
            PanelJobRow(forListening: true)
            ProblemRow(text: store.panels.listenProblem)
        }
        .task { await store.loadScoreModels() }
        .task {
            while !Task.isCancelled {
                if !listener.recording { listener.lookForPlaying() }
                try? await Task.sleep(for: .seconds(3))
            }
        }
    }

    // Recording.

    @ViewBuilder
    private var recordRows: some View {
        Picker("Audio source".cobaltText, selection: $listener.source) {
            Text("Microphone".cobaltText).tag(Listener.Source.microphone)
            if Listener.canHearThisMac {
                Text("This Mac".cobaltText).tag(Listener.Source.mac)
                ForEach(listener.playing, id: \.pid) { app in
                    Text(app.name).tag(Listener.Source.app(app.pid, app.name))
                }
            }
        }
        .disabled(listener.recording)
        HStack(spacing: 10) {
            if listener.recording {
                Button("Stop".cobaltText) { listener.stop() }
                    .keyboardShortcut(.defaultAction)
                ProgressView(value: Double(listener.level))
                    .frame(width: 140)
                    .accessibilityLabel("Level".cobaltText)
                Elapsed(Said.elapsed(listener.seconds))
            } else {
                Button("Record".cobaltText) { Task { await listener.start() } }
                    .disabled(busy)
                Button("Choose Audio File…".cobaltText) {
                    if let file = chooseFiles([.audio], many: false).first {
                        listener.use(file: file)
                        if title.isEmpty { title = file.deletingPathExtension().lastPathComponent }
                    }
                }
                .disabled(busy)
            }
            Spacer(minLength: 0)
        }
        if !listener.problem.isEmpty {
            ProblemRow(text: listener.problem)
        }
    }

    // Making the score.

    @ViewBuilder
    private var makeRows: some View {
        if let clip = listener.clip {
            LabeledContent("Recording".cobaltText, value: "\(clip.lastPathComponent), \(Said.elapsed(listener.seconds))")
        }
        Picker("Instruments".cobaltText, selection: $band) {
            Text("One instrument".cobaltText).tag(false)
            Text("Whole band".cobaltText).tag(true)
        }
        .pickerStyle(.segmented)
        Picker("Sheet music".cobaltText, selection: $part) {
            Text(band ? "Piano arrangement".cobaltText : "All notes".cobaltText).tag("all")
            Text("Melody only".cobaltText).tag("melody")
        }
        TextField("Title".cobaltText, text: $title, prompt: Text("Required".cobaltText))
        if let models, !ready {
            setupNotice(models)
        } else {
            HStack {
                Spacer(minLength: 0)
                Button("Clear".cobaltText) {
                    listener.forget()
                    title = ""
                }
                Button("Create Score".cobaltText) { make() }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
                    .disabled(cleanTitle.isEmpty || models == nil)
            }
            .disabled(busy)
        }
        if let models, models.solo {
            LabeledContent("Models".cobaltText, value: (models.band ? "One instrument, whole band" : "One instrument").cobaltText)
                .contextMenu {
                    Button("Remove Models".cobaltText) {
                        Task { await store.helper(.musicstand, "remove-models") }
                    }
                    .disabled(busy)
                }
        }
    }

    @ViewBuilder
    private func setupNotice(_ models: ScoreModels) -> some View {
        if !models.solo {
            Notice(
                "Transcribing music requires a one-time download of about 360 MB.",
                detail: band ? "Full-band transcription needs another 740 MB. Some training music is licensed for noncommercial use only." : "The tools are saved on this Mac."
            ) {
                Button("Download and Install".cobaltText) {
                    Task { await store.helper(.musicstand, "models", flags: ["band": band]) }
                }
                .disabled(busy)
            }
        } else {
            Notice(
                "Full-band transcription needs another 740 MB.",
                detail: "Some training music is licensed for noncommercial use only."
            ) {
                Button("Download and Install".cobaltText) {
                    Task { await store.helper(.musicstand, "models", flags: ["band": true]) }
                }
                .disabled(busy)
            }
        }
    }

    // The pages.

    @ViewBuilder
    private func madeRows(_ made: MadeScore) -> some View {
        LabeledContent(made.title, value: made.summary)
        ScrollView(.horizontal) {
            HStack(spacing: 12) {
                ForEach(made.pages, id: \.self) { page in
                    PagePreview(path: page)
                }
            }
            .padding(.vertical, 4)
        }
        if made.parts.count > 1 {
            Picker("Part".cobaltText, selection: $part) {
                Text("Every part, as piano".cobaltText).tag("all")
                Text("Melody only".cobaltText).tag("melody")
                ForEach(made.parts, id: \.self) { name in
                    Text(name.capitalized).tag(name)
                }
            }
        }
        HStack {
            if made.parts.count > 1 {
                Button("Make Again".cobaltText) { make() }
                    .disabled(listener.clip == nil)
            }
            Spacer(minLength: 0)
            Button("Discard".cobaltText) { store.discardScore() }
            Button("Send to Music Stand".cobaltText) {
                if store.sendableReaders.count > 1 { askingReader = true } else { Task { await store.sendScore() } }
            }
                .buttonStyle(.borderedProminent)
                .keyboardShortcut(.defaultAction)
                .disabled(store.panels.reader.isEmpty)
        }
        .disabled(busy)
        .whichKobo(asking: $askingReader) { reader in Task { await store.sendScore(to: reader) } }
    }

    /// The title the pages are kept under: a folder name, so nothing a
    /// folder name cannot hold.
    private var cleanTitle: String {
        String(
            title.trimmingCharacters(in: .whitespaces)
                .replacingOccurrences(of: "/", with: "-")
                .replacingOccurrences(of: "\\", with: "-")
                .replacingOccurrences(of: ":", with: "-")
                .trimmingCharacters(in: CharacterSet(charactersIn: ".-"))
                .prefix(60)
        )
    }

    private func make() {
        guard let clip = listener.clip else { return }
        let name = store.panels.draft?.made?.title ?? cleanTitle
        let band = store.panels.draft?.band ?? band
        let part = part
        store.discardScore()
        Task { await store.makeScore(from: clip, title: name, band: band, part: part) }
    }
}

/// One page of a score as it will look on the reader; clicking it opens
/// it full size.
private struct PagePreview: View {
    var path: String

    var body: some View {
        let url = URL(fileURLWithPath: path)
        Group {
            if let image = NSImage(contentsOf: url) {
                Image(nsImage: image)
                    .resizable()
                    .aspectRatio(contentMode: .fit)
            } else {
                Color(nsColor: .quaternaryLabelColor)
            }
        }
        .frame(height: 280)
        .overlay(Rectangle().strokeBorder(Color(nsColor: .separatorColor)))
        .onTapGesture { NSWorkspace.shared.open(url) }
        .accessibilityLabel(InterfaceLanguage.format("Page {0}", "\(url.deletingPathExtension().lastPathComponent.replacingOccurrences(of: "page-", with: ""))"))
        .help("Open full size".cobaltText)
    }
}
