import Foundation

/// Finds the advertisements in a page, and the banners in which a site asks
/// for a donation or speaks of cookies. They are marked, for the sake of the
/// programs that sell them and of people who cannot see them, and so can be
/// told from the pictures and the words that belong to the page.
enum Adverts {
    static func removed(from page: Piece) -> Piece { changed(page) ?? page }

    /// The page without them, or nothing when it has none, which is said once
    /// for each piece however deep in the page it is.
    private static func changed(_ page: Piece) -> Piece? {
        var children: [Piece]?
        for (index, child) in page.children.enumerated() {
            if isOne(child) {
                children = children ?? Array(page.children[..<index])
            } else if let without = changed(child) {
                children = (children ?? Array(page.children[..<index])) + [without]
            } else {
                children?.append(child)
            }
        }
        return children.map { children in
            var page = page
            page.children = children
            return page
        }
    }

    static func isOne(_ piece: Piece) -> Bool {
        guard isMarked(piece) else { return false }
        // A site can call the box round everything by such a name.
        return letters(in: piece, upTo: 1500) < 1500
    }

    private static let labels: Set<String> = [
        "ad", "ads", "advertisement", "advertisement content", "3rd party ad content",
    ]
    private static let classes: Set<String> = [
        "ad", "ads", "advert", "advertisement", "adsbygoogle",
    ]
    private static let servers = [
        "doubleclick.net", "googlesyndication.com", "amazon-adsystem.com", "adnxs.com",
        "flashtalking.com", "2mdn.net", "taboola.com", "outbrain.com",
    ]

    private static func isMarked(_ piece: Piece) -> Bool {
        if piece.domID.contains("google_ads") || isBanner(piece) { return true }
        // A single "Ad" is what a small link beside one says.
        if !piece.label.isEmpty, piece.label.utf8.count < 40,
            labels.contains(piece.label.lowercased().trimmingCharacters(in: .whitespaces))
        {
            return true
        }
        if piece.role == "AXWebArea" || piece.role == "AXImage",
            let host = URL(string: piece.address)?.host,
            servers.contains(where: { host == $0 || host.hasSuffix(".\($0)") })
        {
            return true
        }
        guard namesAnAd(piece.domClass) else { return false }
        return piece.domClass.lowercased().split(separator: " ").contains { name in
            classes.contains(String(name)) || name.hasPrefix("ad-slot")
                || name.hasSuffix("-ad-wrapper")
        }
    }

    /// Whether a box is a banner a site lays over its pages. One is named for
    /// what it is and for what it asks, and it takes both: a page about a
    /// donation has parts named for that too.
    private static func isBanner(_ piece: Piece) -> Bool {
        guard piece.role == "AXGroup" else { return false }
        if piece.domID == "centralNotice" { return true }
        let isLaid = holds(piece, banner)
        return isLaid && asked.contains { holds(piece, $0) }
    }

    private static let banner = Array("banner".utf8)
    private static let asked = ["fundrais", "donat", "cookie", "cc-window"].map { Array($0.utf8) }

    private static func holds(_ piece: Piece, _ word: [UInt8]) -> Bool {
        holds(piece.domClass, word) || holds(piece.domID, word)
    }

    /// Whether a name has a word in it, in either case. Every piece of a page
    /// is asked, and most have no names at all.
    private static func holds(_ name: String, _ word: [UInt8]) -> Bool {
        let bytes = name.utf8
        guard bytes.count >= word.count else { return false }
        return bytes.withContiguousStorageIfAvailable { bytes in
            (0...(bytes.count - word.count)).contains { at in
                bytes[at] | 0x20 == word[0] && word.indices.allSatisfy { bytes[at + $0] | 0x20 == word[$0] }
            }
        } ?? (name.range(of: String(decoding: word, as: UTF8.self), options: .caseInsensitive) != nil)
    }

    /// Whether any word in a piece's names begins with those two letters, which
    /// few do. The rest are not worth taking apart.
    private static func namesAnAd(_ names: String) -> Bool {
        var before: (UInt8, UInt8) = (0x20, 0x20)
        for byte in names.utf8 {
            let isStart = before.0 == 0x20 || before.0 == 0x2D
            if isStart, before.1 | 0x20 == 0x61, byte | 0x20 == 0x64 { return true }
            before = (before.1, byte)
        }
        return false
    }

    private static func letters(in piece: Piece, upTo most: Int) -> Int {
        var count = piece.value.utf16.count
        for child in piece.children where count < most {
            count += letters(in: child, upTo: most - count)
        }
        return count
    }
}
