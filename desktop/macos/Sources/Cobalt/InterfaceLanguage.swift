import AppKit
import SwiftUI

/// The app's language belongs to this Mac user. It never changes a reader's preferences.
extension Notification.Name {
    static let cobaltLanguageChanged = Notification.Name("cobaltLanguageChanged")
}

enum InterfaceLanguage {
    static let key = "interfaceLanguage"
    static let languages = LocalizedWords.languages
    static let words: [String: [String]] = Dictionary(uniqueKeysWithValues:
        LocalizedWords.table.split(separator: "\n").map { line in
            let row = line.split(separator: "\t", omittingEmptySubsequences: false).map(String.init)
            return (row[0], row)
        }
    )

    static func index(_ tag: String?) -> Int? {
        languages.firstIndex { $0.tag == tag }
    }

    static var selected: Int {
        if let stored = index(UserDefaults.standard.string(forKey: key)) { return stored }
        for tag in Locale.preferredLanguages {
            if let match = index(tag) ?? index(String(tag.prefix(2))) { return match }
        }
        return 0
    }

    // Insert values once, even when a name itself contains a placeholder.
    static func format(_ source: String, _ values: String...) -> String {
        let parts = text(source).components(separatedBy: "{")
        var result = parts[0]
        for part in parts.dropFirst() {
            guard let close = part.firstIndex(of: "}"), let slot = Int(part[..<close]),
                  values.indices.contains(slot) else {
                result += "{" + part
                continue
            }
            result += values[slot]
            result += part[part.index(after: close)...]
        }
        return result
    }

    static func text(_ source: String, at index: Int = selected) -> String {
        if let row = words[source], row.indices.contains(index) { return row[index] }
        if source.hasSuffix("…"), let row = words[String(source.dropLast())],
           row.indices.contains(index) { return row[index] + "…" }
        return source
    }
}

extension String {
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
