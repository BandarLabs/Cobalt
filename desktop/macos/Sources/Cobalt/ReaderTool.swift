import AppKit
import CobaltKit
import SwiftUI
import UniformTypeIdentifiers

struct ReaderTool: View {
    @EnvironmentObject private var store: Companion
    let app: PanelApp

    var body: some View {
        let target = ToolTarget(app: app, reader: store.panelReader ?? "")
        Group {
            switch app {
            case .stash: StashPanel(target: target).id(target)
            case .mirror: MirrorPanel()
            case .sidekick: SidekickPanel(target: target)
            case .deck: DeckPanel(target: target)
            case .fieldbook: FieldbookPanel(target: target)
            case .nonograms, .needles, .panels, .parser, .feeds: ImportPanel(target: target)
            case .readlater: WallabagPanel(target: target)
            case .access: AccessPanel(target: target)
            case .receive: ReceivePanel(target: target)
            default: EmptyView()
            }
        }.disabled(target.reader.isEmpty || store.panels.job?.running == true)
    }
}

struct ToolFeedback: View {
    let target: ToolTarget
    @EnvironmentObject private var session: ToolSession

    var body: some View {
        if let active = session.active {
            HStack {
                ProgressView().controlSize(.small)
                Text(active == target ? session.progress.cobaltText : "\(active.app.title.cobaltText) · \(session.progress.cobaltText)")
                Spacer()
                if session.canStopWaiting {
                    Button("Stop Waiting".cobaltText) { session.stopWaiting() }
                }
            }.padding(.horizontal, Metrics.margin).padding(.top, 12)
        } else if let result = session.results[target] {
            Notice(result.message, kind: result.failed ? .caution : .done) {
                if let file = result.file {
                    Button("Show in Finder".cobaltText) { NSWorkspace.shared.activateFileViewerSelecting([file]) }
                }
                Button { session.clear(target) } label: { Image(systemName: "xmark") }
                    .buttonStyle(.plain).accessibilityLabel("Dismiss".cobaltText)
            }.padding(.horizontal, Metrics.margin).padding(.top, 12)
        }
    }
}

extension ToolSession {
    func submit(_ target: ToolTarget, _ progress: String, _ command: ToolCommand,
                success: String? = nil, show: URL? = nil) {
        perform(target, progress) {
            let data = try await command.run()
            let text = String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
            if Advice.keptWaiting(text) != nil { return (InterfaceLanguage.format("Queued for {0}. Open Send to Kobo to see progress.", "\(target.reader)"), nil) }
            return (success ?? (text.isEmpty ? "Done." : String(text.prefix(1000))), show)
        }
    }
}

@MainActor
func saveToolFile(_ name: String, type: UTType? = nil) -> URL? {
    let panel = NSSavePanel()
    panel.nameFieldStringValue = name
    if let type { panel.allowedContentTypes = [type] }
    return panel.runModal() == .OK ? panel.url : nil
}

struct ToolFileRow: View {
    let label: String
    let file: URL?
    let action: () -> Void
    var body: some View {
        LabeledContent(label.cobaltText) {
            if let file {
                Text(file.lastPathComponent).lineLimit(1).truncationMode(.middle).help(file.path)
            }
            Button(file == nil ? "Choose…".cobaltText : "Change…".cobaltText, action: action)
        }
    }
}
