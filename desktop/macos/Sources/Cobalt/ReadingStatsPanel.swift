import CobaltKit
import SwiftUI
import UniformTypeIdentifiers

/// The picture of what has been read on the Kobo: the one Export PNG makes
/// in Books, drawn on this Mac by `kobo stats` from the same numbers.
struct ReadingStatsPanel: View {
    @EnvironmentObject private var store: Companion
    @EnvironmentObject private var session: ToolSession

    private var stats: ReadingStats? { store.panels.stats.value }

    var body: some View {
        Sections {
            Section {
                status
                if let stats, let data = store.panels.statsPicture,
                   let image = Pictures.image(named: "stats-\(store.panels.reader)-\(stats.received)", from: data, fitting: 1350) {
                    Image(nsImage: image)
                        .resizable()
                        .interpolation(.high)
                        .scaledToFit()
                        .frame(width: 400)
                        .overlay(Rectangle().strokeBorder(Color(nsColor: .separatorColor), lineWidth: 1))
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 8)
                        .accessibilityLabel(stats.summary)
                }
            }
        }
        .task(id: store.panels.reader) { await store.loadStats() }
    }

    @ViewBuilder private var status: some View {
        let reading = store.panels.stats
        if !reading.problem.isEmpty {
            Notice(reading.problem, kind: .caution) {
                Button("Try Again") { Task { await store.loadStats() } }
            }
        } else if reading.busy || stats == nil {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text(stats == nil ? "Loading…" : "Refreshing…").foregroundStyle(.secondary)
            }
        } else if let stats {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    if stats.kept { Text("\(store.panels.reader) is not answering") }
                    Text("From \(stats.date.formatted(date: .abbreviated, time: .shortened))")
                        .foregroundStyle(stats.kept ? .secondary : .primary)
                }
                Spacer(minLength: 8)
                Button { Task { await store.loadStats() } } label: { Label("Refresh", systemImage: "arrow.clockwise") }
                    .buttonStyle(.borderless)
                    .fixedSize()
                Button("Save PNG…", action: save)
                    .buttonStyle(.borderedProminent)
                    .disabled(store.panels.statsPicture == nil)
            }
        }
    }

    private func save() {
        guard let data = store.panels.statsPicture,
              let file = saveToolFile("My reading.png", type: .png) else { return }
        session.perform(ToolTarget(app: .stats, reader: store.panelReader ?? ""), "Saving…") {
            try data.write(to: file, options: .atomic)
            return ("Saved \(file.lastPathComponent).", file)
        }
    }
}
