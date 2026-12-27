import Foundation

/// Finds the notices a page puts in front of what it says: the question about
/// cookies, and the invitation to sign up.
///
/// They are answered on the Mac and are nothing to read, and there are often
/// more words in one than in the page behind it.
enum Notices {
    /// The page without them.
    static func removed(from page: Piece) -> Piece {
        var path: [Int] = []
        guard let found = look(page, at: &path).notice else { return page }
        return without(found, page)
    }

    /// What somebody is asked to press, by how it begins in the languages the
    /// question is most often put in.
    private static let answers = [
        "accept", "agree", "allow", "reject", "decline", "manage", "got it", "ok", "consent",
        "akzept", "zustimm", "ablehn", "einverstanden", "accetta", "rifiut", "acept", "rechaz",
        "aceit", "rejeit", "tout accepter", "refus", "continuer sans", "accepter", "akkoord",
        "weiger", "godta", "godk", "同意", "拒否", "接受", "동의",
    ]

    private struct Found {
        var letters = 0
        var asks = false
        var answers = false
        var title = false
        /// The smallest box that holds both the question and its answers.
        var notice: [Int]?
    }

    private static func look(_ piece: Piece, at path: inout [Int]) -> Found {
        var found = Found(letters: piece.value.utf16.count)
        if piece.role == "AXStaticText" {
            found.asks = asksAboutCookies(piece.value)
            return found
        }
        found.title = piece.role == "AXHeading" && piece.level == 1
        let isPressed = piece.role == "AXButton" || piece.role == "AXLink"
        var words = isPressed ? piece.title + piece.label : ""
        for (index, child) in piece.children.enumerated() {
            path.append(index)
            let inside = look(child, at: &path)
            path.removeLast()
            if inside.notice != nil && found.notice == nil { found.notice = inside.notice }
            found.letters += inside.letters
            found.asks = found.asks || inside.asks
            found.answers = found.answers || inside.answers
            found.title = found.title || inside.title
            if isPressed, words.count < 40 { words += child.value }
        }
        if isPressed {
            let said = words.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            found.answers = said.count < 40 && answers.contains { said.hasPrefix($0) }
        }
        let isDialog = ["AXApplicationDialog", "AXApplicationAlertDialog"].contains(piece.subrole)
        let isBox = piece.role == "AXGroup" || isDialog
        if found.asks && found.answers && isBox && !path.isEmpty {
            if isDialog || (found.notice == nil && !found.title && found.letters < 5000) {
                found.notice = path
            }
        }
        return found
    }

    /// Every word of every page is held against this one, so it is looked for
    /// in the bytes, by the only letter in it that is not common.
    private static func asksAboutCookies(_ words: String) -> Bool {
        let wanted = Array("cookie".utf8)
        return words.utf8.withContiguousStorageIfAvailable { bytes in
            guard bytes.count >= wanted.count else { return false }
            for at in 3..<(bytes.count - 2) where bytes[at] | 0x20 == wanted[3] {
                if zip(bytes[(at - 3)...], wanted).allSatisfy({ $0 | 0x20 == $1 }) { return true }
            }
            return false
        } ?? (words.range(of: "cookie", options: .caseInsensitive) != nil)
    }

    private static func without(_ path: [Int], _ piece: Piece) -> Piece {
        guard let next = path.first, piece.children.indices.contains(next) else { return piece }
        var piece = piece
        if path.count == 1 {
            piece.children.remove(at: next)
        } else {
            piece.children[next] = without(Array(path.dropFirst()), piece.children[next])
        }
        return piece
    }
}
