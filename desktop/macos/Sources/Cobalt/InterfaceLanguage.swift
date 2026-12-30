import AppKit
import CobaltKit
import SwiftUI

/// The app's language belongs to this Mac user. It never changes a reader's preferences.
extension Notification.Name {
    static let cobaltLanguageChanged = Notification.Name("cobaltLanguageChanged")
}

enum InterfaceLanguage {
    static let key = "interfaceLanguage"
    static let languages = LocalizedWords.languages
    static let words: [String: [String]] = Dictionary(uniqueKeysWithValues:
        // The table contains sentence templates. Command names and flags
        // are shared by the English lookup key and every translation.
        LocalizedWords.table
            .replacingOccurrences(of: "{setupCommand}", with: "kobo setup --menu")
            .replacingOccurrences(of: "{updateCommand}", with: "kobo update")
            .replacingOccurrences(of: "{cli}", with: "kobo")
            .split(separator: "\n").map { line in
                let row = line.split(separator: "\t", omittingEmptySubsequences: false).map(String.init)
                return (row[0], row)
            }
    )

    // Keep manifest copy separate from menu labels with the same spelling.
    static let storeWords = storeTable(StoreTranslations.table)
    static let storeCaptions = storeTable(StoreTranslations.captions)

    private static func storeTable(_ table: String) -> [String: [String]] {
        Dictionary(uniqueKeysWithValues: table.split(separator: "\n").map { line in
            let row = line.split(separator: "\t", omittingEmptySubsequences: false).map(String.init)
            return (row[0], row)
        })
    }

    static func index(_ tag: String?) -> Int? {
        languages.firstIndex { $0.tag == tag }
    }

    static var selected: Int {
        if let stored = index(UserDefaults.standard.string(forKey: key)) { return stored }
        for tag in Locale.preferredLanguages {
            if let match = index(tag) { return match }
            let language = tag.prefix { $0 != "-" && $0 != "_" }
            // Portuguese outside Brazil reads as it does in Portugal.
            if language == "pt", tag != "pt", let match = index("pt-PT") { return match }
            if let match = languages.firstIndex(where: { $0.tag.prefix(while: { $0 != "-" }) == language }) {
                return match
            }
        }
        return 0
    }

    static var locale: Locale { Locale(identifier: languages[selected].tag) }

    static func timestamp(_ date: Date, today: Bool = false) -> String {
        let style: Date.FormatStyle = today ? .dateTime : .dateTime.day().month().year()
        return date.formatted(style.hour().minute().locale(locale))
    }

    static var presentation: DisplayLanguage {
        let index = selected
        return DisplayLanguage(locale: Locale(identifier: languages[index].tag)) { text($0, at: index) }
    }

    static func format(_ source: String, _ values: String...) -> String {
        presentation.render(source, values)
    }

    static func text(_ source: String, at index: Int = selected) -> String {
        if let row = words[source], row.indices.contains(index) { return row[index] }
        if source.hasSuffix("…"), let row = words[String(source.dropLast())],
           row.indices.contains(index) { return row[index] + "…" }
        return source
    }
}

extension String {
    var storeCaption: String {
        let index = InterfaceLanguage.selected
        guard let row = InterfaceLanguage.storeCaptions[self], row.indices.contains(index) else { return self }
        return row[index]
    }

    var storeText: String {
        let index = InterfaceLanguage.selected
        guard let row = InterfaceLanguage.storeWords[self], row.indices.contains(index) else {
            return InterfaceLanguage.text(self, at: index)
        }
        return row[index]
    }

    var cobaltText: String { InterfaceLanguage.text(self) }
}

@MainActor
final class LanguageChoice: NSObject {
    private let select = NSPopUpButton()
    private let alert = NSAlert()
    private let first: Bool

    init(first: Bool) {
        self.first = first
        super.init()
        select.addItems(withTitles: InterfaceLanguage.languages.map(\.name))
        select.selectItem(at: InterfaceLanguage.selected)
        select.target = self
        select.action = #selector(preview)
        select.frame = NSRect(x: 0, y: 0, width: 260, height: 28)
        alert.accessoryView = select
        alert.addButton(withTitle: "Continue")
        if !first { alert.addButton(withTitle: "Cancel") }
        preview()
    }

    @objc private func preview() {
        let index = select.indexOfSelectedItem
        alert.messageText = InterfaceLanguage.text(first ? "Choose a language" : "Language", at: index)
        select.setAccessibilityLabel(alert.messageText)
        alert.buttons[0].title = InterfaceLanguage.text(first ? "Continue" : "Save", at: index)
        if !first { alert.buttons[1].title = InterfaceLanguage.text("Cancel", at: index) }
        alert.layout()
    }

    func choose() {
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        UserDefaults.standard.set(InterfaceLanguage.languages[select.indexOfSelectedItem].tag,
                                  forKey: InterfaceLanguage.key)
        NotificationCenter.default.post(name: .cobaltLanguageChanged, object: nil)
    }
}

struct LanguageSetting: View {
    @AppStorage(InterfaceLanguage.key) private var language = ""

    var body: some View {
        let current = InterfaceLanguage.index(language) ?? InterfaceLanguage.selected
        LabeledContent {
            Button(InterfaceLanguage.languages[current].name) {
                LanguageChoice(first: false).choose()
            }
        } label: {
            Label("Language".cobaltText, systemImage: "globe")
        }
    }
}
