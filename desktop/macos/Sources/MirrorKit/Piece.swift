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

    /// The page without what is put in front of it and sold in it.
    var cleared: Piece { Adverts.removed(from: Notices.removed(from: self)) }
}
