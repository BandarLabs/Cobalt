import AppKit
import CobaltKit
import MirrorKit
import SwiftUI
import UniformTypeIdentifiers

/// Mirror's page: the switch, what is on the Kobo, and what never is.
struct MirrorPanel: View {
    @EnvironmentObject private var desk: Desk

    var body: some View { MirrorForm(mirroring: desk.mirroring) }
}

private struct MirrorForm: View {
    @ObservedObject var mirroring: Mirroring

    private var state: MirrorState { mirroring.state }

    var body: some View {
        Sections {
            Section {
                Toggle("Mirror to Kobo", isOn: Binding(
                    get: { state.on }, set: { mirroring.set($0) }
                ))
                if state.on {
                    LabeledContent("On your Kobo") {
                        Text(state.line).multilineTextAlignment(.trailing).lineLimit(2)
                    }
                    Toggle("Keep this page", isOn: Binding(
                        get: { state.held }, set: { mirroring.hold($0) }
                    ))
                    .disabled(!state.canHold)
                }
            } footer: {
                footer("This Mac’s screen is read only while Mirror is open on your Kobo.")
            }
            if state.on, !state.mayRead || !state.mayPicture {
                Section("Permissions") {
                    if !state.mayRead {
                        permission("Accessibility", "To read the words in the window you are using.") { Eyes.ask() }
                    }
                    if !state.mayPicture {
                        permission("Screen Recording", "To show the desktop, and windows with no words in them.") { Capture.ask() }
                    }
                }
            }
            if let ocr = mirroring.ocr {
                Section("PDFs") {
                    LabeledContent {
                        if mirroring.fetching {
                            HStack(spacing: 10) {
                                ProgressView(value: Double(ocr.percent), total: 100).frame(width: 120)
                                Button("Stop") { mirroring.stopOcr() }
                            }
                        } else if ocr.here {
                            Button("Remove") { mirroring.removeOcr() }
                        } else {
                            Button("Download") { mirroring.getOcr() }
                        }
                    } label: {
                        Text("OCR Model")
                        Text(ocr.line(fetching: mirroring.fetching)).monospacedDigit()
                    }
                    if !mirroring.ocrProblem.isEmpty {
                        Notice(mirroring.ocrProblem, kind: .caution)
                    }
                }
            }
            Section {
                ForEach(mirroring.never, id: \.self) { program in
                    ProgramRow(program: program) { mirroring.refuse(mirroring.never.filter { $0 != program }) }
                }
                Button("Add App…", action: add)
            } header: {
                Text("Never Show")
            } footer: {
                footer("Password managers and private browser windows are never shown.")
            }
        }
        .task { await mirroring.lookForOcr() }
    }

    private func footer(_ words: String) -> some View {
        Text(words).frame(maxWidth: .infinity, alignment: .leading)
    }

    private func permission(_ name: String, _ why: String, _ ask: @escaping () -> Void) -> some View {
        LabeledContent {
            Button("Allow…", action: ask)
        } label: {
            Text(name)
            Text(why)
        }
    }

    private func add() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.application]
        panel.allowsMultipleSelection = true
        panel.directoryURL = URL(fileURLWithPath: "/Applications", isDirectory: true)
        panel.prompt = "Add"
        guard let window = NSApp.keyWindow ?? NSApp.mainWindow else { return }
        panel.beginSheetModal(for: window) { response in
            guard response == .OK else { return }
            Task { @MainActor in
                let added = panel.urls.compactMap { Bundle(url: $0)?.bundleIdentifier }
                mirroring.refuse(mirroring.never + added)
            }
        }
    }
}

/// One program that is never shown, by its icon and name.
private struct ProgramRow: View {
    var program: String
    var remove: () -> Void

    var body: some View {
        let place = NSWorkspace.shared.urlForApplication(withBundleIdentifier: program)
        let name = place.map { FileManager.default.displayName(atPath: $0.path) } ?? program
        HStack(spacing: 8) {
            if let place {
                Image(nsImage: NSWorkspace.shared.icon(forFile: place.path)).resizable().frame(width: 20, height: 20)
            }
            Text(name.hasSuffix(".app") ? String(name.dropLast(4)) : name)
            Spacer()
            Button(action: remove) { Image(systemName: "minus.circle") }
                .buttonStyle(.plain)
                .foregroundStyle(.secondary)
                .accessibilityLabel("Remove \(name)")
        }
    }
}
