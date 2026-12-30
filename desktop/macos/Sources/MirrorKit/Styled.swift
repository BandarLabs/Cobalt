import Foundation

/// A run of a document's text set one way.
public struct StyledRun: Equatable, Sendable {
    public var text: String
    public var size: Double
    public var bold: Bool
    public var italic: Bool
    public var fixed: Bool
    public var link: String
    /// The file of the picture this stands for, when it stands for one.
    public var picture = ""

    public init(
        _ text: String, size: Double = 12, bold: Bool = false, italic: Bool = false,
        fixed: Bool = false, link: String = ""
    ) {
        self.text = text.joined
        self.size = size
        self.bold = bold
        self.italic = italic
        self.fixed = fixed
        self.link = link
    }
}

/// Writes a word processor's text as a page.
///
/// A document says how its words look and not what they are. A line in larger
/// type than the rest is a heading because that is what somebody meant by it,
/// and so is a short line that is bold from end to end.
public enum Styled {
    /// `pictures` are the files of the pictures in it, in their order. They
    /// are left out when there are more or fewer of them than the text has
    /// places for, as after one has been pasted in and not saved: a picture
    /// in the place of another is worse than none.
    public static func page(_ runs: [StyledRun], pictures: [String] = []) -> Written {
        var out = Written()
        let runs = placed(pictures, in: runs)
        let body = bodySize(runs)
        var items: [String] = []
        var numbered = false
        func closeList() {
            guard !items.isEmpty else { return }
            let tag = numbered ? "ol" : "ul"
            out.html += "\n<\(tag)>" + items.map { "<li>\($0)</li>" }.joined() + "</\(tag)>"
            items = []
        }
        for line in lines(runs) {
            let words = line.map(\.text).joined()
            let plain = words.trimmingCharacters(in: .whitespacesAndNewlines)
            let shown = line.filter { !$0.picture.isEmpty }
            guard !plain.isEmpty || !shown.isEmpty else { continue }
            out.pictures += shown.count
            if plain.isEmpty {
                closeList()
                out.html += shown.map { "\n<figure>\(image($0))</figure>" }.joined()
                continue
            }
            out.letters += plain.count
            if let item = item(line) {
                if !items.isEmpty && numbered != item.numbered { closeList() }
                numbered = item.numbered
                items.append(set(item.rest, plainWeight: false))
                continue
            }
            closeList()
            if let level = headingLevel(line, plain, body: body) {
                out.headings += 1
                out.html += "\n<h\(level)>\(set(line, plainWeight: true))</h\(level)>"
                continue
            }
            if plain.count >= PageWriter.sentence {
                out.prose += plain.count
                out.paragraphs.append(plain)
            }
            out.html += "\n<p>\(set(line, plainWeight: false))</p>"
        }
        closeList()
        return out
    }

    /// The runs with the letters that stand for pictures made into the
    /// pictures, or taken out.
    static func placed(_ pictures: [String], in runs: [StyledRun]) -> [StyledRun] {
        let places = runs.reduce(0) { $0 + $1.text.filter { $0 == Embedded.mark }.count }
        guard places > 0 else { return runs }
        var left = (places == pictures.count ? pictures : [])[...]
        return runs.flatMap { run -> [StyledRun] in
            let parts = run.text.split(
                separator: Embedded.mark, omittingEmptySubsequences: false)
            return parts.enumerated().flatMap { index, part -> [StyledRun] in
                var words = run
                words.text = String(part)
                guard index > 0 else { return [words] }
                var picture = StyledRun("", size: run.size)
                picture.picture = left.popFirst() ?? ""
                return [picture, words]
            }
        }
    }

    private static func image(_ run: StyledRun) -> String {
        "<img src=\"\(PageWriter.escaped(run.picture))\" alt=\"\">"
    }

    /// The size most of the letters are set in.
    static func bodySize(_ runs: [StyledRun]) -> Double {
        var letters: [Double: Int] = [:]
        for run in runs { letters[run.size, default: 0] += run.text.count }
        return letters.max { ($0.value, -$0.key) < ($1.value, -$1.key) }?.key ?? 12
    }

    static func lines(_ runs: [StyledRun]) -> [[StyledRun]] {
        var lines: [[StyledRun]] = [[]]
        for run in runs {
            if !run.picture.isEmpty {
                lines[lines.count - 1].append(run)
                continue
            }
            let parts = run.text.split(
                omittingEmptySubsequences: false,
                whereSeparator: { $0 == "\n" || $0 == "\r" || $0 == "\u{2029}" || $0 == "\r\n" })
            for (index, part) in parts.enumerated() {
                if index > 0 { lines.append([]) }
                if !part.isEmpty {
                    var piece = run
                    piece.text = String(part)
                    lines[lines.count - 1].append(piece)
                }
            }
        }
        return lines
    }

    private static func headingLevel(
        _ line: [StyledRun], _ plain: String, body: Double
    ) -> Int? {
        guard plain.count <= 160 else { return nil }
        let size = line.filter { !$0.text.allSatisfy(\.isWhitespace) }.map(\.size).min() ?? body
        if size >= body * 1.7 { return 1 }
        if size >= body * 1.3 { return 2 }
        if size >= body * 1.12 { return 3 }
        let bold = line.allSatisfy { $0.bold || $0.text.allSatisfy(\.isWhitespace) }
        guard bold, plain.count <= 80, let last = plain.last, !".,;:".contains(last) else {
            return nil
        }
        return 3
    }

    /// A line that opens with a bullet or a number and a tab, as the system's
    /// text views write their lists.
    private static func item(_ line: [StyledRun]) -> (numbered: Bool, rest: [StyledRun])? {
        let words = line.map(\.text).joined()
        guard let match = words.firstMatch(
                of: #/^\s*(?:([•◦▪‣⁃·\-–])|(\d{1,3}|[a-z])[.)])[\t ]+/#),
            words.hasPrefix("\t") || match.output.1 != nil && match.output.1 != "-"
                || match.output.0.hasSuffix("\t")
        else { return nil }
        var skip = match.output.0.count
        var rest: [StyledRun] = []
        for var run in line {
            if skip >= run.text.count, run.picture.isEmpty {
                skip -= run.text.count
                continue
            }
            run.text = String(run.text.dropFirst(skip))
            skip = 0
            rest.append(run)
        }
        return (match.output.2 != nil, rest)
    }

    private static func set(_ line: [StyledRun], plainWeight: Bool) -> String {
        line.map { run in
            if !run.picture.isEmpty { return image(run) }
            var html = PageWriter.escaped(run.text)
            if run.text.allSatisfy(\.isWhitespace) { return html }
            if run.fixed { html = "<code>\(html)</code>" }
            if run.italic { html = "<em>\(html)</em>" }
            if run.bold && !plainWeight { html = "<strong>\(html)</strong>" }
            if run.link.hasPrefix("http") {
                html = "<a href=\"\(PageWriter.escaped(run.link))\">\(html)</a>"
            }
            return html
        }.joined()
    }
}
