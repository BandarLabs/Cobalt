import CobaltKit
import SwiftUI

struct StashPanel: View {
    let target: ToolTarget
    @EnvironmentObject private var session: ToolSession
    @State private var folder: URL?
    @State private var confirming = false

    var body: some View {
        Sections {
            Section("Clippings") {
                ToolFileRow(label: "Folder", file: folder) {
                    if let chosen = chooseFiles([], many: false, folders: true, prompt: "Choose Folder").first {
                        session.clear(target)
                        folder = chosen
                    }
                }
                Text("Sending replaces the list in Stash with this folder. Sync also saves read status and new tags to unchanged notes on this Mac.")
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                if let folder {
                    HStack {
                        Button("Preview Sync") { run(.preview, folder, "Checking changes…") }
                        Button("Send Only") { run(.push, folder, "Sending clippings…") }
                        Spacer()
                        Button("Sync…") { confirming = true }
                            .buttonStyle(.borderedProminent)
                    }
                    .confirmationDialog("Sync clippings with \(target.reader)?", isPresented: $confirming) {
                        Button("Sync Clippings") { run(.sync, folder, "Syncing clippings…") }
                    } message: {
                        Text("This updates read status and tags in \(folder.path) and replaces the list on your reader. Reopen Stash after syncing.")
                    }
                }
            }
        }
    }

    private func run(_ action: StashAction, _ folder: URL, _ progress: String) {
        session.submit(target, progress, action.command(folder: folder, reader: target.reader))
    }
}
