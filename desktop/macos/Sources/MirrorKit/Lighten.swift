import CoreGraphics

/// Draws the dark windows of a picture as light ones.
///
/// A window set white on black is easy on the eyes on a screen that glows. On
/// paper it is a black slab, slow to draw and hard to read at the size of a
/// picture of the desktop. Its greys are turned over, and whatever in it is a
/// photograph, or was light already, stays as it was: a face turned over is a
/// negative.
enum Lighten {
    /// A picture in greys, a byte each, a row after a row.
    struct Greys {
        var bytes: [UInt8]
        let width: Int
        let height: Int
    }

    /// Whole points of a picture, the last of them left out.
    struct Box: Equatable {
        var left: Int
        var top: Int
        var right: Int
        var bottom: Int
        var width: Int { right - left }
        var height: Int { bottom - top }
    }

    /// The side of a square looked at as one thing.
    private static let step = 8
    /// The least of a photograph, in squares either way. Smaller than this
    /// are icons, and letters of a heading.
    private static let leastSide = 5
    /// How far a corner of a window may be rounded.
    private static let corner = 24
    /// A grey no darker than this is light.
    private static let light = 140

    /// `windows` are where they are in the picture, front to back.
    static func windows(of picture: inout Greys, _ windows: [CGRect]) {
        let boxes = windows.map { frame in
            Box(
                left: max(0, Int(frame.minX.rounded())), top: max(0, Int(frame.minY.rounded())),
                right: min(picture.width, Int(frame.maxX.rounded())),
                bottom: min(picture.height, Int(frame.maxY.rounded())))
        }
        // Whose every point is, by how far back the window is. Nobody's is
        // the desktop, which is white already.
        var owner = [UInt8](repeating: 255, count: picture.width * picture.height)
        for (index, box) in boxes.enumerated().reversed() where box.width > 0 && box.height > 0 {
            guard index < 255 else { continue }
            for y in box.top..<box.bottom {
                let row = y * picture.width
                for x in box.left..<box.right { owner[row + x] = UInt8(index) }
            }
        }
        for (index, box) in boxes.enumerated() where box.width > 40 && box.height > 40 {
            guard index < 255 else { break }
            lighten(&picture, box, owner, UInt8(index))
        }
    }

    private static func lighten(
        _ picture: inout Greys, _ box: Box, _ owner: [UInt8], _ mine: UInt8
    ) {
        var counts = [Int](repeating: 0, count: 256)
        for y in box.top..<box.bottom {
            let row = y * picture.width
            for x in box.left..<box.right where owner[row + x] == mine {
                counts[Int(picture.bytes[row + x])] += 1
            }
        }
        let all = counts.reduce(0, +)
        guard all > 0, grey(below: 0.5, in: counts, of: all) < 100 else { return }
        let box = inside(of: picture, box)
        let photographs = photographs(in: picture, box, owner, mine)
        // The grey there is most of becomes the paper, clean and white, and
        // the lightest words become the ink. A panel darker than the rest is
        // told from it by the line round it, as it is on paper.
        let paper = counts[...100].indices.max { counts[$0] < counts[$1] } ?? 0
        let turned: [UInt8] = (0..<256).map { (grey: Int) -> UInt8 in
            let above = max(0, grey - paper)
            return UInt8(255 - above * 255 / (255 - paper))
        }
        let outside = corners(of: picture, box)
        for y in box.top..<box.bottom {
            let row = y * picture.width
            var x = box.left
            while x < box.right {
                if let photograph = photographs.first(where: {
                    $0.top <= y && y < $0.bottom && $0.left <= x && x < $0.right
                }) {
                    x = photograph.right
                    continue
                }
                if owner[row + x] == mine, !outside.contains(row + x) {
                    picture.bytes[row + x] = turned[Int(picture.bytes[row + x])]
                }
                x += 1
            }
        }
    }

    /// The grey that `share` of the points are no lighter than.
    private static func grey(below share: Double, in counts: [Int], of all: Int) -> Int {
        var seen = 0
        for (grey, count) in counts.enumerated() {
            seen += count
            if Double(seen) >= Double(all) * share { return grey }
        }
        return 255
    }

    // MARK: Photographs

    /// The parts of a window that are left as they are.
    ///
    /// Words are on something flat, and most of any small square of them is
    /// that one grey. A photograph has no such grey. It may have a flat sky,
    /// so what is found is made into the whole of the rectangle it nearly
    /// fills.
    static func photographs(
        in picture: Greys, _ box: Box, _ owner: [UInt8], _ mine: UInt8
    ) -> [Box] {
        let across = box.width / step
        let down = box.height / step
        guard across >= leastSide, down >= leastSide else { return [] }
        var kept = [Bool](repeating: false, count: across * down)
        for row in 0..<down {
            for column in 0..<across {
                kept[row * across + column] = isLeft(
                    picture, owner, mine,
                    Box(
                        left: max(box.left, box.left + column * step - step / 2),
                        top: max(box.top, box.top + row * step - step / 2),
                        right: min(box.right, box.left + (column + 1) * step + step / 2),
                        bottom: min(box.bottom, box.top + (row + 1) * step + step / 2)))
            }
        }
        var found: [Box] = []
        for start in kept.indices where kept[start] {
            var part = Box(left: across, top: down, right: 0, bottom: 0)
            var size = 0
            var waiting = [start]
            kept[start] = false
            while let square = waiting.popLast() {
                let (row, column) = (square / across, square % across)
                size += 1
                part.left = min(part.left, column)
                part.right = max(part.right, column + 1)
                part.top = min(part.top, row)
                part.bottom = max(part.bottom, row + 1)
                for (y, x) in [(row - 1, column), (row + 1, column), (row, column - 1), (row, column + 1)]
                where y >= 0 && y < down && x >= 0 && x < across && kept[y * across + x] {
                    kept[y * across + x] = false
                    waiting.append(y * across + x)
                }
            }
            guard part.width >= leastSide, part.height >= leastSide,
                size * 10 >= part.width * part.height * 6
            else { continue }
            let whole = Box(
                left: box.left + part.left * step, top: box.top + part.top * step,
                right: box.left + part.right * step, bottom: box.top + part.bottom * step)
            found.append(edges(of: whole, in: picture, within: box))
        }
        return found
    }

    /// Whether a small square is of a photograph, or light already.
    private static func isLeft(
        _ picture: Greys, _ owner: [UInt8], _ mine: UInt8, _ square: Box
    ) -> Bool {
        var counts = [Int](repeating: 0, count: 32)
        var all = 0
        for y in square.top..<square.bottom {
            let row = y * picture.width
            for x in square.left..<square.right where owner[row + x] == mine {
                counts[Int(picture.bytes[row + x]) / 8] += 1
                all += 1
            }
        }
        guard all * 2 > square.width * square.height else { return false }
        // Two greys side by side count as one, since a flat grey can fall on
        // the line between them.
        let most = (0..<31).map { counts[$0] + counts[$0 + 1] }.max() ?? 0
        // Words, however close they are set, leave most of a square dark.
        let lit = counts[(light / 8)...].reduce(0, +)
        return most * 5 < all * 2 || lit * 2 > all
    }

    /// Moves the sides of a rectangle found in squares to where the picture
    /// in it ends, which is where the dark round it begins.
    private static func edges(of found: Box, in picture: Greys, within box: Box) -> Box {
        var counts = [Int](repeating: 0, count: 256)
        let wide = Box(
            left: max(box.left, found.left - 2 * step), top: max(box.top, found.top - 2 * step),
            right: min(box.right, found.right + 2 * step),
            bottom: min(box.bottom, found.bottom + 2 * step))
        for y in wide.top..<wide.bottom {
            for x in wide.left..<wide.right
            where y < found.top || y >= found.bottom || x < found.left || x >= found.right {
                counts[Int(picture.bytes[y * picture.width + x])] += 1
            }
        }
        guard let round = counts.indices.max(by: { counts[$0] < counts[$1] }),
            counts[round] > 0
        else { return found }
        /// Whether a line of points is of the dark round the picture.
        func isRound(_ points: [Int]) -> Bool {
            // Panels next to each other in a dark window are nearly alike.
            let most = round < 100 ? round + 24 : round + 6
            let least = round < 100 ? 0 : round - 6
            let near = points.filter { (least...most).contains(Int(picture.bytes[$0])) }.count
            return near * 10 >= points.count * 8
        }
        func column(_ x: Int) -> [Int] {
            (found.top..<found.bottom).map { $0 * picture.width + x }
        }
        func row(_ y: Int) -> [Int] { (found.left..<found.right).map { y * picture.width + $0 } }
        var made = found
        while made.left > wide.left, !isRound(column(made.left - 1)) { made.left -= 1 }
        while made.left < found.left + step, isRound(column(made.left)) { made.left += 1 }
        while made.right < wide.right, !isRound(column(made.right)) { made.right += 1 }
        while made.right > found.right - step, isRound(column(made.right - 1)) { made.right -= 1 }
        while made.top > wide.top, !isRound(row(made.top - 1)) { made.top -= 1 }
        while made.top < found.top + step, isRound(row(made.top)) { made.top += 1 }
        while made.bottom < wide.bottom, !isRound(row(made.bottom)) { made.bottom += 1 }
        while made.bottom > found.bottom - step, isRound(row(made.bottom - 1)) { made.bottom -= 1 }
        return made
    }

    // MARK: Edges and corners

    /// A dark window's frame without the desktop at its sides. The window
    /// seldom begins on a whole point of the picture, and the light one left
    /// inside its frame would be a black line down the side of it.
    private static func inside(of picture: Greys, _ box: Box) -> Box {
        func isDesktop(_ points: [Int]) -> Bool {
            points.filter { Int(picture.bytes[$0]) >= light }.count * 10 > points.count * 6
        }
        func column(_ x: Int) -> [Int] {
            (box.top..<box.bottom).map { $0 * picture.width + x }
        }
        func row(_ y: Int) -> [Int] { (box.left..<box.right).map { y * picture.width + $0 } }
        var made = box
        for _ in 0..<2 {
            if isDesktop(column(made.left)) { made.left += 1 }
            if isDesktop(column(made.right - 1)) { made.right -= 1 }
            if isDesktop(row(made.top)) { made.top += 1 }
            if isDesktop(row(made.bottom - 1)) { made.bottom -= 1 }
        }
        return made
    }

    /// The points inside a window's frame that are outside its rounded
    /// corners. The light desktop shows there, and turned over it would be
    /// four black specks.
    private static func corners(of picture: Greys, _ box: Box) -> Set<Int> {
        var found: Set<Int> = []
        for (x, y, right, down) in [
            (box.left, box.top, 1, 1), (box.right - 1, box.top, -1, 1),
            (box.left, box.bottom - 1, 1, -1), (box.right - 1, box.bottom - 1, -1, -1),
        ] {
            // Each row runs on from the corner until the window begins, and
            // the first that is window from its start ends it.
            for away in 0..<min(corner, box.height) {
                let row = (y + away * down) * picture.width
                var along = 0
                while along < min(corner, box.width),
                    Int(picture.bytes[row + x + along * right]) >= light
                {
                    found.insert(row + x + along * right)
                    along += 1
                }
                if along == 0 { break }
            }
        }
        return found
    }
}
