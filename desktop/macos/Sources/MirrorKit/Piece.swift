import CoreGraphics
import Foundation

extension String {
    /// The same words with every accent joined to its letter.
    ///
    /// Some pages write "ñ" as an "n" and a tilde to be put over it. Few
    /// typefaces place one well, and on the reader the two stood apart.
    var joined: String {
        // The marks to be put over a letter all begin with one of two bytes.
        let hasMark =
            utf8.withContiguousStorageIfAvailable { $0.contains { $0 == 0xCC || $0 == 0xCD } } ?? true
        return hasMark ? precomposedStringWithCanonicalMapping : self
    }
}

/// One thing on the screen as the accessibility tree describes it, copied out
/// so that everything decided about it can be decided away from the program
/// it came from, and held to an example in a test.
public struct Piece: Equatable, Sendable {
    public var role: String
    public var subrole: String
    /// What it says: the letters of a run of text, or all of a text area's.
    public var value: String
    public var title: String
    /// What it is called for somebody who cannot see it.
    public var label: String
    /// Where a link goes, or where a picture came from.
    public var address: String
    /// A heading's depth.
    public var level: Int
    /// In the screen's own points, from its top left.
    public var frame: CGRect
    public var domID: String
    public var domClass: String
    public var children: [Piece]

    public init(
        _ role: String, subrole: String = "", value: String = "", title: String = "",
        label: String = "", address: String = "", level: Int = 0, frame: CGRect = .zero,
        domID: String = "", domClass: String = "", children: [Piece] = []
    ) {
        self.role = role
        self.subrole = subrole
        self.value = value
        self.title = title
        self.label = label
        self.address = address
        self.level = level
        self.frame = frame
        self.domID = domID
        self.domClass = domClass
        self.children = children
    }

    /// The parts of one thing, with a word that is only drawn put back among
    /// the words it stands in.
    ///
    /// A number that rolls as it counts has no letters for anybody to copy.
    /// It is an empty box with a name, for somebody who cannot see it, and
    /// passed over as empty it left "Ran 5 commands" as two paragraphs with
    /// nothing between them. A name longer than a word describes the thing.
    static func spoken(_ parts: [Piece]) -> [Piece] {
        guard parts.count > 1, parts.contains(where: { $0.subrole == "AXEmptyGroup" }) else {
            return parts
        }
        return parts.indices.map { index in
            let piece = parts[index]
            let name = piece.title.isEmpty ? piece.label : piece.title
            guard piece.subrole == "AXEmptyGroup", (1...12).contains(name.count),
                !name.contains(where: \.isWhitespace),
                [index - 1, index + 1].contains(where: {
                    parts.indices.contains($0) && parts[$0].isWords(level: piece.frame)
                })
            else { return piece }
            return Piece("AXStaticText", value: name, frame: piece.frame)
        }
    }

    /// Whether this is a run of words on the line a box is on. A line that is
    /// out of sight has a place and no height to speak of: none in a page, and
    /// a single point in a list that scrolls inside its window.
    private func isWords(level box: CGRect) -> Bool {
        guard role == "AXStaticText", !value.isEmpty else { return false }
        if frame.height <= 1 || box.height <= 1 { return abs(frame.minY - box.minY) < 1 }
        return frame.minY < box.maxY - 4 && frame.maxY > box.minY + 4
    }

    /// The page without what is put in front of it and sold in it.
    var cleared: Piece { Adverts.removed(from: Notices.removed(from: self)) }
}
