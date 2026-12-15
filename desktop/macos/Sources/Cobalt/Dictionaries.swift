import AppKit
import CobaltKit
import SwiftUI
import UniformTypeIdentifiers

/// The dictionaries on a reader: which are there, a way to add one, and a
/// way to take one off.
///
/// For the reader on the cable they are read from its card and written to
/// it, so this is in the place that is about that reader and shows nothing
/// when it has no Cobalt to look words up with. For a saved Kobo that is
/// running Cobalt they are asked of it, so the same section is in that
/// Kobo's settings. What differs is only what the owner is told to do
/// while a dictionary goes in and after: a cable to leave in and a card to
/// eject, or a Cobalt that reads its dictionaries when it starts.
struct DictionariesSection: View {
    @EnvironmentObject private var store: Companion
    var target: AppsTarget

    private var plugged: Reader? { target.plugged }

    private var desk: DictionaryDesk { store.dictionary }
    private var busy: Bool {
        desk.adding != nil || desk.removing != nil || desk.job?.running == true || store.running.contains { $0.kind == .reader }
    }

    var body: some View {
        Section("Dictionaries") {
            if let held = desk.held {
                if held.dictionaries.isEmpty {
                    Text("None on this reader.")
                        .foregroundStyle(.secondary)
                }
                ForEach(held.dictionaries) { dictionary in
                    row(dictionary)
                }
            } else if let problem = desk.problem {
                Notice(problem.sentence, kind: .caution) {
                    Button("Try Again") { Task { await store.loadDictionaries() } }
                }
            } else {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Reading the reader’s dictionaries.").foregroundStyle(.secondary)
                }
            }
            work
            if !desk.refusal.isEmpty {
                Notice(desk.refusal, kind: .caution)
            }
            HStack {
                Spacer(minLength: 0)
                Button("Add Dictionary…") { Questions.chooseDictionary(store: store) }
                    .disabled(busy || plugged?.writable == false)
                    .help("Choose a .tsv dictionary, or a StarDict dictionary in a .zip")
            }
        }
        .task(id: desk.key) { await store.loadDictionaries() }
    }

    private func row(_ dictionary: ReaderDictionary) -> some View {
        LabeledContent {
            if desk.removing == dictionary.name {
                ProgressView().controlSize(.small)
            }
            Button("Remove…") { Questions.askToRemove(dictionary: dictionary.name, store: store) }
                .controlSize(.small)
                .disabled(busy || plugged?.writable == false)
                .accessibilityLabel("Remove \(dictionary.name)")
        } label: {
            Text(dictionary.name)
            Text(Advice.dictionaryFacts(dictionary))
                .monospacedDigit()
        }
        .contextMenu {
            Button("Remove…", role: .destructive) { Questions.askToRemove(dictionary: dictionary.name, store: store) }
                .disabled(busy || plugged?.writable == false)
        }
    }

    static let installedWhileRunning = "The dictionary is installed. Cobalt uses it after it next starts."

    /// A dictionary on its way in: handed over, being converted and
    /// written, and how that ended.
    @ViewBuilder
    private var work: some View {
        if let name = desk.adding, desk.job == nil {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text("Handing over \(name).")
            }
        } else if let job = desk.job {
            if job.running {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text(plugged == nil ? "Installing a dictionary." : "Installing a dictionary. Leave the reader plugged in.")
                }
            } else if job.failed {
                Notice(job.whyFailed, kind: .caution) {
                    Button("Dismiss") { store.dismissDictionaryJob() }
                }
            } else {
                // Cobalt reads its dictionaries when it starts. A reader on
                // the cable starts it afresh once it is unplugged, so there
                // is nothing to do on the reader but that. One that is
                // running Cobalt goes on with the dictionaries it started
                // with, so that is what the owner is told.
                Notice(plugged == nil ? Self.installedWhileRunning : "The dictionary is installed. Eject the reader before you unplug it.", kind: .done) {
                    Button("Dismiss") { store.dismissDictionaryJob() }
                }
            }
        }
    }
}

extension Questions {
    static func removal(ofDictionary name: String) -> NSAlert {
        let alert = NSAlert()
        alert.messageText = "Remove “\(name)” from this reader?"
        alert.informativeText = "Words are no longer looked up in it."
        alert.addButton(withTitle: "Remove")
        alert.addButton(withTitle: "Cancel")
        alert.buttons.first?.hasDestructiveAction = true
        return alert
    }

    static func askToRemove(dictionary name: String, store: Companion) {
        // The reader is taken now, while the owner can see which one the
        // list is of, and not when they answer.
        guard let pin = store.dictionaryPin else { return }
        guard let window = NSApp.keyWindow ?? NSApp.mainWindow else { return }
        removal(ofDictionary: name).beginSheetModal(for: window) { response in
            guard response == .alertFirstButtonReturn else { return }
            Task { await store.removeDictionary(named: name, on: pin) }
        }
    }

    static func chooseDictionary(store: Companion) {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.allowedContentTypes = [.tabSeparatedText, .zip]
        panel.message = "Choose a .tsv dictionary, or a StarDict dictionary in a .zip."
        panel.prompt = "Install"
        // Taken as the panel opens, for the same reason as a removal.
        guard let pin = store.dictionaryPin else { return }
        guard let window = NSApp.keyWindow ?? NSApp.mainWindow else { return }
        panel.beginSheetModal(for: window) { response in
            guard response == .OK, let url = panel.url else { return }
            Task { await store.addDictionary(file: url, on: pin) }
        }
    }
}
