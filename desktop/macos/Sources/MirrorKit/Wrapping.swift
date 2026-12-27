import CoreGraphics
import Foundation

/// Lays words cut from a page out again across another width.
enum Wrapping {
    /// A word's place on the painted page, in dots, and the bottom of the
    /// line it was set on.
    struct Word: Equatable {
        var across: Range<Int>
        var down: Range<Int>
        var line: Int
        /// The first half of a word whose second half is next.
        var joins = false
    }

    struct Laid: Equatable {
        /// Each word with where its left and its line's bottom go.
        var words: [(word: Word, x: Int, line: Int)] = []
        var height = 0

        static func == (one: Laid, other: Laid) -> Bool {
            one.height == other.height && one.words.map(\.x) == other.words.map(\.x)
                && one.words.map(\.line) == other.words.map(\.line)
        }
    }

    static func lay(_ words: [Word], across width: Int, space: Int, pitch: Int) -> Laid {
        var rows: [[(Word, Int)]] = [[]]
        var x = 0
        var joined = false
        for (index, word) in words.enumerated() {
            // Both halves of a word go on the same line.
            let rest = word.joins && index + 1 < words.count ? words[index + 1].across.count : 0
            let wide = word.across.count
            if x > 0 && !joined && x + space + wide + rest > width {
                rows.append([])
                x = 0
            }
            if x > 0 { x += joined ? 0 : space }
            rows[rows.count - 1].append((word, x))
            x += wide
            joined = word.joins
        }
        var laid = Laid()
        var line = 0
        var below = 0
        for row in rows where !row.isEmpty {
            let over = row.map { $0.0.line - $0.0.down.lowerBound }.max() ?? 0
            // Lines keep their step unless something in one needs more room.
            line = laid.words.isEmpty ? over : max(line + pitch, line + below + over + 4)
            below = row.map { $0.0.down.upperBound - $0.0.line }.max() ?? 0
            laid.words += row.map { ($0.0, $0.1, line) }
        }
        laid.height = laid.words.isEmpty ? 0 : line + max(below, 0) + 2
        return laid
    }

    /// The lines from the top down, pieces beside each other made one.
    static func rows(_ lines: [PdfBlock.SetLine]) -> [PdfBlock.SetLine] {
        var rows: [PdfBlock.SetLine] = []
        for line in lines.sorted(by: { $0.base < $1.base }) {
            if let last = rows.last, line.base - last.base < last.frame.height * 0.55 {
                // The longer of the two is the line and the other hangs off it.
                let main = last.frame.width >= line.frame.width ? last : line
                rows[rows.count - 1] = PdfBlock.SetLine(
                    frame: last.frame.union(line.frame), base: main.base,
                    broken: last.broken || line.broken)
            } else {
                rows.append(line)
            }
        }
        return rows
    }
}

/// The greys of a painted page, and where there is anything on it.
struct Ink {
    let width: Int
    let height: Int
    private let greys: [UInt8]

    init?(_ context: CGContext) {
        guard let data = context.data, context.bytesPerRow == context.width else { return nil }
        width = context.width
        height = context.height
        greys = Array(
            UnsafeBufferPointer(
                start: data.bindMemory(to: UInt8.self, capacity: width * height),
                count: width * height))
    }

    init(width: Int, height: Int, greys: [UInt8]) {
        self.width = width
        self.height = height
        self.greys = greys
    }

    private func dark(_ x: Int, _ y: Int) -> Bool { greys[y * width + x] < 190 }

    /// The row with the least on it between two, the nearest to `near` when
    /// several have as little.
    func emptiest(from: Int, to: Int, near: Int) -> Int {
        var best = (row: min(max(near, 0), height), count: Int.max)
        for row in max(0, from)..<max(max(0, from) + 1, min(to, height)) where row < height {
            var count = 0
            for x in 0..<width where dark(x, row) { count += 1 }
            if count < best.count
                || count == best.count && abs(row - near) < abs(best.row - near)
            {
                best = (row, count)
            }
        }
        return best.row
    }

    /// Spans across a band with no gap in them as wide as `apart`.
    func words(in band: Range<Int>, apart: Int) -> [Range<Int>] {
        var spans: [Range<Int>] = []
        for x in 0..<width where band.contains(where: { dark(x, $0) }) {
            if let last = spans.last, x - last.upperBound < apart {
                spans[spans.count - 1] = last.lowerBound..<(x + 1)
            } else {
                spans.append(x..<(x + 1))
            }
        }
        // A dot of room, for the soft edge of a letter.
        return spans.map { max(0, $0.lowerBound - 1)..<min(width, $0.upperBound + 1) }
    }

    /// The rows of a band a span has anything on.
    func tall(_ span: Range<Int>, _ band: Range<Int>) -> Range<Int> {
        let rows = band.filter { y in span.contains { greys[y * width + $0] < 250 } }
        guard let first = rows.first, let last = rows.last else { return band }
        return first..<(last + 1)
    }

    /// A word without the short stroke it ends in.
    func withoutHyphen(_ span: Range<Int>, _ band: Range<Int>, thin: Int) -> Range<Int> {
        var x = span.upperBound - 1
        while x > span.lowerBound, !band.contains(where: { dark(x, $0) }) { x -= 1 }
        let end = x
        // The stroke is thin and level. The letter before may touch it.
        var top = Int.max
        var bottom = 0
        while x > span.lowerBound {
            let on = band.filter { dark(x, $0) }
            guard let first = on.first, let last = on.last else { break }
            let taller = max(bottom, last) - min(top, first)
            if taller > thin { break }
            top = min(top, first)
            bottom = max(bottom, last)
            x -= 1
        }
        guard end - x > thin else { return span }
        while x > span.lowerBound, !band.contains(where: { dark(x, $0) }) { x -= 1 }
        return span.lowerBound..<(x + 2)
    }

    func lay(_ laid: Wrapping.Laid, width across: Int) -> CGImage? {
        let wide = max(across, laid.words.map { $0.x + $0.word.across.count }.max() ?? 0)
        var out = [UInt8](repeating: 255, count: wide * laid.height)
        for (word, x, line) in laid.words {
            for y in word.down {
                let to = line + y - word.line
                guard to >= 0, to < laid.height else { continue }
                for (step, from) in word.across.enumerated() {
                    let at = to * wide + x + step
                    out[at] = min(out[at], greys[y * width + from])
                }
            }
        }
        guard let data = CGDataProvider(data: Data(out) as CFData) else { return nil }
        return CGImage(
            width: wide, height: laid.height, bitsPerComponent: 8, bitsPerPixel: 8,
            bytesPerRow: wide, space: CGColorSpaceCreateDeviceGray(),
            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.none.rawValue), provider: data,
            decode: nil, shouldInterpolate: true, intent: .defaultIntent)
    }
}
