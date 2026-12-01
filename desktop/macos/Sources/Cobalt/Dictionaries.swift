import AppKit
import CobaltKit
import SwiftUI
import UniformTypeIdentifiers

/// The dictionaries on the reader that is plugged in: which are there, a
/// way to add one, and a way to take one off.
///
/// They are read from the reader's card and written to it, so this is in
/// the place that is about the reader on the cable and shows nothing when
/// that reader has no Cobalt to look words up with.
struct DictionariesSection: View {
    @EnvironmentObject private var store: Companion
    var reader: Reader

    private var desk: DictionaryDesk { store.dictionary }
    private var busy: Bool {
        desk.adding != nil || desk.removing != nil || desk.job?.running == true || store.running.contains { $0.kind == .reader }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Heading("Dictionaries")
                .padding(.bottom, 8)
            if let held = desk.held {
                if held.dictionaries.isEmpty {
                    Divider().overlay(Paper.rule)
                    Text("None on this reader.")
                        .foregroundStyle(.secondary)
                        .padding(.vertical, 10)
                }
                ForEach(held.dictionaries) { dictionary in
                    Divider().overlay(Paper.rule)
                    row(dictionary)
                }
                Divider().overlay(Paper.rule)
            } else if let problem = desk.problem {
                Note(problem.sentence, kind: .caution) {
                    Button("Try Again") { Task { await store.loadDictionaries() } }.controlSize(.small)
                }
            } else {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Reading the reader’s dictionaries.").foregroundStyle(.secondary)
                }
            }
            VStack(alignment: .leading, spacing: 10) {
                work
                if !desk.refusal.isEmpty {
                    Note(desk.refusal, kind: .caution)
                }
                Button("Add a Dictionary…") { Questions.chooseDictionary(store: store) }
                    .disabled(busy || reader.writable == false)
                    .help("Choose a .tsv dictionary, or a StarDict dictionary in a .zip")
            }
            .padding(.top, 12)
        }
        .padding(.top, 10)
        .task(id: desk.key) { await store.loadDictionaries() }
    }

    private func row(_ dictionary: ReaderDictionary) -> some View {
        HStack(alignment: .center, spacing: 12) {
            VStack(alignment: .leading, spacing: 3) {
                Text(dictionary.name)
                    .font(Paper.serif(17))
                    .fixedSize(horizontal: false, vertical: true)
                Text(Advice.dictionaryFacts(dictionary))
                    .font(.callout)
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .accessibilityElement(children: .combine)
            Spacer(minLength: 8)
            if desk.removing == dictionary.name {
                ProgressView().controlSize(.small)
            }
            Button("Remove…") { Questions.askToRemove(dictionary: dictionary.name, store: store) }
                .controlSize(.small)
                .disabled(busy || reader.writable == false)
                .accessibilityLabel("Remove \(dictionary.name)")
        }
        .padding(.vertical, 9)
    }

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
                    Text("Installing a dictionary. Leave the reader plugged in.")
                }
            } else if job.failed {
                Note(job.whyFailed, kind: .caution) {
                    Button("Dismiss") { store.dismissDictionaryJob() }.controlSize(.small)
                }
            } else {
                // Cobalt reads its dictionaries when it starts, and the
                // reader starts it afresh once it is unplugged, so there is
                // nothing to do on the reader but that.
                Note("The dictionary is installed. Eject the reader before you unplug it.", kind: .done) {
                    Button("Dismiss") { store.dismissDictionaryJob() }.controlSize(.small)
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
        guard let window = NSApp.keyWindow ?? NSApp.mainWindow else { return }
        removal(ofDictionary: name).beginSheetModal(for: window) { response in
            guard response == .alertFirstButtonReturn else { return }
            Task { await store.removeDictionary(named: name) }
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
        guard let window = NSApp.keyWindow ?? NSApp.mainWindow else { return }
        panel.beginSheetModal(for: window) { response in
            guard response == .OK, let url = panel.url else { return }
            Task { await store.addDictionary(file: url) }
        }
    }
}
