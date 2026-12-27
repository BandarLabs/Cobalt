import CoreGraphics
import Foundation

/// A window whose words are only drawn: a book in a program that paints its
/// own pages, or a document a site draws on a canvas. There is nothing in it
/// to ask for, so it is looked at, the way a scanned page is.
struct Drawn {
    var written: Written
    var reading: Reading

    /// Whether a window may have more to read on it than it says. One that
    /// gives its words is taken at them, and a film's captions are not text.
    static func isLikely(_ page: Written, shows: Glance) -> Bool {
        page.film < 0.2 && (page.letters < 400 || shows.pictures > 0.35)
    }

    /// Reads the lines found in a picture of a window. Nothing when what was
    /// found is not sentences: a map and a spreadsheet have words on them too.
    init?(_ lines: [PdfLine], size: CGSize) {
        let sheet = PdfSheet(lines: Self.withoutBars(lines, size), pictures: [], strokes: [], size: size)
        let blocks = PdfLayout.blocks([sheet])
        func isRunning(_ block: PdfBlock) -> Bool {
            if case .paragraph(let runs) = block {
                return runs.reduce(0) { $0 + $1.text.count } >= PageWriter.sentence
            }
            return false
        }
        guard let first = blocks.firstIndex(where: isRunning),
            let last = blocks.lastIndex(where: isRunning)
        else { return nil }
        // A heading straight above the text belongs to it, and other short
        // lines above and below it do not.
        var from = first
        while from > 0, case .heading = blocks[from - 1] { from -= 1 }
        // A page ends in the middle of a sentence more often than not, and
        // its last line may be a short one.
        var to = last
        if to + 1 < blocks.count, case .paragraph(let runs) = blocks[to + 1],
            runs.reduce(0, { $0 + $1.text.count }) > 24
        {
            to += 1
        }
        guard
            let written = PdfReader.written(
                Array(blocks[from...to]), stop: { false }, drawn: { _ in nil })
        else { return nil }
        self.written = written
        let all = lines.reduce(0) { $0 + $1.text.count }
        guard written.prose >= 240, Double(written.prose) >= Double(all) * 0.5 else { return nil }
        reading = written.prose >= 450 ? .yes : .unsure
    }

    /// Leaves out the bar along the top and the count along the foot: short
    /// lines at the very edge, with more room between them and the text than
    /// there is in the text.
    private static func withoutBars(_ lines: [PdfLine], _ size: CGSize) -> [PdfLine] {
        lines.filter { line in
            let atTop = line.frame.midY < size.height * 0.08
            guard atTop || line.frame.midY > size.height * 0.92, line.text.count < 60 else {
                return true
            }
            let room = line.frame.insetBy(dx: -size.width, dy: 0)
                .offsetBy(dx: 0, dy: (atTop ? 1 : -1) * line.frame.height * 1.6)
            return lines.contains { $0 != line && $0.text.count >= 40 && $0.frame.intersects(room) }
        }
    }

    /// Names a page by how it begins. Turning a page in such a program
    /// changes nothing else that can be seen from outside.
    var name: String { String((written.paragraphs.first ?? "").prefix(80)) }
}
