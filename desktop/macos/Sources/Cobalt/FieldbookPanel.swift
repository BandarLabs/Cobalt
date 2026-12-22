import CobaltKit
import SwiftUI
import UniformTypeIdentifiers

struct FieldbookPanel: View {
    let target: ToolTarget
    @EnvironmentObject private var session: ToolSession
    @State private var pack: URL?
    @State private var csv: URL?
    @State private var title = ""
    @State private var region = ""
    @State private var replace = false
    @State private var confirming = false

    var body: some View {
        Sections {
            Section("Field Pack".cobaltText) {
                HStack {
                    Button("Open Pack…".cobaltText) { choosePack(false) }
                    Button("Open Pack Folder…".cobaltText) { choosePack(true) }
                    Spacer()
                    Button("List on Kobo".cobaltText) { session.submit(target, "Reading packs…", ToolCommand(["fieldbook", "ls"], reader: target.reader)) }
                }
                if let pack {
                    LabeledContent("Selected".cobaltText, value: pack.lastPathComponent)
                    if !pack.hasDirectoryPath {
                        Button("Download Bird Photos…".cobaltText) {
                            guard let out = saveToolFile("Field Pack") else { return }
                            session.perform(target, "Downloading photos…") {
                                _ = try await ToolCommand(["fieldbook", "photos", pack.path, "--out", out.path]).run()
                                self.pack = URL(fileURLWithPath: out.path, isDirectory: true)
                                return ("Pack with photos saved.", out)
                            }
                        }
                    }
                    Toggle("Replace all field packs on your Kobo".cobaltText, isOn: $replace)
                    Button(replace ? "Review and Send…".cobaltText : InterfaceLanguage.format("Send to {0}", "\(target.reader)")) {
                        if replace { confirming = true } else { send(pack) }
                    }.buttonStyle(.borderedProminent)
                        .confirmationDialog(InterfaceLanguage.format("Replace all field packs on {0}?", "\(target.reader)"), isPresented: $confirming) {
                            Button("Replace and Send".cobaltText, role: .destructive) { send(pack) }
                        }
                }
            }
            Section("Create a Pack".cobaltText) {
                ToolFileRow(label: "Species list", file: csv) {
                    if let source = chooseFiles([.commaSeparatedText], many: false).first {
                        csv = source
                        title = source.deletingPathExtension().lastPathComponent
                    }
                }
                Text("Choose an eBird CSV with Common Name and Scientific Name columns.".cobaltText)
                    .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                if let csv {
                    TextField("Title".cobaltText, text: $title)
                    TextField("Region".cobaltText, text: $region, prompt: Text("Optional".cobaltText))
                    Button("Save Pack…".cobaltText) {
                        guard let out = saveToolFile("Field Pack.json", type: .json) else { return }
                        let args = ["fieldbook", "new", csv.path, "--title", title, "--out", out.path] + (region.isEmpty ? [] : ["--region", region])
                        session.perform(target, "Creating pack…") {
                            _ = try await ToolCommand(args).run()
                            pack = out
                            replace = false
                            return ("Pack ready to send.", out)
                        }
                    }.disabled(title.isEmpty)
                }
            }
            Section("From Your Kobo".cobaltText) {
                Button("Save Checklist…".cobaltText) {
                    guard let out = saveToolFile("Checklist.csv", type: .commaSeparatedText) else { return }
                    session.submit(target, "Receiving checklist…", ToolCommand(["fieldbook", "export", "--out", out.path], reader: target.reader),
                                   success: "Checklist saved.", show: out)
                }
            }
        }
    }

    private func choosePack(_ folder: Bool) {
        guard let url = chooseFiles(folder ? [] : [.json], many: false, folders: folder).first else { return }
        session.perform(target, "Checking pack…") {
            let result = try await ToolCommand(["fieldbook", "inspect", url.path]).run()
            pack = url
            replace = false
            return (String(decoding: result, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines), nil)
        }
    }

    private func send(_ pack: URL) {
        session.submit(target, "Sending field pack…",
                       ToolCommand(["fieldbook", "push", pack.path] + (replace ? ["--replace"] : []), reader: target.reader),
                       success: InterfaceLanguage.format("Field pack sent to {0}.", "\(target.reader)"))
    }
}
