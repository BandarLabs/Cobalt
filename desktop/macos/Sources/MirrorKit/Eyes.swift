import AppKit
import ApplicationServices
import Foundation

/// Reads windows through the accessibility tree, which is how a program that
/// speaks a page to somebody who cannot see it gets at the words.
public enum Eyes {
    public typealias Element = AXUIElement

    /// Whether this Mac lets the program read other programs' windows.
    public static var allowed: Bool { AXIsProcessTrusted() }

    /// Has the system ask the owner, which it does by opening its settings.
    public static func ask() {
        let options = ["AXTrustedCheckOptionPrompt": true] as CFDictionary
        AXIsProcessTrustedWithOptions(options)
    }

    static func value(_ element: Element, _ name: String) -> CFTypeRef? {
        var found: CFTypeRef?
        let error = AXUIElementCopyAttributeValue(element, name as CFString, &found)
        return error == .success ? found : nil
    }

    static func elements(_ element: Element, _ name: String) -> [Element] {
        value(element, name) as? [Element] ?? []
    }

    static func text(_ element: Element, _ name: String) -> String {
        value(element, name) as? String ?? ""
    }

    static func frame(_ element: Element) -> CGRect {
        var frame = CGRect.zero
        if let found = value(element, "AXFrame"), CFGetTypeID(found) == AXValueGetTypeID() {
            AXValueGetValue(found as! AXValue, .cgRect, &frame)
        }
        return frame
    }

    /// The program's own element, with its tree switched on.
    ///
    /// Browsers and the programs built on them keep no tree until something
    /// asks for one. Asking a browser what it is counts as asking. The others
    /// have to be told, by a name of their own that everything else ignores.
    static func program(_ pid: pid_t) -> Element {
        let program = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(program, 1.5)
        _ = value(program, "AXRole")
        AXUIElementSetAttributeValue(
            program, "AXManualAccessibility" as CFString, kCFBooleanTrue)
        return program
    }

    /// The window at `frame`. The list of windows on the screen and the list
    /// a program gives of its own share no number, so they are matched by
    /// where they are, and by name when two stand in the same place.
    static func window(of program: Element, at frame: CGRect, titled title: String) -> Element? {
        let near = elements(program, "AXWindows").filter {
            let other = Self.frame($0)
            return abs(other.minX - frame.minX) < 3 && abs(other.minY - frame.minY) < 3
                && abs(other.width - frame.width) < 3 && abs(other.height - frame.height) < 3
        }
        return near.first { !title.isEmpty && text($0, "AXTitle") == title } ?? near.first
    }

    // MARK: Panes

    /// A part of a window that holds something of its own.
    struct Pane {
        enum Kind { case web, text, whole }
        var kind: Kind
        var element: Element
        var frame: CGRect
        /// What of it shows.
        var view: CGRect
    }

    /// The parts of a window worth reading, the largest first.
    static func panes(in window: Element) -> [Pane] {
        let bounds = frame(window)
        var found: [Pane] = []
        var looked = 0
        func look(_ element: Element, _ view: CGRect, _ depth: Int) {
            looked += 1
            guard looked < 1500, depth < 30 else { return }
            let role = text(element, "AXRole")
            let frame = frame(element)
            let shows = frame.isEmpty ? view : frame.intersection(view)
            switch role {
            case "AXWebArea":
                if !shows.isNull { found.append(Pane(kind: .web, element: element, frame: frame, view: shows)) }
                return
            case "AXTextArea":
                if !shows.isNull { found.append(Pane(kind: .text, element: element, frame: frame, view: shows)) }
                return
            case "AXMenuBar", "AXToolbar", "AXStaticText", "AXButton", "AXImage", "AXScrollBar",
                "AXRow", "AXCell":
                return
            default: break
            }
            let inside = role == "AXScrollArea" && !shows.isNull ? shows : view
            for child in elements(element, "AXChildren") { look(child, inside, depth + 1) }
        }
        look(window, bounds, 0)
        let ranked = found.sorted {
            $0.view.width * $0.view.height > $1.view.width * $1.view.height
        }
        return ranked.isEmpty
            ? [Pane(kind: .whole, element: window, frame: bounds, view: bounds)] : ranked
    }

    // MARK: Trees

    /// The most pieces read from one page. A page of formulas has one for
    /// every symbol, thirty thousand of them in an article, and a limit that
    /// is met stops the page in the middle of a sentence. This one is only
    /// there for a page that never ends.
    static let mostPieces = 120_000

    /// Copies a page out, or as much of it as there is time for.
    ///
    /// `stop` is asked every so often: the owner has gone to another tab, and
    /// the rest of this one is worth nothing. `partway` is given what there is
    /// of a long page once that goes past the bottom of `view`.
    static func copy(
        _ element: Element, most: Int = mostPieces, view: CGRect = .null,
        stop: () -> Bool = { false }, partway: ((Piece) -> Void)? = nil
    ) -> Piece? {
        let copier = Copier(element)
        let began = Date()
        var partway = partway
        while copier.step(most: most) {
            if stop() { return nil }
            if let show = partway, copier.isPast(view),
                copier.isLong || Date().timeIntervalSince(began) > long
            {
                partway = nil
                if let made = copier.made() { show(made) }
            }
        }
        return copier.made()
    }

    /// How long a page is read for before what is in view of it goes first.
    /// Most articles are all read by then, and are drawn once.
    private static let long = 0.2

    /// A text area's words with how they are set, as far as it says.
    static func styled(_ area: Element) -> [StyledRun] {
        let length = min((value(area, "AXNumberOfCharacters") as? NSNumber)?.intValue ?? 0, 400_000)
        var runs: [StyledRun] = []
        var from = 0
        while from < length {
            var range = CFRange(location: from, length: min(20_000, length - from))
            guard let asked = AXValueCreate(.cfRange, &range) else { break }
            var found: CFTypeRef?
            let error = AXUIElementCopyParameterizedAttributeValue(
                area, "AXAttributedStringForRange" as CFString, asked, &found)
            guard error == .success, let words = found as? NSAttributedString else { break }
            words.enumerateAttributes(in: NSRange(location: 0, length: words.length)) {
                attributes, range, _ in
                let font = attributes[NSAttributedString.Key("AXFont")] as? [String: Any]
                let name = (font?["AXFontName"] as? String ?? "").lowercased()
                runs.append(
                    StyledRun(
                        (words.string as NSString).substring(with: range),
                        size: (font?["AXFontSize"] as? NSNumber)?.doubleValue ?? 12,
                        bold: ["bold", "black", "heavy", "semibold", "-w7", "-w6"].contains {
                            name.contains($0)
                        },
                        italic: name.contains("italic") || name.contains("oblique"),
                        fixed: ["mono", "menlo", "courier", "consolas"].contains {
                            name.contains($0)
                        },
                        link: (attributes[NSAttributedString.Key("AXLink")] as? URL)?
                            .absoluteString ?? ""))
            }
            from += range.length
        }
        if runs.isEmpty {
            let plain = text(area, "AXValue")
            if !plain.isEmpty { runs = [StyledRun(plain)] }
        }
        return runs
    }

    /// The words nearest the top of what shows of a page, that are in the
    /// page's own paragraphs rather than in a bar pinned over them.
    static func wordsAtTop(
        of view: CGRect, in program: Element, among paragraphs: [String],
        stop: () -> Bool = { false }
    ) -> String? {
        var y = view.minY + 30
        while y < view.minY + min(view.height * 0.7, 520), !stop() {
            for across in [0.4, 0.6, 0.25] {
                var hit: Element?
                let x = view.minX + view.width * across
                guard
                    AXUIElementCopyElementAtPosition(program, Float(x), Float(y), &hit) == .success,
                    let hit
                else { continue }
                // A PDF's words keep the ends of the lines they were set in.
                let words = said(hit).split(whereSeparator: \.isWhitespace)
                    .joined(separator: " ")
                guard words.split(whereSeparator: \.isWhitespace).count >= 4 else { continue }
                let start = String(words.prefix(60))
                if let place = paragraphs.firstIndex(where: { $0.contains(start) }) {
                    return isOpening(place, of: paragraphs) ? "" : words
                }
            }
            y += 24
        }
        return nil
    }

    /// Whether a paragraph is so near the beginning that the reader has it on
    /// its first page, or nearly. The page is then opened at its title.
    static func isOpening(_ place: Int, of paragraphs: [String]) -> Bool {
        paragraphs[..<place].reduce(0) { $0 + $1.count } < 300
    }

    private static func said(_ element: Element) -> String {
        if text(element, "AXRole") == "AXStaticText" { return text(element, "AXValue").joined }
        for child in elements(element, "AXChildren").prefix(3)
        where text(child, "AXRole") == "AXStaticText" {
            return text(child, "AXValue").joined
        }
        return ""
    }
}
