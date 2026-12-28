import Foundation

/// A browser's own PDF viewer, found in the page it is shown as.
///
/// The address does not always say: a paper's can end in its number, and a
/// bank's in a question. The viewer is a page of the browser's own inside the
/// page, and that is the same wherever the document came from.
struct Viewer: Equatable {
    /// The page it is at, counted from nothing, when it says.
    var page: Int?

    init?(in tree: Piece) {
        guard let viewer = Self.find(in: tree, depth: 0) else { return nil }
        page = Self.number(in: viewer)
    }

    /// The one in Chrome and everything built on it, by the name it has there.
    private static let chromes = "chrome-extension://mhjfbmdgcfjbbpaeojofohoefgiehjai"

    private static func find(in piece: Piece, depth: Int) -> Piece? {
        // It is at the top of its page, so a long article is not searched.
        guard depth < 8 else { return nil }
        if piece.role == "AXWebArea", piece.address.hasPrefix(chromes) { return piece }
        // Firefox draws its own out of ordinary boxes and names them.
        if piece.domID == "outerContainer", holds("viewerContainer", in: piece, depth: 0) {
            return piece
        }
        for child in piece.children {
            if let found = find(in: child, depth: depth + 1) { return found }
        }
        return nil
    }

    private static func holds(_ name: String, in piece: Piece, depth: Int) -> Bool {
        depth < 5
            && (piece.domID == name
                || piece.children.contains { holds(name, in: $0, depth: depth + 1) })
    }

    private static func number(in piece: Piece) -> Int? {
        if piece.role == "AXTextField", ["pageSelector", "pageNumber"].contains(piece.domID) {
            return Int(piece.value).flatMap { $0 > 0 ? $0 - 1 : nil }
        }
        // The pages themselves come after the bar, and have no such field.
        for child in piece.children {
            if let found = number(in: child) { return found }
        }
        return nil
    }
}
