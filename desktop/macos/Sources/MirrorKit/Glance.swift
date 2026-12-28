import CoreGraphics
import Foundation

/// What shows of a page at this moment, as shares of the part of the window
/// it has.
///
/// A site's first page can have an essay at the foot of it that nobody has
/// ever scrolled to. What is on the page says yes to reading, and what is on
/// the screen is a slogan, a map or a game.
public struct Glance: Equatable, Sendable {
    public var prose = 0.0
    public var pictures = 0.0
    public var controls = 0
    /// Paragraphs that show, whole or in part.
    public var paragraphs = 0

    public init() {}

    init(_ page: Piece, view: CGRect) {
        self.init(cleared: page.cleared, view: view)
    }

    init(cleared page: Piece, view: CGRect) {
        guard view.width > 0, view.height > 0 else { return }
        look(at: page, view)
    }

    private static let operated: Set<String> = [
        "AXButton", "AXTextField", "AXCheckBox", "AXRadioButton", "AXPopUpButton", "AXSlider",
        "AXComboBox", "AXMenuButton", "AXTabGroup",
    ]

    private mutating func look(at piece: Piece, _ view: CGRect) {
        func share(_ frame: CGRect) -> Double {
            let shows = frame.intersection(view)
            return shows.isNull ? 0 : shows.width * shows.height / (view.width * view.height)
        }
        if Self.operated.contains(piece.role) {
            if share(piece.frame) > 0 { controls += 1 }
            return
        }
        if piece.role == "AXImage" || piece.role == "AXCanvas" || piece.subrole == "AXVideo" {
            // An icon says nothing either way.
            if piece.frame.width > 60 { pictures += share(piece.frame) }
            return
        }
        if piece.role == "AXHeading" || piece.role == "AXLink" { return }
        if Self.isParagraph(piece) {
            let shows = share(piece.frame)
            prose += shows
            if shows > 0 { paragraphs += 1 }
            return
        }
        piece.children.forEach { look(at: $0, view) }
    }

    private static let blocks: Set<String> = [
        "AXHeading", "AXList", "AXTable", "AXImage", "AXTextArea", "AXWebArea",
    ]

    /// A box whose own words are most of what is in it, with whatever links
    /// there are among them. A box with a table or headings in it has
    /// paragraphs in it at most, and is not one.
    private static func isParagraph(_ piece: Piece) -> Bool {
        guard piece.role == "AXGroup" else { return false }
        let bare = piece.children.filter { $0.role == "AXStaticText" }.map(\.value.count)
        let words = bare.reduce(0, +)
        guard words >= 60, bare.contains(where: { $0 >= 30 }), !holdsBlock(piece) else {
            return false
        }
        return words * 2 >= letters(in: piece)
    }

    private static func holdsBlock(_ piece: Piece) -> Bool {
        piece.children.contains { blocks.contains($0.role) || holdsBlock($0) }
    }

    private static func letters(in piece: Piece) -> Int {
        piece.role == "AXStaticText"
            ? piece.value.count : piece.children.reduce(0) { $0 + letters(in: $1) }
    }

    /// Whether a point is on the words of the page, and not on a picture, a
    /// button or a headline that leads somewhere.
    static func isText(at point: CGPoint, in page: Piece) -> Bool {
        if page.role == "AXStaticText" {
            return page.value.count > 20 && page.frame.contains(point)
        }
        if page.role == "AXLink" || operated.contains(page.role) { return false }
        return page.children.contains { isText(at: point, in: $0) }
    }
}
