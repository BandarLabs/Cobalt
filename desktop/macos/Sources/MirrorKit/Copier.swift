import ApplicationServices
import Foundation

/// Copies a page out of the program that shows it, one piece at a time.
///
/// Every piece is a question to another program and takes about a fifteenth
/// of a millisecond to be answered, most of it the way there and back. An
/// article is two or three thousand pieces and a long one with its comments is
/// more than ten. So several are asked for side by side, always the next ones
/// in the order the page is read, and what there is so far can be had at any
/// time: the part in front of the owner need not wait for the comments.
///
/// It is a list worked through and not a function that calls itself, because
/// pages are boxes in boxes for as deep as whoever made them liked.
final class Copier {
    /// What is asked of each piece, at once.
    private static let names =
        [
            "AXRole", "AXSubrole", "AXValue", "AXTitle", "AXDescription", "AXChildren", "AXFrame",
            "AXURL", "AXDOMIdentifier", "AXDOMClassList",
        ] as CFArray

    /// What a formula's part calls the mark above or below it when that is the
    /// upper one.
    private static let raised = [
        "AXMathSubscriptSuperscript": "AXMathSuperscript", "AXMathUnderOver": "AXMathOver",
    ]

    /// How many pieces are asked for at a time, and by how many threads. A
    /// browser answers on one thread, so more of them than this only wait.
    private static let batch = 32
    private static let threads = 4
    private static let deepest = 90

    private struct Node {
        var element: AXUIElement
        var depth: Int
        var piece: Piece?
        var below: Range<Int> = 0..<0
    }

    private struct Answer {
        var piece = Piece("AXGone")
        var children: [AXUIElement] = []
    }

    private var nodes: [Node]
    /// The pieces still to be asked for, the next of them last.
    private var ahead: [Int] = [0]
    private(set) var read = 0
    /// How far down the screen the words read so far reach.
    private var lowest = -CGFloat.infinity

    init(_ element: AXUIElement) {
        nodes = [Node(element: element, depth: 0)]
    }

    /// Whether a good part has been read and there is much more to come. What
    /// is known of already and not yet asked for has parts of its own.
    var isLong: Bool { read >= 1000 && ahead.count >= 500 }

    /// Whether what has been read goes past the bottom of what shows. Words
    /// that are further down are said to be right at the bottom edge.
    func isPast(_ view: CGRect) -> Bool { lowest >= view.maxY - 1 }

    /// Asks for the next pieces, and says whether there are any more.
    func step(most: Int) -> Bool {
        guard !ahead.isEmpty, read < most else {
            ahead = []
            return false
        }
        let next = Array(ahead.suffix(min(Self.batch, most - read)).reversed())
        ahead.removeLast(next.count)
        read += next.count
        var answers = [Answer](repeating: Answer(), count: next.count)
        let threads = min(Self.threads, next.count)
        answers.withUnsafeMutableBufferPointer { answers in
            nonisolated(unsafe) let answers = answers
            let nodes = nodes
            DispatchQueue.concurrentPerform(iterations: threads) { first in
                for at in stride(from: first, to: next.count, by: threads) {
                    answers[at] = Self.ask(nodes[next[at]].element)
                }
            }
        }
        // The last of them first, so that what is under the first is on top.
        for (index, answer) in zip(next, answers).reversed() {
            nodes[index].piece = answer.piece
            let frame = answer.piece.frame
            if answer.piece.role == "AXStaticText", frame.width > 0 {
                lowest = max(lowest, frame.minY)
            }
            let depth = nodes[index].depth + 1
            guard depth < Self.deepest, !answer.children.isEmpty else { continue }
            let start = nodes.count
            nodes.append(contentsOf: answer.children.map { Node(element: $0, depth: depth) })
            nodes[index].below = start..<nodes.count
            ahead.append(contentsOf: nodes[index].below.reversed())
        }
        return !ahead.isEmpty
    }

    /// The page as far as it has been read.
    func made() -> Piece? {
        // Parts always come after what they are part of, so going backwards
        // each piece is whole by the time it is put into another.
        var whole = nodes.map(\.piece)
        for index in nodes.indices.reversed() where !nodes[index].below.isEmpty {
            let parts = whole[nodes[index].below].compactMap { $0 }
            whole[index]?.children = Piece.spoken(parts)
            for below in nodes[index].below { whole[below] = nil }
        }
        return whole[0]
    }

    /// Words as this program keeps its own. The ones that come from another are
    /// in a form that is slow to look at letter by letter, and all that
    /// follows looks at every letter.
    private static func own(_ found: AnyObject) -> String {
        var words = found as? String ?? ""
        words.makeContiguousUTF8()
        return words.joined
    }

    private static func ask(_ element: AXUIElement) -> Answer {
        var values: CFArray?
        let error = AXUIElementCopyMultipleAttributeValues(
            element, names, AXCopyMultipleAttributeOptions(rawValue: 0), &values)
        guard error == .success, let found = values as? [AnyObject], found.count == 10 else {
            return Answer()
        }
        var piece = Piece(own(found[0]), subrole: own(found[1]))
        if let level = found[2] as? NSNumber, piece.role == "AXHeading" {
            piece.level = level.intValue
        }
        piece.value = own(found[2])
        piece.title = own(found[3])
        piece.label = own(found[4])
        if CFGetTypeID(found[6]) == AXValueGetTypeID() {
            AXValueGetValue(found[6] as! AXValue, .cgRect, &piece.frame)
        }
        piece.address = (found[7] as? URL)?.absoluteString ?? ""
        piece.domID = own(found[8])
        piece.domClass = (found[9] as? [AnyObject])?.map(own).joined(separator: " ") ?? ""
        // Text has parts of its own, a piece for each line it wraps to, which
        // say nothing it has not said.
        guard piece.role != "AXStaticText", let children = found[5] as? [AXUIElement] else {
            return Answer(piece: piece)
        }
        if children.count == 2, let above = raised[piece.subrole] {
            piece.label = Eyes.value(element, above) == nil ? "lowered" : "raised"
        }
        return Answer(piece: piece, children: children)
    }
}
