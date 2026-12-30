import CobaltKit
import SwiftUI

struct StashPanel: View {
    let target: ToolTarget
    @EnvironmentObject private var session: ToolSession
    @State private var folder: URL?
    @State private var confirming = false

    var body: some View {
        Sections {
            Section("Clippings".cobaltText) {
                ToolFileRow(label: "Folder", file: folder) {
                    if let chosen = chooseFiles([], many: false, folders: true, prompt: "Choose Folder").first {
                        session.clear(target)
                        folder = chosen
                    }
                }
                Text("Sending replaces the list in Stash with this folder. Sync also saves read status and new tags to unchanged notes on this Mac.".cobaltText)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                if let folder {
                    HStack {
                        Button("Preview Sync".cobaltText) { run(.preview, folder, "Checking changes…") }
                        Button("Send Only".cobaltText) { run(.push, folder, "Sending clippings…") }
                        Spacer()
                        Button("Sync…".cobaltText) { confirming = true }
                            .buttonStyle(.borderedProminent)
                    }
                    .confirmationDialog(InterfaceLanguage.format("Sync clippings with {0}?", "\(target.reader)"), isPresented: $confirming) {
                        Button("Sync Clippings".cobaltText) { run(.sync, folder, "Syncing clippings…") }
                    } message: {
                        Text(InterfaceLanguage.format("This updates read status and tags in {0} and replaces the list on your reader. Reopen Stash after syncing.", folder.path))
                    }
                }
            }
        }
    }

    private func run(_ action: StashAction, _ folder: URL, _ progress: String) {
        session.submit(target, progress, action.command(folder: folder, reader: target.reader))
    }
}
