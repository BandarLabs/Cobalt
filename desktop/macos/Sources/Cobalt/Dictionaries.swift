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
        Section("Dictionaries".cobaltText) {
            if let held = desk.held {
                if held.dictionaries.isEmpty {
                    Text("None on this reader.".cobaltText)
                        .foregroundStyle(.secondary)
                }
                ForEach(held.dictionaries) { dictionary in
                    row(dictionary)
                }
            } else if let problem = desk.problem {
                Notice(problem.sentence, kind: .caution) {
                    Button("Try Again".cobaltText) { Task { await store.loadDictionaries() } }
                }
            } else {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Loading dictionaries…".cobaltText).foregroundStyle(.secondary)
                }
            }
            work
            if !desk.refusal.isEmpty {
                Notice(desk.refusal, kind: .caution)
            }
            HStack {
                Spacer(minLength: 0)
                Button("Add Dictionary…".cobaltText) { Questions.chooseDictionary(store: store) }
                    .disabled(busy || plugged?.writable == false)
                    .help("Choose a .tsv dictionary, or a StarDict dictionary in a .zip".cobaltText)
            }
        }
        .task(id: desk.key) { await store.loadDictionaries() }
    }

    private func row(_ dictionary: ReaderDictionary) -> some View {
        LabeledContent {
            if desk.removing == dictionary.name {
                ProgressView().controlSize(.small)
            }
            Button("Remove…".cobaltText) { Questions.askToRemove(dictionary: dictionary.name, store: store) }
                .controlSize(.small)
                .disabled(busy || plugged?.writable == false)
                .accessibilityLabel(InterfaceLanguage.format("Remove {0}", "\(dictionary.name)"))
        } label: {
            Text(dictionary.name)
            Text(Advice.dictionaryFacts(dictionary))
                .monospacedDigit()
        }
        .contextMenu {
            Button("Remove…".cobaltText, role: .destructive) { Questions.askToRemove(dictionary: dictionary.name, store: store) }
                .disabled(busy || plugged?.writable == false)
        }
    }

    static let installedWhileRunning = "Dictionary installed. Restart Cobalt on your Kobo to use it."

    /// A dictionary on its way in: handed over, being converted and
    /// written, and how that ended.
    @ViewBuilder
    private var work: some View {
        if let name = desk.adding, desk.job == nil {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text(InterfaceLanguage.format("Preparing {0}…", "\(name)"))
            }
        } else if let job = desk.job {
            if job.running {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Installing the dictionary. Keep your Kobo connected.".cobaltText)
                }
            } else if job.failed {
                Notice(job.whyFailed, kind: .caution) {
                    Button("Dismiss".cobaltText) { store.dismissDictionaryJob() }
                }
            } else {
                Notice(plugged == nil ? Self.installedWhileRunning : "Dictionary installed. Eject your Kobo before unplugging it.", kind: .done) {
                    Button("Dismiss".cobaltText) { store.dismissDictionaryJob() }
                }
            }
        }
    }
}

extension Questions {
    static func removal(ofDictionary name: String) -> NSAlert {
        let alert = NSAlert()
        alert.messageText = InterfaceLanguage.format("Remove “{0}” from this reader?", "\(name)")
        alert.informativeText = "Your Kobo will stop using this dictionary for lookups.".cobaltText
        alert.addButton(withTitle: "Remove".cobaltText)
        alert.addButton(withTitle: "Cancel".cobaltText)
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
        panel.message = "Choose a .tsv dictionary, or a StarDict dictionary in a .zip.".cobaltText
        panel.prompt = "Install".cobaltText
        // Taken as the panel opens, for the same reason as a removal.
        guard let pin = store.dictionaryPin else { return }
        guard let window = NSApp.keyWindow ?? NSApp.mainWindow else { return }
        panel.beginSheetModal(for: window) { response in
            Task { @MainActor in
                guard response == .OK, let url = panel.url else { return }
                await store.addDictionary(file: url, on: pin)
            }
        }
    }
}
