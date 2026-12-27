import CoreGraphics
import Foundation

/// A line of a PDF page as it was set, from the page's top left.
struct PdfLine: Equatable {
    struct Run: Equatable {
        var text: String
        var bold = false
        var italic = false
        var maths = false
        /// Raised above the line, below it, or neither.
        var raised = 0
        /// The TeX of a run that is a formula. `text` says it in a line.
        var tex = ""
    }

    var runs: [Run]
    var size: CGFloat
    var frame: CGRect
    /// Has formulas in it stacked in a way a line of text cannot be, such as
    /// a fraction or a sum with its limits.
    var stacked = false
    /// Where its letters stand.
    var base: CGFloat { standing ?? frame.maxY - size * 0.22 }
    var standing: CGFloat?

    var text: String { runs.map(\.text).joined() }
    var bold: Bool {
        runs.allSatisfy { $0.bold || $0.text.allSatisfy { !$0.isLetter } }
            && runs.contains(where: \.bold)
    }
    /// How much of the line is formula.
    var maths: Double {
        let count = text.filter { !$0.isWhitespace }.count
        guard count > 0 else { return 0 }
        let set = runs.filter { $0.maths || $0.raised != 0 }
            .reduce(0) { $0 + $1.text.filter { !$0.isWhitespace }.count }
        return Double(set) / Double(count)
    }
}

/// A page's lines, and the boxes something other than words is drawn in.
struct PdfSheet {
    var lines: [PdfLine]
    var pictures: [CGRect]
    var strokes: [CGRect]
    var size: CGSize
    /// The whole page is one photograph.
    var scanned = false
}

/// A part of a document that is read as one thing.
enum PdfBlock: Equatable {
    case heading(Int, [PdfLine.Run])
    case paragraph([PdfLine.Run])
    case item([PdfLine.Run])
    /// Something shown as it was drawn: a figure, a table, a formula.
    case picture(page: Int, area: CGRect, formula: Bool)
    /// A paragraph kept in the type it was set in, line by line, to be wrapped
    /// again at the reader's size.
    case typeset(page: Int, lines: [SetLine])

    /// A formula standing on its own, in TeX.
    case formula(String)
    /// A table's rows and cells in HTML, with nothing else in it.
    case table(String, letters: Int)
    case listing(String)
    case caption([PdfLine.Run])
    /// A note from the foot of a page.
    case note([PdfLine.Run])

    struct SetLine: Equatable {
        var frame: CGRect
        /// Where its letters stand.
        var base: CGFloat
        /// Ends in the middle of a word.
        var broken = false
    }
}

/// Puts a document's sheets back together as something that flows.
///
/// A PDF is where every line went and nothing about why. The why comes back
/// from how pages are set: a line that stops short ends a paragraph, a line
/// in larger type opens a section, words in the same place on every page
/// belong to the page and not to the text.
enum PdfLayout {
    /// `written` has the pages that have been written out already, by where
    /// they are in `sheets`.
    static func blocks(_ sheets: [PdfSheet], written: [Int: [PdfBlock]] = [:]) -> [PdfBlock] {
        let body = bodySize(sheets)
        let furniture = repeated(sheets)
        let hyphens = Hyphens(sheets)
        var out: [PdfBlock] = []
        var notes: [PdfBlock] = []
        for (number, sheet) in sheets.enumerated() {
            if let written = written[number] {
                let isNote = { (block: PdfBlock) in if case .note = block { true } else { false } }
                join(&out, written.filter { !isNote($0) }, hyphens)
                notes += written.filter(isNote)
                continue
            }
            var page = Page(sheet: sheet, number: number, body: body, furniture: furniture, hyphens: hyphens)
            page.read()
            join(&out, page.blocks, hyphens)
            notes += page.notes
        }
        if !notes.isEmpty {
            out.append(.heading(2, [PdfLine.Run(text: "Notes")]))
            out += notes
        }
        return out
    }

    /// Adds a page's blocks, closing up a sentence the page break cut, past
    /// any figure set at the top of the page.
    private static func join(_ out: inout [PdfBlock], _ more: [PdfBlock], _ hyphens: Hyphens) {
        guard let first = more.firstIndex(where: { if case .paragraph = $0 { true } else { false } }),
            case .paragraph(let next) = more[first],
            more[..<first].allSatisfy({
                switch $0 {
                case .picture(_, _, formula: false), .caption, .table: true
                default: false
                }
            }),
            let last = out.lastIndex(where: {
                switch $0 {
                case .picture(_, _, formula: false), .caption, .table: false
                default: true
                }
            }),
            case .paragraph(let before) = out[last], runsOn(before, next)
        else {
            out += more
            return
        }
        out[last] = .paragraph(joined(before, next, hyphens))
        out += more[..<first]
        out += more[(first + 1)...]
    }

    static func runsOn(_ before: [PdfLine.Run], _ next: [PdfLine.Run]) -> Bool {
        let end = before.map(\.text).joined().trimmingCharacters(in: .whitespaces).last
        let start = next.map(\.text).joined().trimmingCharacters(in: .whitespaces).first
        guard let end, let start else { return false }
        return start.isLowercase || !(".!?:”\"".contains(end))
    }

    /// Whether a word broken after `head` keeps its hyphen when it is mended.
    ///
    /// The setting breaks "encoding" and "self-attention" with the same mark.
    /// The rest of the document usually has the word somewhere in the middle
    /// of a line, one way or the other, and where it does not a dictionary
    /// knows whether the two halves make a word.
    struct Hyphens {
        var words: Set<String> = []

        init(_ sheets: [PdfSheet]) {
            for line in sheets.flatMap(\.lines) {
                for word in line.text.lowercased().split(whereSeparator: {
                    !$0.isLetter && $0 != "-"
                }) where !word.hasSuffix("-") {
                    words.insert(String(word))
                }
            }
        }

        func keeps(_ head: String, _ tail: String) -> Bool {
            let head = head.lowercased()
            let tail = tail.lowercased()
            if head.contains("-") { return true }
            if words.contains(head + tail) { return false }
            if words.contains(head + "-" + tail) { return true }
            return Spelling.knows(head) && Spelling.knows(tail) && !Spelling.knows(head + tail)
        }
    }

    /// Two lines of one paragraph, with a word broken between them mended.
    static func joined(
        _ before: [PdfLine.Run], _ next: [PdfLine.Run], _ hyphens: Hyphens
    ) -> [PdfLine.Run] {
        var before = before
        var next = next
        guard let last = before.indices.last, let first = next.indices.first else {
            return before + next
        }
        while before[last].text.last?.isWhitespace == true { before[last].text.removeLast() }
        while next[first].text.first?.isWhitespace == true { next[first].text.removeFirst() }
        let end = before[last].text
        let start = next[first].text.first
        if end.hasSuffix("\u{00AD}") {
            before[last].text.removeLast()
        } else if end.hasSuffix("-"), let start, start.isLowercase,
            end.dropLast().last?.isLetter == true
        {
            let head = end.dropLast().split { !$0.isLetter && $0 != "-" }.last ?? ""
            let tail = next[first].text.prefix { $0.isLetter }
            if !hyphens.keeps(String(head), String(tail)) { before[last].text.removeLast() }
        } else if end.last?.isWhitespace == false {
            before[last].text += " "
        }
        return before + next
    }

    static func bodySize(_ sheets: [PdfSheet]) -> CGFloat {
        var letters: [Int: Int] = [:]
        for line in sheets.flatMap(\.lines) {
            letters[Int((line.size * 2).rounded()), default: 0] += line.text.count
        }
        let most = letters.max { ($0.value, $0.key) < ($1.value, $1.key) }?.key ?? 20
        return CGFloat(most) / 2
    }

    /// Lines at the head and foot of pages that say the same on page after
    /// page once their numbers are taken out.
    static func repeated(_ sheets: [PdfSheet]) -> Set<String> {
        var seen: [String: Int] = [:]
        for sheet in sheets {
            for name in Set(sheet.lines.filter { edge($0, sheet.size) }.map(plain)) {
                seen[name, default: 0] += 1
            }
        }
        let enough = sheets.count > 5 ? 3 : 2
        return Set(seen.filter { $0.value >= enough }.keys)
    }

    static func edge(_ line: PdfLine, _ size: CGSize) -> Bool {
        line.frame.maxY < size.height * 0.1 || line.frame.minY > size.height * 0.91
    }

    static func plain(_ line: PdfLine) -> String {
        line.text.filter { !$0.isNumber }.trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
    }

    // MARK: One page

    private struct Page {
        let sheet: PdfSheet
        let number: Int
        let body: CGFloat
        let furniture: Set<String>
        let hyphens: Hyphens
        var blocks: [PdfBlock] = []
        var notes: [PdfBlock] = []

        /// The columns the page is set in, as the left and right of each.
        private var columns: [ClosedRange<CGFloat>] = []

        init(
            sheet: PdfSheet, number: Int, body: CGFloat, furniture: Set<String>,
            hyphens: Hyphens
        ) {
            self.sheet = sheet
            self.number = number
            self.body = body
            self.furniture = furniture
            self.hyphens = hyphens
        }

        mutating func read() {
            if sheet.scanned {
                blocks = [
                    .picture(
                        page: number, area: CGRect(origin: .zero, size: sheet.size), formula: false)
                ]
                return
            }
            var lines = rows(
                Self.numbered(sheet.lines).filter { line in
                    // Words set up the side of the page are a stamp on it.
                    if line.frame.height > line.frame.width * 2, line.text.count > 3 { return false }
                    if number(line) { return false }
                    guard edge(line, sheet.size) else { return true }
                    let words = plain(line)
                    return !(words.isEmpty || furniture.contains(words))
                })
            columns = Self.columns(lines, body: body)
            var plates = pictures(lines) + tables(lines)
            plates = labelled(captioned(plates, lines), lines)
            lines.removeAll { line in
                plates.contains { $0.contains(CGPoint(x: line.frame.midX, y: line.frame.midY)) }
            }
            var paragraph: [PdfLine] = []
            func text(of lines: [PdfLine]) -> [PdfLine.Run] {
                lines.dropFirst().reduce(lines.first?.runs ?? []) { joined($0, $1.runs, hyphens) }
            }
            func close() {
                guard let first = paragraph.first else { return }
                let made = block(first, paragraph, text(of: paragraph))
                if case .paragraph = made, paragraph.contains(where: \.stacked) || strays(paragraph) {
                    blocks.append(.typeset(page: number, lines: set(paragraph)))
                } else {
                    blocks.append(made)
                }
                paragraph = []
            }
            var shown = Set<Int>()
            func showPlates(above y: CGFloat, in column: ClosedRange<CGFloat>) {
                for (index, plate) in plates.enumerated().sorted(by: {
                    $0.element.minY < $1.element.minY
                }) where !shown.contains(index) && plate.midY < y
                    && plate.maxX > column.lowerBound && plate.minX < column.upperBound
                {
                    // Set between two halves of a sentence, it waits for the end.
                    shown.insert(index)
                    waiting.append(.picture(page: number, area: plate, formula: false))
                }
            }
            var waiting: [PdfBlock] = []
            var formula: CGRect?
            func closeFormula() {
                if let area = formula {
                    blocks.append(.picture(page: number, area: area, formula: true))
                }
                formula = nil
            }
            var foot: [PdfLine] = []
            for line in lines {
                let column = columnOf(line)
                if isNote(line) {
                    foot.append(line)
                    continue
                }
                // A piece standing on the line already being read belongs to
                // it, however far along: a formula's middle, or the words
                // after one.
                if let last = paragraph.last, formula == nil,
                    abs(line.base - last.base) < body * 0.45, columnOf(last) == column,
                    line.frame.minX > last.frame.minX
                {
                    paragraph[paragraph.count - 1] = PdfLine(
                        runs: last.runs + [PdfLine.Run(text: " ")] + line.runs,
                        size: max(last.size, line.size), frame: last.frame.union(line.frame),
                        stacked: last.stacked || line.maths > 0.2 || last.maths > 0.2,
                        standing: last.base)
                    continue
                }
                showPlates(above: line.frame.minY, in: column)
                // The last words of a paragraph start at the margin, and may
                // be a formula and nothing else.
                let ends = paragraph.last.map {
                    line.frame.minX - column.lowerBound < body * 0.5
                        && line.base - $0.base < body * 1.8
                        && $0.frame.maxX > column.upperBound - body * 3
                } ?? false
                if !ends && isFormula(line, in: column)
                    || formula.map({ touches($0, line, in: column) }) == true
                {
                    close()
                    formula = formula.map { $0.union(line.frame) } ?? line.frame
                    continue
                }
                closeFormula()
                if let last = paragraph.last, starts(line, after: last, of: paragraph, in: column) {
                    close()
                }
                if paragraph.isEmpty, !waiting.isEmpty {
                    blocks += waiting
                    waiting = []
                }
                paragraph.append(line)
            }
            close()
            closeFormula()
            blocks += waiting
            for (index, plate) in plates.enumerated() where !shown.contains(index) {
                blocks.append(.picture(page: number, area: plate, formula: false))
            }
            readNotes(foot)
        }

        /// A number alone at the head or foot of the page is the page's.
        private func number(_ line: PdfLine) -> Bool {
            let words = line.text.trimmingCharacters(in: .whitespacesAndNewlines)
            guard words.count <= 4, words.allSatisfy(\.isNumber) else { return false }
            return !sheet.lines.contains { $0.frame.minY > line.frame.maxY + 2 }
                || !sheet.lines.contains { $0.frame.maxY < line.frame.minY - 2 }
        }

        private func set(_ lines: [PdfLine]) -> [PdfBlock.SetLine] {
            lines.enumerated().map { index, line in
                let next = index + 1 < lines.count ? lines[index + 1].text.first : nil
                let head = line.text.dropLast().split { !$0.isLetter && $0 != "-" }.last ?? ""
                let tail = index + 1 < lines.count ? lines[index + 1].text.prefix { $0.isLetter } : ""
                let broken = line.text.hasSuffix("-") && next?.isLowercase == true
                    && !hyphens.keeps(String(head), String(tail))
                return PdfBlock.SetLine(frame: line.frame, base: line.base, broken: broken)
            }
        }

        /// Whether pieces of a formula were left lying between the lines.
        private func strays(_ lines: [PdfLine]) -> Bool {
            lines.contains { line in
                line.text.count <= 6 && line.maths > 0.4 && lines.count > 1
            }
        }

        private mutating func readNotes(_ lines: [PdfLine]) {
            var note: [PdfLine] = []
            func close(_ notes: inout [PdfBlock]) {
                guard let first = note.first else { return }
                notes.append(
                    .note(note.dropFirst().reduce(first.runs) { joined($0, $1.runs, hyphens) }))
                note = []
            }
            for line in lines {
                let marked = line.runs.first.map {
                    $0.raised > 0 || "∗*†‡§¶".contains($0.text.first ?? " ")
                } ?? false
                if marked { close(&notes) }
                note.append(line)
            }
            close(&notes)
        }

        /// Small type at the foot of a column, under all of its text.
        private func isNote(_ line: PdfLine) -> Bool {
            guard line.size < body * 0.93, line.frame.minY > sheet.size.height * 0.55 else {
                return false
            }
            let column = columnOf(line)
            return !sheet.lines.contains {
                $0.size > body * 0.95 && $0.frame.minY > line.frame.maxY
                    && $0.frame.midX > column.lowerBound && $0.frame.midX < column.upperBound
                    && $0.text.count > 12
            } && !isCaption(line) && !nearCaption(line)
        }

        private func nearCaption(_ line: PdfLine) -> Bool {
            sheet.lines.contains {
                isCaption($0) && $0.frame.minY <= line.frame.minY
                    && line.frame.minY - $0.frame.maxY < body * 6
                    && abs($0.frame.minX - line.frame.minX) < body * 2
            }
        }

        // MARK: Lines

        /// Puts back together lines that were read in pieces, as happens at
        /// every root and fraction.
        private func rows(_ lines: [PdfLine]) -> [PdfLine] {
            var out: [PdfLine] = []
            for line in lines {
                guard let last = out.last else {
                    out.append(line)
                    continue
                }
                let shared = min(last.frame.maxY, line.frame.maxY)
                    - max(last.frame.minY, line.frame.minY)
                let gap = line.frame.minX - last.frame.maxX
                // The bottom of a fraction starts under its top, and the limits
                // of a sum under the sum.
                let under = gap > -body * 1.8 && line.frame.minX > last.frame.minX
                    && min(last.text.count, line.text.count) > 0 && last.maths + line.maths > 0
                if shared > min(last.frame.height, line.frame.height) * 0.35,
                    gap > -body * 0.4 || under, gap < body * 1.3
                {
                    var runs = last.runs
                    var more = line.runs
                    if gap < 0, runs[runs.count - 1].raised > 0, runs[runs.count - 1].text.count < 4 {
                        runs[runs.count - 1].raised = 0
                        runs[runs.count - 1].text += "/"
                        more[0].raised = 0
                    } else if last.text.last?.isWhitespace != true, gap > body * 0.12 {
                        runs[runs.count - 1].text += " "
                    }
                    if line.size < last.size * 0.85 {
                        let up = last.frame.midY - line.frame.midY
                        for index in more.indices where more[index].raised == 0 {
                            more[index].raised = up > body * 0.1 ? 1 : up < -body * 0.1 ? -1 : 0
                        }
                    }
                    out[out.count - 1] = PdfLine(
                        runs: runs + more, size: max(last.size, line.size),
                        frame: last.frame.union(line.frame),
                        stacked: last.stacked || line.stacked || gap < -body * 0.1
                            || line.size < last.size * 0.85,
                        standing: last.size >= line.size * 0.95 ? last.base : line.base)
                } else {
                    out.append(line)
                }
            }
            return out
        }

        /// Puts the numbers of a list back in front of their items. Some
        /// programs write all the numbers first and the items after.
        static func numbered(_ lines: [PdfLine]) -> [PdfLine] {
            var lines = lines
            for index in lines.indices.reversed() {
                let mark = lines[index]
                guard mark.text.wholeMatch(of: #/\s*(?:\(?\d{1,3}[.)]|[a-z][.)]|[•◦▪‣∙])\s*/#) != nil,
                    let item = lines.indices.first(where: {
                        $0 != index && abs(lines[$0].base - mark.base) < mark.size * 0.3
                            && lines[$0].frame.minX > mark.frame.minX
                            && lines[$0].frame.minX - mark.frame.maxX < mark.size * 4
                    })
                else { continue }
                var whole = mark
                if whole.text.last?.isWhitespace != true { whole.runs[whole.runs.count - 1].text += " " }
                lines[item].runs = whole.runs + lines[item].runs
                lines[item].frame = lines[item].frame.union(mark.frame)
                lines.remove(at: index)
            }
            return lines
        }

        /// Finds the columns from the left edges most of the text starts at.
        static func columns(_ lines: [PdfLine], body: CGFloat) -> [ClosedRange<CGFloat>] {
            var found: [(left: CGFloat, right: CGFloat, letters: Int)] = []
            let wide = lines.filter { $0.text.count > 24 && abs($0.size - body) < body * 0.12 }
            for line in wide {
                if let at = found.firstIndex(where: { abs($0.left - line.frame.minX) < body * 2.2 }) {
                    found[at].left = min(found[at].left, line.frame.minX)
                    found[at].right = max(found[at].right, line.frame.maxX)
                    found[at].letters += line.text.count
                } else {
                    found.append((line.frame.minX, line.frame.maxX, line.text.count))
                }
            }
            // An edge inside a column that has far more is an indent of it.
            let kept = found.filter { one in
                !found.contains {
                    $0.letters > one.letters * 2 && $0.left < one.left
                        && $0.right > one.left + body * 2
                }
            }
            return kept.map { $0.left...max($0.right, $0.left + 1) }
        }

        private func columnOf(_ line: PdfLine) -> ClosedRange<CGFloat> {
            columns.filter { $0.contains(line.frame.midX) }
                .min { $0.upperBound - $0.lowerBound < $1.upperBound - $1.lowerBound }
                ?? line.frame.minX...max(line.frame.maxX, line.frame.minX + 1)
        }

        private func starts(
            _ line: PdfLine, after last: PdfLine, of paragraph: [PdfLine],
            in column: ClosedRange<CGFloat>
        ) -> Bool {
            if abs(line.size - last.size) > body * 0.12 { return true }
            // A name in bold that opens a paragraph may take more than a line.
            let runsIn =
                line.runs.first?.bold == true
                && last.frame.maxX > columnOf(last).upperBound - body * 5
            if line.bold != last.bold, line.bold || paragraph.allSatisfy(\.bold) && !runsIn {
                return true
            }
            if isCaption(line) || opensItem(line) || opensReference(line) { return true }
            let before = columnOf(last)
            if before != column {
                return !runsOn(last.runs, line.runs)
            }
            let step = line.frame.midY - last.frame.midY
            if step < 0 { return !runsOn(last.runs, line.runs) }
            if step > max(line.frame.height, line.size) * 1.75 { return true }
            let indent = line.frame.minX - last.frame.minX
            // Hanging: the first line stands out and the rest are set in.
            if paragraph.count > 1, indent < -body * 0.6,
                abs(line.frame.minX - paragraph[0].frame.minX) < body * 0.4,
                paragraph[1].frame.minX - paragraph[0].frame.minX > body * 0.6
            {
                return true
            }
            if indent > body * 0.8, line.frame.minX - column.lowerBound < body * 4,
                !opensItem(paragraph[0]), !opensReference(paragraph[0])
            {
                return true
            }
            // Names and addresses under a title, each a line of its own.
            let width = column.upperBound - column.lowerBound
            if min(line.frame.minX, last.frame.minX) - column.lowerBound > body * 2,
                max(line.frame.width, last.frame.width) < width * 0.6
            {
                return true
            }
            let short = last.frame.maxX < column.upperBound - body * 2.5
            let end = last.text.trimmingCharacters(in: .whitespaces).last ?? " "
            let start = line.text.trimmingCharacters(in: .whitespaces).first ?? " "
            // Setting that would not break a name leaves a line a little short.
            let shorter = last.frame.width < width * 0.75
            return short && (".!?:".contains(end) || shorter && start.isUppercase)
        }

        private func block(
            _ first: PdfLine, _ lines: [PdfLine], _ runs: [PdfLine.Run]
        ) -> PdfBlock {
            let text = runs.map(\.text).joined().trimmingCharacters(in: .whitespacesAndNewlines)
            if isCaption(first) { return .caption(runs) }
            if opensItem(first) { return .item(Self.withoutBullet(runs)) }
            let letters = text.filter(\.isLetter).count
            if text.count <= 180, letters >= 3, lines.count <= 4 {
                if first.size > body * 1.45 { return .heading(1, runs) }
                let numbered = text.prefixMatch(
                    of: #/(\d+(?:\.\d+)*|[A-Z](?:\.\d+)*)\.?\s+\p{Lu}/#)
                let depth = numbered.map { $0.output.1.filter { $0 == "." }.count + 2 } ?? 2
                if first.size > body * 1.1 { return .heading(min(depth, 4), runs) }
                let capitals = text.filter(\.isLetter).allSatisfy(\.isUppercase)
                if capitals, numbered != nil, letters >= 4, lines.count <= 2 {
                    return .heading(min(depth, 4), runs)
                }
                if first.bold, lines.count <= 2, text.count <= 120, text.last != "." {
                    return .heading(numbered == nil ? 3 : min(depth, 4), runs)
                }
            }
            return .paragraph(runs)
        }

        private static func withoutBullet(_ runs: [PdfLine.Run]) -> [PdfLine.Run] {
            var runs = runs
            while let first = runs.first {
                let rest = first.text.drop { "•◦▪‣·–∙ \t".contains($0) }
                if rest.isEmpty {
                    runs.removeFirst()
                    continue
                }
                runs[0].text = String(rest)
                break
            }
            return runs
        }

        private func opensItem(_ line: PdfLine) -> Bool {
            line.text.trimmingCharacters(in: .whitespaces).first.map { "•◦▪‣∙".contains($0) }
                ?? false
        }

        /// An entry in a list of works, or an item of a numbered list.
        private func opensReference(_ line: PdfLine) -> Bool {
            line.text.prefixMatch(of: #/\s*(?:\[\d{1,3}\]|\d{1,2}\))\s/#) != nil
        }

        private func isCaption(_ line: PdfLine) -> Bool {
            line.text.prefixMatch(
                of: #/\s*(?:Figure|Fig\.|Table|Algorithm|FIGURE|TABLE|FIG\.)\s*(?:[A-Z]\.?)?\d+\s*[.:|]/#
            ) != nil
        }

        // MARK: Formulas

        private func isFormula(_ line: PdfLine, in column: ClosedRange<CGFloat>) -> Bool {
            guard abs(line.size - body) < body * 0.35 || line.maths > 0.5 else { return false }
            let set = line.frame.minX - column.lowerBound > body * 1.2
                || line.frame.width < (column.upperBound - column.lowerBound) * 0.25
            guard set, !opensItem(line), !opensReference(line) else { return false }
            let words = line.text.split(whereSeparator: \.isWhitespace)
                .filter { $0.count > 3 && $0.allSatisfy(\.isLetter) }.count
            if line.maths > 0.3 && words < 6 || line.maths > 0.55 && words < 3 { return true }
            return line.maths > 0.08 && words < 4
                && line.text.contains { "=≤≥≈∈→←∑∏∫≜∝".contains($0) }
        }

        /// The rest of a formula: its number, or the bottom of a fraction.
        private func touches(
            _ area: CGRect, _ line: PdfLine, in column: ClosedRange<CGFloat>
        ) -> Bool {
            let beside = min(area.maxY, line.frame.maxY) - max(area.minY, line.frame.minY)
            let words = line.text.split(whereSeparator: \.isWhitespace)
                .filter { $0.count > 3 && $0.allSatisfy(\.isLetter) }.count
            guard words < 4 else { return false }
            if beside > min(area.height, line.frame.height) * 0.3 { return true }
            return line.frame.minY - area.maxY < body * 0.5 && line.frame.minY > area.minY
                && line.maths > 0.3 && line.frame.minX - column.lowerBound > body
        }

        // MARK: Pictures

        private func pictures(_ lines: [PdfLine]) -> [CGRect] {
            let whole = sheet.size.width * sheet.size.height
            let drawn = sheet.strokes.filter {
                $0.height > 1.5 && $0.width > 1.5 && $0.width * $0.height < whole * 0.7
            }
            var areas = Self.merged(
                sheet.pictures.filter { $0.width * $0.height < whole * 0.9 }
                    + (drawn.count > 3 ? drawn : []), within: 7)
            areas.removeAll { $0.width < 24 || $0.height < 24 }
            // A tinted box round a paragraph is a paragraph.
            areas.removeAll { isText($0, lines) }
            // Labels stand round the edge of what they label.
            for index in areas.indices {
                for _ in 0..<2 {
                    let reach = areas[index].insetBy(dx: -6, dy: -6)
                    for line in lines
                    where line.frame.intersects(reach) && !isCaption(line)
                        && line.frame.width < areas[index].width
                        && (line.size < body * 0.95 || line.text.count < 24)
                    {
                        areas[index] = areas[index].union(line.frame)
                    }
                }
            }
            return Self.merged(areas, within: 2)
        }

        /// Whether what is in an area is mostly there to be read as text: lines
        /// of the document's own size, long enough to be parts of sentences.
        private func isText(_ area: CGRect, _ lines: [PdfLine]) -> Bool {
            let inside = lines.filter {
                area.contains(CGPoint(x: $0.frame.midX, y: $0.frame.midY))
            }
            let running = inside.filter {
                abs($0.size - body) < body * 0.12 && $0.text.count > 26
                    && $0.text.split(separator: " ").count > 4
            }
            let letters = inside.reduce(0) { $0 + $1.text.count }
            return running.count >= 3
                && running.reduce(0) { $0 + $1.text.count } * 2 > letters
        }

        /// A table is the ground between its rules.
        private func tables(_ lines: [PdfLine]) -> [CGRect] {
            let rules = sheet.strokes.filter { $0.height <= 1.5 && $0.width > 50 }
                .sorted { $0.minY < $1.minY }
            var groups: [[CGRect]] = []
            for rule in rules {
                if let at = groups.lastIndex(where: { group in
                    guard let last = group.last else { return false }
                    return abs(last.minX - rule.minX) < 12 && abs(last.maxX - rule.maxX) < 12
                        || rule.minX >= group[0].minX - 3 && rule.maxX <= group[0].maxX + 3
                            && rule.minY - last.minY < body * 8
                }) {
                    groups[at].append(rule)
                } else {
                    groups.append([rule])
                }
            }
            return groups.compactMap { group in
                guard group.count >= 3 else { return nil }
                let area = group.dropFirst().reduce(group[0]) { $0.union($1) }
                guard area.height > body * 2 else { return nil }
                let inside = lines.filter {
                    area.insetBy(dx: -4, dy: 0)
                        .contains(CGPoint(x: $0.frame.midX, y: $0.frame.midY))
                }
                guard inside.count >= 2, !isText(area, lines) else { return nil }
                return inside.reduce(area) { $0.union($1.frame) }.insetBy(dx: -2, dy: -2)
            }
        }

        /// Joins the panels of one figure, which are drawn apart and share a
        /// caption.
        private func captioned(_ plates: [CGRect], _ lines: [PdfLine]) -> [CGRect] {
            var plates = Self.merged(plates, within: 1)
            // Boxes in a row with no words between them are one drawing.
            for index in plates.indices.reversed() {
                guard let other = plates.indices.first(where: { at in
                    let one = plates[index]
                    let two = plates[at]
                    let shared = min(one.maxY, two.maxY) - max(one.minY, two.minY)
                    let gap = max(one.minX, two.minX) - min(one.maxX, two.maxX)
                    return at < index && shared > max(one.height, two.height) * 0.7
                        && gap < body * 6 && columnsShared(one, two, .zero)
                }) else { continue }
                plates[other] = plates[other].union(plates.remove(at: index))
            }
            for caption in lines where isCaption(caption) {
                let above = plates.filter {
                    $0.maxY <= caption.frame.minY + 4 && caption.frame.minY - $0.maxY < body * 4
                }
                guard let lowest = above.max(by: { $0.maxY < $1.maxY }) else { continue }
                let row = plates.filter {
                    $0.maxY <= caption.frame.minY + 4
                        && min($0.maxY, lowest.maxY) - max($0.minY, lowest.minY) > 0
                        && columnsShared($0, lowest, caption.frame)
                }
                guard row.count > 1 else { continue }
                plates.removeAll { row.contains($0) }
                plates.append(row.dropFirst().reduce(row[0]) { $0.union($1) })
            }
            return plates
        }

        /// Takes in the names of the panels, set over or under them in from
        /// the edge.
        private func labelled(_ plates: [CGRect], _ lines: [PdfLine]) -> [CGRect] {
            plates.map { plate in
                var plate = plate
                // Twice, as a name under a box may be set on two lines.
                for line in lines + lines {
                    let over = plate.minY - line.frame.maxY
                    let under = line.frame.minY - plate.maxY
                    let column = columnOf(line)
                    let near = over > -2 && over < body * 2.8
                        || under > -2 && under < body * 2.8 && line.text.count < 40
                    if near, !isCaption(line), line.maths < 0.3,
                        line.frame.minX > column.lowerBound + body * 1.5,
                        line.frame.maxX < column.upperBound - body * 1.5,
                        line.frame.minX > plate.minX - body * 3,
                        line.frame.maxX < plate.maxX + body * 3
                    {
                        plate = plate.union(line.frame)
                    }
                }
                return plate
            }
        }

        private func columnsShared(_ one: CGRect, _ other: CGRect, _ caption: CGRect) -> Bool {
            guard columns.count > 1 else { return true }
            let across = caption.width > (columns.map { $0.upperBound - $0.lowerBound }.max() ?? 0) * 1.1
            return across
                || columns.first { $0.contains(one.midX) } == columns.first { $0.contains(other.midX) }
        }

        static func merged(_ boxes: [CGRect], within gap: CGFloat) -> [CGRect] {
            var out: [CGRect] = []
            for box in boxes {
                var box = box
                while let at = out.firstIndex(where: {
                    $0.insetBy(dx: -gap, dy: -gap).intersects(box)
                }) {
                    box = box.union(out.remove(at: at))
                }
                out.append(box)
            }
            return out
        }
    }
}
