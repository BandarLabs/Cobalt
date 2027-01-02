import AppKit
import CoreGraphics
import Foundation
import PDFKit

/// A PDF read as something that flows, from the words in the file itself.
public final class PdfReader {
    public struct Made {
        public var written: Written
        /// Where the figures were drawn to, for the page to name them by.
        public var folder: URL
        /// Pages shown as pictures of themselves: scans, and pages whose fonts
        /// say nothing about their letters.
        public var blind: [Int]
        public var pages: Int
        public var title: String
        /// The first words of each page that are in what was written, for
        /// going to a page when all that is known is its number.
        public var openings: [Int: String] = [:]
    }

    private let document: PDFDocument
    private let file: URL
    /// Pages already read, from the file and by looking.
    private var sheets: [Int: PdfSheet] = [:]
    private var looked: [Int: PdfSheet] = [:]
    /// Pages the page model has written out, as it wrote them.
    private var scripts: [Int: String] = [:]
    /// Pages it was no help with.
    private var refused: Set<Int> = []
    /// Pictures already drawn, by name, and the folder they are in.
    private var drawn: (folder: URL, sizes: [String: (width: Int, height: Int)])?

    public init?(_ file: URL) {
        guard let document = PDFDocument(url: file), !document.isLocked, document.pageCount > 0
        else { return nil }
        self.document = document
        self.file = file
    }

    public var pageCount: Int { document.pageCount }

    /// Reads the pages in `range`, drawing figures into `folder`.
    ///
    /// A page with no words in it is a picture of itself until `looking`,
    /// which takes seconds a page and may not work. Nobody waits for that to
    /// see the page.
    public func read(
        _ range: Range<Int>, into folder: URL, looking: Bool = false,
        stop: () -> Bool = { false }
    ) -> Made? {
        var sheets: [PdfSheet] = []
        var blind: [Int] = []
        let pages = range.clamped(to: 0..<document.pageCount)
        for number in pages {
            if stop() { return nil }
            autoreleasepool {
                guard let sheet = known(number) else { return }
                guard Self.isBlind(sheet) else {
                    sheets.append(sheet)
                    return
                }
                if looking, looked[number] == nil { looked[number] = seen(number, sheet.size) }
                if let seen = looked[number] {
                    sheets.append(seen)
                } else {
                    blind.append(number)
                    sheets.append(
                        PdfSheet(
                            lines: [], pictures: [CGRect(origin: .zero, size: sheet.size)],
                            strokes: [], size: sheet.size, scanned: true))
                }
            }
        }
        let furniture = PdfLayout.repeated(sheets)
        var written: [Int: [PdfBlock]] = [:]
        for (index, number) in pages.enumerated() where index < sheets.count {
            if let script = scripts[number] {
                written[index] = Script.blocks(
                    script, page: index, sheet: sheets[index], furniture: furniture)
            }
        }
        let blocks = PdfLayout.blocks(sheets, written: written).map { block -> PdfBlock in
            switch block {
            case .picture(let page, let area, let formula):
                return .picture(page: page + range.lowerBound, area: area, formula: formula)
            case .typeset(let page, let lines):
                return .typeset(page: page + range.lowerBound, lines: lines)
            default: return block
            }
        }
        let title = self.title(blocks)
        guard let written = write(blocks, titled: title, body: PdfLayout.bodySize(sheets), into: folder, stop: stop)
        else { return nil }
        var openings: [Int: String] = [:]
        for (index, number) in pages.enumerated() where index < sheets.count {
            openings[number] = Self.opening(of: sheets[index], in: written.paragraphs)
        }
        return Made(
            written: written, folder: folder, blind: blind, pages: document.pageCount,
            title: title, openings: openings)
    }

    /// The first line of a page that can be found again in what was written.
    static func opening(of sheet: PdfSheet, in paragraphs: [String]) -> String? {
        for line in sheet.lines {
            // Its last word may have been broken off at the edge.
            let words = line.runs.map(\.text).joined().split(whereSeparator: \.isWhitespace)
                .dropLast().joined(separator: " ")
            guard words.count > 24 else { continue }
            if paragraphs.contains(where: { $0.contains(words) }) { return words }
        }
        return nil
    }

    private func known(_ number: Int) -> PdfSheet? {
        if let sheet = sheets[number] { return sheet }
        let sheet = document.page(at: number).map(Self.sheet)
        sheets[number] = sheet
        return sheet
    }

    // MARK: The page model

    /// Whether the page model would make more of a page than has been made of
    /// it: a scan, or a page with formulas or a table in it, which without
    /// the model are shown as they were drawn.
    public func isHard(_ number: Int) -> Bool {
        guard scripts[number] == nil, !refused.contains(number), let sheet = known(number)
        else { return false }
        if Self.isBlind(sheet) { return true }
        return PdfLayout.blocks([sheet]).contains { block in
            switch block {
            case .typeset, .picture(_, _, formula: true): return true
            case .caption(let runs):
                return runs.map(\.text).joined().hasPrefix("Table")
            default: return false
            }
        }
    }

    /// Has the model write a page out, and keeps what it wrote if that is the
    /// page. Says whether there is anything new to show.
    public func improve(_ number: Int, with scribe: Scribe, stop: @escaping () -> Bool) -> Bool {
        guard let sheet = known(number) else { return false }
        let size = sheet.size
        // The width the model reads best at for how long it takes.
        let scale = min(1300 / size.width, 1700 / size.height)
        guard
            let image = paint(number, CGRect(origin: .zero, size: size), scale, whole: true)?
                .makeImage()
        else { return false }
        if Self.isBlind(sheet), looked[number] == nil { looked[number] = seen(number, size) }
        guard let script = scribe.write(image, stop: stop) else {
            if !stop() { refused.insert(number) }
            return false
        }
        let known = Self.isBlind(sheet) ? looked[number] ?? sheet : sheet
        let blocks = Script.blocks(script, page: number, sheet: known)
        guard Script.agrees(blocks, with: known, least: Self.isBlind(sheet) ? 0.75 : 0.85) else {
            refused.insert(number)
            return false
        }
        scripts[number] = script
        return true
    }

    /// A page with no words in it, read by looking at it.
    private func seen(_ number: Int, _ size: CGSize) -> PdfSheet? {
        // Two hundred dots to the inch or so, which is where reading by eye
        // stops getting better.
        let scale = min(2.8, 2600 / max(size.width, size.height))
        guard
            let image = paint(
                number, CGRect(origin: .zero, size: size), scale, whole: true)?.makeImage(),
            let lines = Sight.lines(image, size: size), !lines.isEmpty
        else { return nil }
        return PdfSheet(lines: lines, pictures: [], strokes: [], size: size)
    }

    /// The lines of one page and where each was put, for finding out why a
    /// page was read as it was.
    public func lines(_ number: Int) -> String {
        guard let page = document.page(at: number) else { return "" }
        return Self.sheet(page).lines.map {
            String(
                format: "%4.0f %4.0f %4.0fx%2.0f size %4.1f ", $0.frame.minX, $0.frame.minY,
                $0.frame.width, $0.frame.height, $0.size) + $0.text.prefix(70)
        }.joined(separator: "\n")
    }

    /// The document's name for itself, or the largest line on its first page,
    /// or the file's name.
    private func title(_ blocks: [PdfBlock]) -> String {
        let said = (document.documentAttributes?[PDFDocumentAttribute.titleAttribute] as? String)?
            .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let words = said.split(separator: " ").count
        if words >= 2, !said.lowercased().hasPrefix("microsoft word"), !said.contains(".doc") {
            return said
        }
        for block in blocks.prefix(6) {
            if case .heading(1, let runs) = block {
                return runs.map(\.text).joined().trimmingCharacters(in: .whitespaces)
            }
        }
        return Engine.name(file.lastPathComponent)
    }

    /// Too few words for a page, or words that are not words: a font with no
    /// table of its letters gives marks from nowhere in place of them.
    private static func isBlind(_ sheet: PdfSheet) -> Bool {
        let text = sheet.lines.map(\.text).joined()
        let marks = text.unicodeScalars.filter { !$0.properties.isWhitespace }
        if marks.count < 16 { return !sheet.pictures.isEmpty || !sheet.strokes.isEmpty }
        let odd = marks.filter {
            $0.properties.generalCategory == .privateUse || $0 == "\u{FFFD}"
                || $0.properties.generalCategory == .control
                || $0.properties.generalCategory == .unassigned
        }
        return odd.count * 5 > marks.count
    }

    // MARK: Reading a page

    static func sheet(_ page: PDFPage) -> PdfSheet {
        let box = page.bounds(for: .cropBox)
        let scan = page.pageRef.map(PdfScan.read) ?? PdfScan()
        // From the top left, as pages are read.
        func turned(_ frame: CGRect) -> CGRect {
            CGRect(
                x: frame.minX - box.minX, y: box.maxY - frame.maxY, width: frame.width,
                height: frame.height)
        }
        let whole = CGRect(origin: .zero, size: box.size)
        var sheet = PdfSheet(lines: [], pictures: [], strokes: [], size: box.size)
        sheet.pictures = scan.pictures.map { turned($0).intersection(whole) }.filter { !$0.isNull }
        sheet.strokes = scan.strokes.map { turned($0).intersection(whole) }.filter { !$0.isNull }
        guard page.rotation == 0, let words = page.attributedString else { return sheet }
        let shows = Dictionary(grouping: scan.shows) { Int(($0.at.y / 4).rounded(.down)) }
        let text = words.string as NSString
        var taken: [(base: CGFloat, across: ClosedRange<CGFloat>)] = []
        var drawn = -1
        var at = 0
        while at < text.length {
            let range = text.lineRange(for: NSRange(location: at, length: 0))
            at = NSMaxRange(range)
            guard let bounds = page.selection(for: range)?.bounds(for: page), bounds.width > 0,
                bounds.height > 0
            else { continue }
            var near: [PdfScan.Show] = []
            let low = Int((bounds.minY - 4) / 4)
            let high = Int((bounds.maxY + 4) / 4)
            for band in low...max(low, high) {
                for show in shows[band] ?? []
                where show.at.x > bounds.minX - 3 && show.at.x < bounds.maxX + 3
                    // Tight lines stand close: only what stands inside this one.
                    && show.at.y > bounds.minY - 1.5 && show.at.y < bounds.maxY - 1
                {
                    near.append(show)
                }
            }
            near.sort { $0.at.x < $1.at.x }
            let size = Self.size(words, range)
            var frame = bounds
            if let (base, order) = baseline(range, bounds, size, near, taken, drawn, page) {
                drawn = order
                taken.append((base, bounds.minX...bounds.maxX))
                near = near.filter { abs($0.at.y - base) < size * 0.9 }
                // One font of symbols can claim a line several lines tall. A
                // line is as tall as its letters.
                frame = CGRect(
                    x: bounds.minX, y: base - size * 0.22, width: bounds.width,
                    height: size * 0.95)
            }
            if let line = line(words, range, size, near, page) {
                sheet.lines.append(PdfLine(runs: line.runs, size: line.size, frame: turned(frame)))
            }
        }
        return sheet
    }

    /// The size most of a line is set in.
    private static func size(_ words: NSAttributedString, _ range: NSRange) -> CGFloat {
        var sizes: [CGFloat: Int] = [:]
        words.enumerateAttribute(.font, in: range) { font, range, _ in
            sizes[(font as? NSFont)?.pointSize ?? 0, default: 0] += range.length
        }
        // Small capitals are capitals in two sizes, and the larger is the
        // size the line is set in.
        let letters = (words.string as NSString).substring(with: range).filter(\.isLetter)
        if letters.count > 2, letters.allSatisfy(\.isUppercase) { return sizes.keys.max() ?? 0 }
        return sizes.max { ($0.value, $0.key) < ($1.value, $1.key) }?.key ?? 0
    }

    /// Finds the line the letters stand on.
    ///
    /// Several lines may run through the box the system gives, all starting
    /// at the same margin. The right one is the line whose pieces start where
    /// these letters do, and that no line above has been given.
    private static func baseline(
        _ range: NSRange, _ bounds: CGRect, _ size: CGFloat, _ shows: [PdfScan.Show],
        _ taken: [(base: CGFloat, across: ClosedRange<CGFloat>)], _ drawn: Int, _ page: PDFPage
    ) -> (base: CGFloat, order: Int)? {
        guard size > 0 else { return nil }
        // A piece cut from a line of maths may open with an index. The first
        // letter of full size is the first that stands on the line.
        var anchor = bounds.minX
        page.attributedString?.enumerateAttribute(.font, in: range) { font, part, stop in
            guard ((font as? NSFont)?.pointSize ?? 0) > size * 0.95 else { return }
            let first = box(part.location, page)
            if first.width > 0 { anchor = first.minX }
            stop.pointee = true
        }
        // Closer than a letter is wide, or an index hung on the first would
        // count as a start.
        let starts = shows.filter { abs($0.at.x - anchor) < size * 0.22 }
            .sorted { $0.order < $1.order }
        var candidates: [(base: CGFloat, order: Int)] = []
        for show in starts where !candidates.contains(where: { abs($0.base - show.at.y) < 0.4 }) {
            candidates.append((show.at.y, show.order))
        }
        let left = candidates.filter { candidate in
            !taken.contains {
                abs($0.base - candidate.base) < 0.4
                    && $0.across.overlaps(bounds.minX + 1...max(bounds.maxX, bounds.minX + 1))
            }
        }
        guard left.count > 1 else { return left.first ?? candidates.first }
        let letters = (range.location..<NSMaxRange(range)).map { box($0, page).minX }
        let scored = left.map { candidate -> (base: CGFloat, order: Int, score: Double) in
            let row = shows.filter { abs($0.at.y - candidate.base) < size * 0.5 }
            let met = row.filter { show in letters.contains { abs($0 - show.at.x) < 0.6 } }.count
            return (candidate.base, candidate.order, Double(met) / Double(max(row.count, 1)))
        }
        // Pages are drawn a line after another nearly always, so the next to
        // have been drawn is the one, unless it does not fit at all.
        let next =
            scored.first { $0.order > drawn && $0.score > 0.3 }
            ?? scored.max { $0.score < $1.score }!
        return (next.base, next.order)
    }

    private static func line(
        _ words: NSAttributedString, _ range: NSRange, _ size: CGFloat,
        _ shows: [PdfScan.Show], _ page: PDFPage
    ) -> (runs: [PdfLine.Run], size: CGFloat)? {
        let text = words.string as NSString
        var parts: [(range: NSRange, size: CGFloat)] = []
        words.enumerateAttribute(.font, in: range) { font, range, _ in
            parts.append((range, (font as? NSFont)?.pointSize ?? 0))
        }
        let letters = text.substring(with: range).filter(\.isLetter)
        let capitals = letters.count > 2 && letters.allSatisfy(\.isUppercase)
        var base: CGFloat?
        var pieces: [(range: NSRange, size: CGFloat, show: PdfScan.Show?)] = []
        for part in parts {
            for piece in split(part.range, shows, page) {
                pieces.append((piece.range, part.size, piece.show))
                if base == nil, abs(part.size - size) < 0.6 { base = piece.show?.at.y }
            }
        }
        var runs: [PdfLine.Run] = []
        var end: CGFloat?
        for piece in pieces {
            var words = text.substring(with: piece.range)
            words.removeAll { $0.isNewline }
            guard !words.isEmpty else { continue }
            var run = PdfLine.Run(text: words.joined)
            let font = Face(piece.show?.font ?? "")
            run.bold = font.bold
            run.italic = font.italic
            run.maths = font.maths
            if !capitals, piece.size < size * 0.9, let base, let baseline = piece.show?.at.y {
                let up = baseline - base
                run.raised = up > size * 0.12 ? 1 : up < -size * 0.05 ? -1 : 0
            }
            // Where the font changes, the reader takes a space for part of the
            // change. The room it left is still there.
            let from = box(piece.range.location, page)
            let start = max(from.minX, piece.show.map { min($0.at.x, from.maxX) } ?? 0)
            if let end, from.width > 0, start - end > size * 0.1,
                runs.last?.text.last?.isWhitespace == false, words.first?.isWhitespace == false
            {
                runs[runs.count - 1].text += " "
            }
            let to = box(NSMaxRange(piece.range) - 1, page)
            end = to.width > 0 ? to.maxX : nil
            if let last = runs.last, last.bold == run.bold, last.italic == run.italic,
                last.maths == run.maths, last.raised == run.raised
            {
                runs[runs.count - 1].text += run.text
            } else {
                runs.append(run)
            }
        }
        return runs.isEmpty ? nil : (runs, size)
    }

    /// Where a letter was drawn. The system has a way to ask this by the
    /// letter, which on some versions answers for one a few letters along.
    /// Asking for a selection of one letter is always about that letter.
    private static func box(_ index: Int, _ page: PDFPage) -> CGRect {
        page.selection(for: NSRange(location: index, length: 1))?.bounds(for: page) ?? .zero
    }

    /// Cuts a run of characters where the font does, or where the line steps
    /// up or down, by where each piece was started across the line.
    private static func split(
        _ range: NSRange, _ shows: [PdfScan.Show], _ page: PDFPage
    ) -> [(range: NSRange, show: PdfScan.Show?)] {
        guard let first = shows.first else { return [(range, nil)] }
        func same(_ one: PdfScan.Show, _ other: PdfScan.Show) -> Bool {
            one.font == other.font && abs(one.at.y - other.at.y) < 0.4
        }
        if shows.allSatisfy({ same($0, first) }) { return [(range, first)] }
        var out: [(range: NSRange, show: PdfScan.Show)] = []
        for index in range.location..<NSMaxRange(range) {
            let box = box(index, page)
            var show = out.last?.show ?? first
            if box.width > 0 {
                // A letter after a gap the reader missed is said to begin where
                // the gap does, so a piece may start some way into it.
                let reach = box.minX + max(0.8, box.width * 0.45)
                let started = shows.filter { $0.at.x <= reach }
                show = started.last ?? first
            }
            if let last = out.last, same(last.show, show) {
                out[out.count - 1].range.length += 1
            } else {
                out.append((NSRange(location: index, length: 1), show))
            }
        }
        return out.map { ($0.range, $0.show) }
    }

    /// What a font's name says about it.
    struct Face {
        var bold: Bool
        var italic: Bool
        var maths: Bool

        init(_ name: String) {
            let lower = name.lowercased()
            maths =
                ["cmmi", "cmsy", "cmex", "msbm", "msam", "eufm", "math", "symbol", "mtmi", "mtsy",
                 "txsy", "txmi", "rsfs", "stix2math", "lmmi", "lmsy", "lmex"]
                .contains { lower.contains($0) }
            bold =
                !maths
                && (["bold", "black", "heavy", "cmbx", "-medi", "semibd", "sfbx", "lmroman10-bold"]
                    .contains { lower.contains($0) } || lower.hasSuffix("-bd"))
            italic =
                !maths
                && ["ital", "obli", "cmti", "slant", "cmsl", "sfti", "-it"]
                    .contains { lower.contains($0) }
        }
    }

    // MARK: Writing

    private func write(
        _ blocks: [PdfBlock], titled title: String, body: CGFloat, into folder: URL,
        stop: () -> Bool
    ) -> Written? {
        Self.written(blocks, stop: stop) { block in
            switch block {
            case .picture(let page, let area, let formula):
                let name = Self.name(page, area)
                return once(name, folder) { draw(page, area, formula, body, to: $0) }
                    .map { (name, $0) }
            case .typeset(let page, let lines):
                let name = Self.name(page, lines.reduce(CGRect.null) { $0.union($1.frame) })
                return once(name, folder) { wrap(page, lines, body, to: $0) }.map { (name, $0) }
            default: return nil
            }
        }
    }

    /// Writes blocks out as a simple page. `drawn` makes the picture a block
    /// is shown by, and says what it is called and how large it is.
    static func written(
        _ blocks: [PdfBlock], stop: () -> Bool,
        drawn: (PdfBlock) -> (name: String, size: (width: Int, height: Int))?
    ) -> Written? {
        var out = Written()
        var listing = false
        func closeList() {
            if listing { out.html += "</ul>" }
            listing = false
        }
        for block in blocks {
            if stop() { return nil }
            if case .item(let runs) = block {
                if !listing { out.html += "\n<ul>" }
                listing = true
                out.html += "<li>\(Self.html(runs))</li>"
                out.letters += runs.reduce(0) { $0 + $1.text.count }
                continue
            }
            closeList()
            switch block {
            case .heading(let level, let runs):
                let words = runs.map(\.text).joined().trimmingCharacters(in: .whitespaces)
                out.headings += 1
                out.letters += words.count
                out.html += "\n<h\(level)>\(PageWriter.escaped(words))</h\(level)>"
            case .paragraph(let runs), .note(let runs):
                let words = runs.map(\.text).joined().trimmingCharacters(in: .whitespaces)
                guard !words.isEmpty else { continue }
                out.letters += words.count
                if words.count >= PageWriter.sentence {
                    out.prose += words.count
                    out.paragraphs.append(words)
                }
                let html = Self.html(runs)
                if case .note = block {
                    out.html += "\n<p><small>\(html)</small></p>"
                } else {
                    out.html += "\n<p>\(html)</p>"
                }
            case .caption(let runs):
                out.html += "\n<p><small>\(Self.html(runs))</small></p>"
                out.letters += runs.reduce(0) { $0 + $1.text.count }
            case .formula(let tex):
                out.letters += tex.count
                out.html += "\n" + Self.math(tex, alone: true)
            case .table(let html, let letters):
                out.letters += letters
                out.html += "\n\(html)"
            case .listing(let code):
                out.letters += code.count
                out.html += "\n<pre>\(PageWriter.escaped(code))</pre>"
            case .picture(_, _, let formula):
                guard let (name, size) = drawn(block) else { continue }
                out.pictures += 1
                out.html +=
                    "\n<figure><img src=\"\(name)\" alt=\"\(formula ? "Formula" : "Figure")\" "
                    + "width=\"\(size.width)\" height=\"\(size.height)\"></figure>"
            case .typeset(_, let lines):
                guard let (name, size) = drawn(block) else { continue }
                out.pictures += 1
                out.prose += lines.count * 60
                out.letters += lines.count * 60
                out.html +=
                    "\n<figure><img src=\"\(name)\" alt=\"Paragraph with formulas\" "
                    + "width=\"\(size.width)\" height=\"\(size.height)\"></figure>"
            case .item: break
            }
        }
        closeList()
        return out
    }

    /// A picture's name says which page it is from and where on it.
    private static func name(_ page: Int, _ area: CGRect) -> String {
        "p\(page + 1)-\(Int(area.minX))-\(Int(area.minY))-\(Int(area.width))-\(Int(area.height)).png"
    }

    /// Draws a picture unless it is in that folder already. A document is
    /// written again each time the model has done a page of it.
    private func once(
        _ name: String, _ folder: URL, _ draw: (URL) -> (width: Int, height: Int)?
    ) -> (width: Int, height: Int)? {
        if drawn?.folder != folder { drawn = (folder, [:]) }
        if let size = drawn?.sizes[name] { return size }
        guard let size = draw(folder.appendingPathComponent(name)) else { return nil }
        drawn?.sizes[name] = size
        return size
    }

    /// A formula in TeX, with its letters for a reader that cannot set it.
    private static func math(_ tex: String, alone: Bool) -> String {
        "<math\(alone ? " display=\"block\"" : "") alttext=\"\(PageWriter.escaped(tex))\">"
            + "<mtext>\(PageWriter.escaped(Script.spoken(tex)))</mtext></math>"
    }

    static func html(_ runs: [PdfLine.Run]) -> String {
        runs.map { run in
            if !run.tex.isEmpty { return math(run.tex, alone: false) }
            var html = PageWriter.escaped(run.text)
            guard run.text.contains(where: { !$0.isWhitespace }) else { return html }
            if run.raised > 0 { html = "<sup>\(html)</sup>" }
            if run.raised < 0 { html = "<sub>\(html)</sub>" }
            if run.italic || run.maths && run.text.contains(where: \.isLetter) {
                html = "<em>\(html)</em>"
            }
            if run.bold { html = "<strong>\(html)</strong>" }
            return html
        }.joined()
    }

    /// The panel is 1,072 dots across, and its margins take some of them.
    private static let across: CGFloat = 960
    /// How tall a letter's em stands in the reader's text, in dots.
    private static let em: CGFloat = 42

    /// Draws a part of a page, close to the size it will be shown at. A
    /// formula is drawn to match the text around it, a figure to fill the
    /// page's width.
    private func draw(
        _ number: Int, _ area: CGRect, _ formula: Bool, _ body: CGFloat, to file: URL
    ) -> (width: Int, height: Int)? {
        let area = area.insetBy(dx: formula ? -3 : -1, dy: formula ? -3 : -1)
        var scale = min(Self.across / area.width, 1240 / area.height)
        if formula { scale = min(scale, Self.em / body) }
        guard let context = paint(number, area, scale), Self.hasInk(context),
            let image = context.makeImage(), Capture.write(image, to: file)
        else { return nil }
        return (image.width, image.height)
    }

    /// Paints a part of a page in greys, `scale` dots to the point.
    private func paint(
        _ number: Int, _ area: CGRect, _ scale: CGFloat, whole: Bool = false
    ) -> CGContext? {
        guard let page = document.page(at: number) else { return nil }
        let box = page.bounds(for: .cropBox)
        let area = area.intersection(CGRect(origin: .zero, size: box.size))
        guard area.width > 2, area.height > 2 else { return nil }
        // A page of formulas is asked for in twenty pieces, all to one scale.
        // It is painted once, and they are cut from that.
        if let painted, painted.page == number, painted.scale == scale {
            return Self.cut(painted.context, area, scale)
        }
        if box.width * scale * box.height * scale < 12_000_000, area.size != box.size, !whole {
            painted = nil
            if let context = paint(number, CGRect(origin: .zero, size: box.size), scale, whole: true) {
                painted = (number, scale, context)
                return Self.cut(context, area, scale)
            }
        }
        let width = Int((area.width * scale).rounded(.up))
        let height = Int((area.height * scale).rounded(.up))
        guard
            let context = CGContext(
                data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width,
                space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue)
        else { return nil }
        context.setFillColor(gray: 1, alpha: 1)
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        context.interpolationQuality = .high
        context.scaleBy(x: scale, y: scale)
        context.translateBy(x: -area.minX, y: -(box.height - area.maxY))
        page.draw(with: .cropBox, to: context)
        return context
    }

    private var painted: (page: Int, scale: CGFloat, context: CGContext)?

    private static func cut(_ context: CGContext, _ area: CGRect, _ scale: CGFloat) -> CGContext? {
        let x = Int(area.minX * scale)
        let y = Int(area.minY * scale)
        let width = min(Int((area.width * scale).rounded(.up)), context.width - x)
        let height = min(Int((area.height * scale).rounded(.up)), context.height - y)
        guard width > 0, height > 0, let from = context.data,
            let out = CGContext(
                data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width,
                space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue),
            let to = out.data
        else { return nil }
        for row in 0..<height {
            memcpy(to + row * width, from + (y + row) * context.bytesPerRow + x, width)
        }
        return out
    }

    /// Wraps lines again at the reader's size, a word at a time, in the type
    /// they were set in.
    private func wrap(
        _ number: Int, _ lines: [PdfBlock.SetLine], _ body: CGFloat, to file: URL
    ) -> (width: Int, height: Int)? {
        let rows = Wrapping.rows(lines)
        guard let first = rows.first else { return nil }
        let whole = rows.dropFirst().reduce(first.frame) { $0.union($1.frame) }
            .insetBy(dx: -2, dy: -body * 0.6)
        let scale = Self.em / body
        guard let painted = paint(number, whole, scale), let ink = Ink(painted) else { return nil }
        let top = max(whole.minY, 0)
        // Each line is cut where there is least between it and the next, as
        // the bottom of a fraction hangs below its line.
        var cuts: [Int] = []
        for (upper, lower) in zip(rows, rows.dropFirst()) {
            let from = Int((upper.base - body * 0.1 - top) * scale)
            let to = Int((lower.base - body * 0.45 - top) * scale)
            cuts.append(ink.emptiest(from: from, to: to, near: (from + to) / 2))
        }
        let edges = [Int((rows[0].frame.minY - top - body * 0.35) * scale)] + cuts
            + [Int((rows[rows.count - 1].frame.maxY - top + body * 0.35) * scale)]
        var words: [Wrapping.Word] = []
        for index in rows.indices {
            let band = max(0, edges[index])..<min(ink.height, max(edges[index] + 1, edges[index + 1]))
            let line = Int((rows[index].base - top) * scale)
            for span in ink.words(in: band, apart: Int(Self.em * 0.2)) {
                let tall = ink.tall(span, band)
                words.append(Wrapping.Word(across: span, down: tall, line: line))
            }
            if rows[index].broken, let last = words.last {
                words[words.count - 1].across = ink.withoutHyphen(
                    last.across, band, thin: Int(Self.em * 0.12))
                words[words.count - 1].joins = true
            }
        }
        let laid = Wrapping.lay(
            words, across: Int(Self.across), space: Int(Self.em * 0.27),
            pitch: Int(Self.em * 1.42))
        guard laid.height > 0, let image = ink.lay(laid, width: Int(Self.across)),
            Capture.write(image, to: file)
        else { return nil }
        return (image.width, image.height)
    }

    /// Whether anything was drawn there at all.
    private static func hasInk(_ context: CGContext) -> Bool {
        let (width, height) = (context.width, context.height)
        guard let data = context.data else { return false }
        let bytes = data.bindMemory(to: UInt8.self, capacity: width * height)
        var dark = 0
        for index in stride(from: 0, to: width * height, by: 7) where bytes[index] < 200 {
            dark += 1
            if dark > 12 { return true }
        }
        return false
    }
}
