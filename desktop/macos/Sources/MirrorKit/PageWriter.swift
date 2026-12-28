import CoreGraphics
import Foundation

/// A page put back together from what was read off the screen.
public struct Written: Equatable, Sendable {
    public var html = ""
    /// Letters of text, wherever they are.
    public var letters = 0
    /// Letters in running paragraphs, which is what there is to read.
    public var prose = 0
    /// How much there is in the best stretch of it: sentences count for a
    /// stretch, and labels, links and tables in among them count against it.
    /// A front page has as many sentences as a story and none of them long
    /// together.
    public var stretch = 0
    /// Letters of labels and links that come before the first stretch worth
    /// the name. Under a shop's shelves there is small print as long as a
    /// story, and nobody is there for it.
    public var lead = 0
    /// Letters inside links.
    public var linked = 0
    /// Buttons, fields and other things to operate.
    public var controls = 0
    /// Lines of verse, and the letters in them.
    public var verses = 0
    public var versed = 0
    public var headings = 0
    public var pictures = 0
    /// The largest share of the page's visible area a film takes.
    public var film = 0.0
    /// The running paragraphs, for telling where in the page somebody has
    /// scrolled to from the words under a point.
    public var paragraphs: [String] = []
    /// How the paragraphs begin that show in the window, the first few.
    public var seen: [String] = []

    public init() {}

    /// Whether another reading of a page says what this one did. A menu that
    /// marks where somebody is, or a button that lights up, changes the names
    /// a page gives its boxes and nothing that is read.
    func says(whatIsIn other: Written) -> Bool {
        html == other.html || Self.unnamed(html) == Self.unnamed(other.html)
    }

    private static func unnamed(_ html: String) -> String {
        html.replacingOccurrences(
            of: #" (?:class|id)="[^"]*""#, with: "", options: .regularExpression)
    }
}

/// Writes a tree of pieces as the simple page it was before a browser drew
/// it: headings, paragraphs, lists, tables, links and pictures.
///
/// The accessibility tree was made to be spoken, so it has the words in
/// order and says what is a heading and what is a list. What it has lost is
/// everything that was only space: two captions on two lines arrive as one
/// run with nothing between them. The frames still say where each run was
/// drawn, and that is how the space is put back.
public struct PageWriter {
    private var out = Written()
    private let view: CGRect
    /// The page's own address, without the place in it.
    private var address = ""
    /// Every run of words, picture and table that can be seen.
    private var drawn: [CGRect] = []
    /// Whether the words being written are a raised or a lowered mark, which
    /// belongs to the word it is on wherever it is said to be.
    private var isRaised = false
    /// Where the last run of the paragraph being written was drawn, and what
    /// it ended with. `start` is the left edge of the line it is in.
    private var before: (frame: CGRect, end: Character, letters: Int, start: Double, isSaid: Bool)?
    /// The box the lines being written are set across.
    private var column = CGRect.zero
    /// How many times so far a line ended on purpose with an empty one after
    /// it, and with none.
    private var parted = 0
    private var broken = 0
    /// Empty lines written so far.
    private var gaps = 0
    /// Two sentences may have an empty line between them, and nothing seen
    /// before them said whether this page has any.
    private var unsure = false
    private static func page(_ address: String) -> String {
        String(address.prefix { $0 != "#" })
    }

    /// Whether a link goes to a place in the page it is on: a note, or a
    /// heading that is a link to itself so that it can be copied.
    private func leadsHere(_ link: Piece) -> Bool {
        !address.isEmpty && link.address.contains("#") && Self.page(link.address) == address
    }

    /// Whether what is being written stands beside the page's own text: its
    /// menus, its foot, a box laid over it.
    private var isAside = false
    /// Boxes the text runs beside, which shorten the lines next to them.
    private var beside: [CGRect] = []
    /// The stretch of sentences being written: what it is worth so far, and
    /// how many letters of the page had been written when it last grew.
    private var running = (worth: 0, upTo: 0)
    /// Short lines one under another, with no link in them.
    private var verse = (lines: 0, letters: 0)

    /// `view` is the part of the page that shows, for weighing a film by.
    public static func write(_ piece: Piece, view: CGRect = .zero) -> Written {
        write(cleared: piece.cleared, view: view)
    }

    static func write(cleared page: Piece, view: CGRect) -> Written {
        var writer = PageWriter(view: view)
        writer.address = Self.page(page.address)
        Self.draw(page, into: &writer.drawn)
        writer.blocks(page.children.isEmpty ? [page] : page.children)
        // Scrolled down, a page shows how it parts its paragraphs only after
        // the ones that are out of sight above.
        if writer.unsure, writer.parted > writer.broken {
            var again = PageWriter(view: view)
            again.address = writer.address
            again.drawn = writer.drawn
            again.parted = writer.parted
            again.broken = writer.broken
            again.blocks(page.children.isEmpty ? [page] : page.children)
            writer = again
        }
        writer.endVerse()
        return writer.out
    }

    private init(view: CGRect) {
        self.view = view
    }

    private static func draw(_ piece: Piece, into drawn: inout [CGRect]) {
        if ["AXStaticText", "AXImage", "AXTable"].contains(piece.role),
            piece.frame.width > 1, piece.frame.height > 1
        {
            drawn.append(piece.frame)
        }
        piece.children.forEach { draw($0, into: &drawn) }
    }

    // MARK: Blocks

    /// Writes pieces one under another, gathering the runs of text between
    /// the blocks into paragraphs.
    ///
    /// A box set beside the opening of a page comes before it in the tree, and
    /// read in that order an encyclopedia's page begins with its table of
    /// facts. It waits until the words beside it have been read.
    private mutating func blocks(_ pieces: [Piece]) {
        var run: [Piece] = []
        var aside: [Piece] = []
        var past = 0
        for (index, piece) in pieces.enumerated() where index >= past {
            let set = Self.lines(in: pieces[index...])
            if !set.isEmpty {
                paragraph(run)
                run = []
                poem(set)
                past = index + set.count
                continue
            }
            let next = index + 1 < pieces.count ? pieces[index + 1] : nil
            if isInline(piece, after: run.last, before: next) {
                run.append(piece)
                continue
            }
            paragraph(run)
            run = []
            if !aside.isEmpty, begins(piece, under: aside) {
                aside.forEach { block($0) }
                aside = []
            }
            let floats = stands(piece, beside: pieces[(index + 1)...])
            if floats { beside.append(piece.frame) }
            if floats && out.paragraphs.isEmpty {
                aside.append(piece)
            } else {
                block(piece)
            }
        }
        paragraph(run)
        aside.forEach { block($0) }
    }

    /// Whether the words that come next are drawn beside a piece and not
    /// under it.
    ///
    /// Boxes stand one over another beside the same words, a picture and then
    /// a table of facts. What follows the picture is then the table, and the
    /// words come after that, some of them above the table and some beside
    /// it. Those are looked for further on, where they have to be more than
    /// the box holds: a column with a caption beside it is not the caption's
    /// box.
    private func stands(_ piece: Piece, beside next: ArraySlice<Piece>) -> Bool {
        let isNarrow = { [width = column.width] (box: Piece) in
            width == 0 || box.frame.width <= width * 0.5
        }
        guard piece.frame.width > 40, piece.frame.height > 80, isNarrow(piece),
            // A column of sentences is what the page is, whatever is beside it.
            Self.sentences(in: piece) < 600
        else { return false }
        // Words that are scrolled out of sight have no place to be told by, so
        // a box right under one that stands beside them is taken to as well.
        if let above = beside.last, Self.shareEdge(piece.frame, above),
            (-4...60).contains(piece.frame.minY - above.maxY)
        {
            return true
        }
        let own = Self.said(piece).count
        var isNearest = true
        for other in next.prefix(6) {
            guard let words = Self.firstWords(other) else { continue }
            if isNearest, words.minY < piece.frame.maxY - words.height,
                Self.lies(words, beside: piece.frame)
            {
                return true
            }
            isNearest = false
            if Self.said(other).count > max(own, Self.sentence),
                Self.runs(other, beside: piece.frame)
            {
                return true
            }
            let isStacked = isNarrow(other) && Self.shareEdge(other.frame, piece.frame)
            guard isStacked || other.frame.maxY <= piece.frame.minY else { return false }
        }
        return false
    }

    private static func shareEdge(_ one: CGRect, _ other: CGRect) -> Bool {
        abs(one.maxX - other.maxX) < 4 || abs(one.minX - other.minX) < 4
    }

    /// Whether words are level with a box and wholly to one side of it.
    private static func lies(_ words: CGRect, beside box: CGRect) -> Bool {
        words.minY < box.maxY && words.maxY > box.minY
            && (words.maxX <= box.minX + 4 || words.minX >= box.maxX - 4)
    }

    /// Whether any words in a piece are.
    private static func runs(_ piece: Piece, beside box: CGRect) -> Bool {
        if piece.role == "AXStaticText" {
            return piece.frame.height > 1 && lies(piece.frame, beside: box)
        }
        return piece.children.contains { runs($0, beside: box) }
    }

    /// Whether what is beside those boxes has come to its end: a heading
    /// opens the next part of the page, and anything drawn lower is past them.
    private func begins(_ piece: Piece, under aside: [Piece]) -> Bool {
        var first: Piece? = piece
        while let look = first, look.role == "AXGroup" { first = look.children.first }
        if first?.role == "AXHeading" { return true }
        let end = aside.map(\.frame.maxY).max() ?? 0
        return Self.firstWords(piece).map { $0.minY >= end } ?? false
    }

    /// Letters in a piece that are in runs long enough to be sentences.
    private static func sentences(in piece: Piece) -> Int {
        if piece.role == "AXStaticText" {
            return piece.value.count >= sentence ? piece.value.count : 0
        }
        return piece.children.reduce(0) { $0 + sentences(in: $1) }
    }

    /// Where the first words in a piece are drawn.
    private static func firstWords(_ piece: Piece) -> CGRect? {
        if piece.role == "AXStaticText" {
            return piece.frame.height > 1 && !piece.value.isEmpty ? piece.frame : nil
        }
        return piece.children.lazy.compactMap(firstWords).first
    }

    private mutating func block(_ piece: Piece) {
        let outer = column
        column = piece.frame
        defer { column = outer }
        let wasAside = isAside
        defer { isAside = wasAside }
        if Self.besides.contains(piece.subrole) { isAside = true }
        if let tag = Self.landmarks[piece.subrole] {
            wrap(tag, piece) { $0.blocks(piece.children) }
            return
        }
        switch piece.role {
        case "AXHeading":
            let level = min(max(piece.level, 1), 6)
            out.headings += 1
            let linked = out.linked
            wrap("h\(level)", piece) { $0.inline(piece.children, or: piece.title) }
            // A headline that leads somewhere else is the end of whatever was
            // being told before it.
            if out.linked > linked { running = (0, out.letters) }
        case "AXImage":
            picture(piece)
        case "AXList":
            list(piece)
        case "AXTable":
            table(piece)
        case "AXTextArea" where piece.children.isEmpty:
            for line in piece.value.split(separator: "\n") {
                text(String(line), as: "p")
            }
        case "AXBlockquote":
            wrap("blockquote", piece) { $0.blocks(piece.children) }
        case let role where Self.operated.contains(role):
            out.controls += 1
        case let role where Self.passedOver.contains(role):
            break
        default:
            container(piece)
        }
    }

    private mutating func container(_ piece: Piece) {
        if let (picture, caption) = Self.captioned(piece) {
            figure(piece, picture, caption)
            return
        }
        let fields = Self.fields(in: piece)
        if fields > 0 {
            out.controls += fields
            return
        }
        switch piece.subrole {
        case "AXVideo", "AXAudio":
            let shows = piece.frame.intersection(view)
            if !shows.isNull, view.width > 0, view.height > 0 {
                let share = shows.width * shows.height / (view.width * view.height)
                out.film = max(out.film, share)
            }
        case "AXDocumentMath":
            formula(piece, alone: true)
        case "AXFigure":
            wrap("figure", piece) { $0.blocks(piece.children) }
        case "AXCodeStyleGroup", "AXPreformattedStyleGroup":
            listing(piece)
        case "AXBlockquote":
            wrap("blockquote", piece) { $0.blocks(piece.children) }
        case "AXTerm", "AXDefinition", "AXDescriptionListDetail":
            let tag = piece.subrole == "AXTerm" ? "dt" : "dd"
            wrap(tag, piece) { $0.blocks(piece.children) }
        case "AXDescriptionList", "AXDefinitionList":
            wrap("dl", piece) { $0.blocks(piece.children) }
        default:
            if let heading = Self.heading(of: piece) {
                block(heading)
                return
            }
            // A box with a name of its own keeps it: the names are how the
            // article finder tells a menu from a story.
            if piece.domID.isEmpty && piece.domClass.isEmpty {
                blocks(piece.children)
            } else {
                wrap("div", piece) { $0.blocks(piece.children) }
            }
        }
    }

    /// How many boxes to type in a piece has, when they and what they are
    /// called are all there is in it. The names say nothing without them.
    private static func fields(in piece: Piece) -> Int {
        var fields = 0
        var left = 60
        func look(_ piece: Piece) -> Bool {
            switch piece.role {
            case "AXTextField", "AXComboBox":
                fields += 1
                return true
            case "AXHeading", "AXImage", "AXTable", "AXTextArea":
                return false
            default:
                left -= piece.value.utf16.count
                return left >= 0 && piece.children.allSatisfy(look)
            }
        }
        return look(piece) ? fields : 0
    }

    /// The heading of a box that holds one and nothing else but the small
    /// links some pages put on its line, to edit the part under it or to copy
    /// its address. They are tools of the page and no part of what it says.
    private static func heading(of piece: Piece) -> Piece? {
        let headings = piece.children.filter { $0.role == "AXHeading" }
        guard headings.count == 1, let heading = headings.first, piece.children.count > 1
        else { return nil }
        let tools = piece.children.allSatisfy { other in
            other == heading || (["AXLink", "AXButton"].contains(other.role)
                && other.frame.minX >= heading.frame.maxX - 2
                && other.frame.minY <= heading.frame.maxY
                && letters(in: other) <= 12)
        }
        return tools ? heading : nil
    }

    /// Lines kept as they were typed, broken where the screen broke them.
    private mutating func listing(_ piece: Piece) {
        var words = ""
        var last: CGRect?
        // Code that has its line ends needs none put in. A site that sets
        // each line in a box of its own leaves them out.
        let hasEnds = Self.said(piece).contains("\n")
        func gather(_ piece: Piece) {
            if piece.role == "AXStaticText" {
                if !hasEnds, let last, piece.frame.minY > last.midY { words += "\n" }
                words += piece.value
                last = piece.frame
            }
            piece.children.forEach(gather)
        }
        gather(piece)
        words = words.trimmingCharacters(in: .newlines)
        guard !words.isEmpty else { return }
        out.letters += words.count
        // Code between two paragraphs is part of what is being read, and says
        // nothing by itself: it neither adds to a stretch nor ends one.
        running.upTo += words.count
        out.html += "\n<pre>\(Self.escaped(words))</pre>"
    }

    private mutating func list(_ piece: Piece) {
        let items = piece.children.filter { !$0.children.isEmpty || !$0.value.isEmpty }
        let numbered = items.contains { item in
            item.children.contains {
                $0.role == "AXListMarker" && ($0.value.first?.isNumber ?? false)
            }
        }
        wrap(numbered ? "ol" : "ul", piece) { writer in
            for item in items {
                if item.role == "AXList" {
                    writer.list(item)
                } else {
                    writer.wrap("li", item) { writer in
                        let (letters, linked) = (writer.out.letters, writer.out.linked)
                        let count = writer.out.paragraphs.count
                        writer.flow(item.children.isEmpty ? [item] : item.children)
                        // Its paragraphs, if it had any, have been weighed.
                        if writer.out.paragraphs.count == count {
                            writer.weigh(
                                [item], letters: writer.out.letters - letters,
                                linked: writer.out.linked - linked)
                        }
                    }
                }
            }
        }
    }

    private mutating func table(_ piece: Piece) {
        let rows = piece.children.filter { $0.role == "AXRow" }
        guard !rows.isEmpty else {
            blocks(piece.children)
            return
        }
        wrap("table", piece) { writer in
            var captions = Set<Int>()
            for (number, row) in rows.enumerated() where !captions.contains(number) {
                if number + 1 < rows.count, let caption = Self.caption(rows[number + 1], of: row) {
                    captions.insert(number + 1)
                    writer.wrap("tr", row) { writer in
                        writer.out.html += "<td><figure>"
                        writer.flow(row.children[0].children)
                        writer.out.html += "<figcaption>"
                        writer.inline(caption, or: "")
                        writer.out.html += "</figcaption></figure></td>"
                    }
                    continue
                }
                writer.wrap("tr", row) { writer in
                    for cell in row.children where cell.role == "AXCell" || !cell.children.isEmpty {
                        let heads = cell.subrole.contains("Header")
                        writer.wrap(heads ? "th" : "td", cell) { $0.flow(cell.children) }
                    }
                }
            }
        }
    }

    /// The words of a row that are what the picture alone in the row over it
    /// is called, as in a box of facts at the side of an article.
    private static func caption(_ row: Piece, of over: Piece) -> [Piece]? {
        func pictures(_ piece: Piece) -> Int {
            (piece.role == "AXImage" ? 1 : 0) + piece.children.reduce(0) { $0 + pictures($1) }
        }
        guard over.children.count == 1, row.children.count == 1, pictures(over) == 1,
            letters(in: over) == 0, pictures(row) == 0, (3..<160).contains(letters(in: row)),
            let cell = row.children.first, !cell.subrole.contains("Header"),
            cell.children.allSatisfy({ isWords($0) })
        else { return nil }
        return cell.children
    }

    private mutating func picture(_ piece: Piece) {
        guard piece.address.hasPrefix("http") || piece.address.hasPrefix("data:image") else {
            return
        }
        out.pictures += 1
        // A picture further down the page has no size until it is scrolled
        // to, and one written as nothing by nothing is taken for a tracker.
        let size = piece.frame.width > 1 && piece.frame.height > 1
            ? " width=\"\(Int(piece.frame.width))\" height=\"\(Int(piece.frame.height))\"" : ""
        // Browsers put words of their own where a page left none.
        let asked = piece.label.hasPrefix("To get missing image descriptions")
            || piece.label.hasPrefix("Unlabel") || Self.isFileName(piece.label)
        let label = asked ? "" : piece.label
        out.html += "\n<img alt=\"\(Self.escaped(label))\" "
            + "src=\"\(Self.escaped(piece.address))\"\(size)\(names(piece))>"
    }

    /// The picture and the words of a box that has one picture in it, and set
    /// close against it a few words no wider than it is. Few sites say that
    /// those are its caption, and on a page they look like nothing else.
    ///
    /// A name printed over the picture says whose it is. It comes after what
    /// the picture is of.
    private static func captioned(_ piece: Piece) -> (picture: Piece, caption: [Piece])? {
        guard ["", "AXFigure"].contains(piece.subrole), !piece.children.isEmpty else { return nil }
        var pictures: [Piece] = []
        var words: [Piece] = []
        func sort(_ piece: Piece) -> Bool {
            if piece.role == "AXImage" {
                pictures.append(piece)
                return pictures.count == 1
            }
            if isWords(piece) {
                if says(piece) { words.append(piece) }
                return true
            }
            guard piece.role == "AXGroup" || piece.role == "AXLink" else { return false }
            return piece.children.allSatisfy(sort)
        }
        guard piece.children.allSatisfy(sort), let picture = pictures.first?.frame,
            picture.width >= 90, picture.height >= 30, !words.isEmpty,
            (3..<500).contains(words.reduce(0) { $0 + letters(in: $1) })
        else { return nil }
        let close = words.allSatisfy { word in
            word.frame.minX > picture.minX - 24 && word.frame.maxX < picture.maxX + 40
        }
        let under = words.filter { $0.frame.minY > picture.maxY - 4 }
        let over = words.filter { $0.frame.maxY < picture.minY + 4 }
        let gap = min(
            under.map { $0.frame.minY - picture.maxY }.min() ?? .infinity,
            over.map { picture.minY - $0.frame.maxY }.min() ?? .infinity)
        guard close, gap < 28 else { return nil }
        return (pictures[0], over + under + words.filter { !under.contains($0) && !over.contains($0) })
    }

    private static func said(_ piece: Piece) -> String {
        piece.role == "AXStaticText"
            ? piece.value.trimmingCharacters(in: .whitespaces)
            : piece.children.map(said).joined()
    }

    private static func says(_ piece: Piece) -> Bool {
        piece.value.contains { !$0.isWhitespace } || piece.children.contains(where: says)
    }

    /// Whether a box has nothing in it but a line or a few of words.
    private static func isWords(_ piece: Piece) -> Bool {
        switch piece.role {
        case "AXStaticText": return true
        case "AXLink", "AXGroup": return piece.children.allSatisfy(isWords)
        default: return false
        }
    }

    private mutating func figure(_ piece: Piece, _ picture: Piece, _ caption: [Piece]) {
        wrap("figure", piece) { writer in
            writer.picture(picture)
            writer.out.html += "<figcaption>"
            for (number, part) in caption.enumerated() {
                if number > 0 {
                    let ended = writer.before.map { ".!?\u{2026}".contains($0.end) } ?? false
                    writer.out.html += ended ? " " : ". "
                }
                writer.before = nil
                writer.inline(part)
            }
            writer.before = nil
            writer.out.html += "</figcaption>"
        }
    }

    /// Whether a picture's description is only the end of its address, which
    /// is what a browser says of one that was given none.
    private static func isFileName(_ label: String) -> Bool {
        !label.contains(" ") && (label.hasPrefix("/") || label.contains("?")
            || label.contains(#/\.(jpe?g|png|gif|webp|svg|avif)$/#.ignoresCase()))
    }

    // MARK: Formulas

    /// Writes a formula in the markup it was drawn from. The tree keeps what
    /// is over what and what is raised, which is all a formula is, and the
    /// reader sets it again in its own type.
    private mutating func formula(_ piece: Piece, alone: Bool) {
        let letters = Self.letters(in: piece)
        guard letters > 0 else { return }
        out.letters += letters
        before = nil
        out.html += alone ? "\n<math display=\"block\">" : "<math>"
        out.html += piece.children.map(Self.markup).joined() + "</math>"
    }

    private static func letters(in piece: Piece) -> Int {
        piece.value.count + letters(in: piece.children)
    }

    private static func letters(in pieces: [Piece]) -> Int {
        pieces.reduce(0) { $0 + letters(in: $1) }
    }

    private static func markup(_ piece: Piece) -> String {
        if piece.role == "AXStaticText" { return escaped(piece.value) }
        let parts = piece.children.map(markup)
        let inside = parts.isEmpty ? escaped(piece.value) : parts.joined()
        func set(_ tag: String) -> String { "<\(tag)>\(inside)</\(tag)>" }
        // One part under another is known by where it is drawn, and by name
        // where nothing has been drawn yet.
        let raised = parts.count == 2 && {
            let (base, mark) = (piece.children[0], piece.children[1])
            if piece.label == "raised" || piece.label == "lowered" { return piece.label == "raised" }
            return mark.frame.midY < base.frame.midY
        }()
        switch (piece.subrole, parts.count) {
        case ("AXMathFraction", 2): return set("mfrac")
        case ("AXMathSquareRoot", _): return set("msqrt")
        case ("AXMathRoot", 2): return set("mroot")
        case ("AXMathSubscriptSuperscript", 3): return set("msubsup")
        case ("AXMathSubscriptSuperscript", 2): return set(raised ? "msup" : "msub")
        case ("AXMathUnderOver", 3): return set("munderover")
        case ("AXMathUnderOver", 2): return set(raised ? "mover" : "munder")
        case ("AXMathTable", _): return set("mtable")
        case ("AXMathTableRow", _): return set("mtr")
        case ("AXMathTableCell", _): return set("mtd")
        case ("AXMathText", _): return set("mtext")
        case ("AXMathIdentifier", _): return set("mi")
        case ("AXMathNumber", _): return set("mn")
        case ("AXMathOperator", _): return set("mo")
        default: return parts.count == 1 ? inside : set("mrow")
        }
    }

    // MARK: Runs of text

    /// Writes pieces inside something that is one line's worth, such as an
    /// item or a cell, keeping text as text and blocks as blocks.
    private mutating func flow(_ pieces: [Piece]) {
        let pieces = pieces.filter { $0.role != "AXListMarker" }
        // A box holding only words, inside an item, is the item's words.
        if pieces.count == 1, let only = pieces.first, only.role == "AXGroup",
            only.subrole.isEmpty
        {
            flow(only.children)
            return
        }
        if pieces.allSatisfy({ isInline($0, after: nil) }) {
            inline(pieces, or: "")
        } else {
            blocks(pieces)
        }
    }

    /// The boxes at the start of `pieces` that are lines of one text and not
    /// paragraphs of their own, with the empty ones that part its verses.
    ///
    /// A poem on the web is often a box to each line, which to a browser is
    /// what a paragraph is. Paragraphs have a space between them and lines
    /// have none. Out of sight that cannot be told, and there an empty box
    /// among them says it: nobody puts one where there is a space already.
    private static func lines(in pieces: ArraySlice<Piece>) -> [Piece] {
        guard let first = pieces.first, isLine(first) else { return [] }
        var set: [Piece] = []
        var lines = 0
        var gaps: [CGFloat] = []
        var isParted = false
        for piece in pieces {
            let isGap = piece.role == "AXGroup" && !says(piece) && letters(in: piece) == 0
                && !holdsAnything(piece)
            guard isGap || (isLine(piece) && piece.domClass == first.domClass) else { break }
            if let last = set.last, !isGap, says(last), last.frame.height > 1, piece.frame.height > 1 {
                gaps.append((piece.frame.minY - last.frame.maxY) / last.frame.height)
            }
            if !isGap {
                lines += 1
                isParted = isParted || set.last.map { !says($0) } ?? false
            }
            set.append(piece)
        }
        while let last = set.last, !says(last) { set.removeLast() }
        // The numbers along the side of a chart are set as close.
        guard letters(in: set) >= lines * 20 else { return [] }
        let isTight = gaps.isEmpty ? isParted && lines >= 8 : gaps.allSatisfy { abs($0) < 0.2 }
        return lines >= 4 && isTight ? set : []
    }

    /// Whether a box holds one line of words, with nothing in it to press.
    private static func isLine(_ piece: Piece) -> Bool {
        func isPlain(_ piece: Piece) -> Bool {
            piece.role == "AXStaticText"
                || (piece.role == "AXGroup" && (piece.subrole.isEmpty || styles[piece.subrole] != nil)
                    && piece.children.allSatisfy(isPlain))
        }
        return piece.role == "AXGroup" && piece.subrole.isEmpty && isPlain(piece) && says(piece)
            && letters(in: piece) <= 90
    }

    private static func holdsAnything(_ piece: Piece) -> Bool {
        piece.children.contains { $0.role != "AXGroup" && $0.role != "AXStaticText" || holdsAnything($0) }
    }

    /// Writes lines set one under another as they were set, a verse to a
    /// paragraph.
    private mutating func poem(_ set: [Piece]) {
        let count = set.filter(Self.says).count
        let isVerse = count >= 8
        if isVerse {
            out.verses += count
            out.versed += Self.letters(in: set)
        }
        for verse in set.split(whereSeparator: { !Self.says($0) }) {
            let from = out.letters
            out.html += "\n<p>"
            for (number, line) in verse.enumerated() {
                if number > 0 { out.html += "<br>" }
                before = nil
                inline(line)
            }
            out.html += "</p>"
            if isVerse {
                endVerse()
                grow(by: out.letters - from)
                remember(Array(verse))
            } else {
                weigh(Array(verse), letters: out.letters - from, linked: 0)
            }
        }
        before = nil
    }

    private mutating func paragraph(_ run: [Piece]) {
        guard !run.isEmpty else { return }
        let from = out.html.endIndex
        let letters = out.letters
        let linked = out.linked
        out.html += "\n<p>"
        before = nil
        // A run with empty lines in it is as many paragraphs as they make of
        // it, and each is counted and found by its own words.
        var parts = [(from: 0, letters: letters, linked: linked)]
        for (number, piece) in run.enumerated() {
            let (known, upTo, inLinks) = (gaps, out.letters, out.linked)
            inline(piece)
            if gaps != known { parts.append((number, upTo, inLinks)) }
        }
        let written = out.letters - letters
        // A number alone on its line is a count of votes or of replies.
        let line = run.count == 1 ? Self.said(run[0]) : ""
        let isCount = written < 8 && line.contains(where: \.isNumber)
            && line.allSatisfy { $0.isNumber || "+-\u{2212},.kKmM".contains($0) }
        // The arrows, bars and brackets a thread is worked with, on a line of
        // their own. Stars or a dash between two parts of a story stay.
        let said = written < 12 ? run.map(Self.said).joined() : ""
        let isMarks = said.contains(where: { "|[]\u{25B2}\u{25BC}".contains($0) })
            && !said.contains(where: { $0.isLetter || $0.isNumber })
        let isNothing = written == 0 || isCount || isMarks
        if isNothing { out.letters = letters }
        if isNothing && !out.html[from...].contains("<img") {
            out.html.removeSubrange(from...)
            return
        }
        out.html += "</p>"
        guard parts.count > 1 else {
            weigh(run, letters: written, linked: out.linked - linked)
            return
        }
        parts.append((run.count, out.letters, out.linked))
        for (part, next) in zip(parts, parts.dropFirst()) {
            weigh(
                Array(run[part.from..<next.from]), letters: next.letters - part.letters,
                linked: next.linked - part.linked)
        }
    }

    /// Counts a paragraph as prose when it is long enough to be a sentence
    /// and is not mostly links.
    private mutating func weigh(_ run: [Piece], letters: Int, linked: Int) {
        guard letters >= Self.sentence, linked * 2 < letters else {
            if linked == 0, letters >= 12 {
                verse = (verse.lines + 1, verse.letters + letters)
            } else if letters > 0 {
                endVerse()
            }
            return
        }
        endVerse()
        grow(by: letters)
        remember(run)
    }

    /// Keeps the words of a paragraph, by which a place in the page is found.
    private mutating func remember(_ run: [Piece]) {
        var words = ""
        func gather(_ piece: Piece) {
            if piece.role == "AXStaticText" { words += piece.value }
            piece.children.forEach(gather)
        }
        run.forEach(gather)
        words = words.trimmingCharacters(in: .whitespacesAndNewlines)
        out.paragraphs.append(words)
        let frame = run.reduce(CGRect.null) { $0.union($1.frame) }
        if !isAside, out.seen.count < 6, frame.height > 0, view.contains(CGPoint(x: frame.midX, y: frame.minY + 8)) {
            out.seen.append(String(words.prefix(50)))
        }
    }

    /// Counts sentences that have just been written, against everything else
    /// written since the last ones.
    private mutating func grow(by letters: Int) {
        out.prose += letters
        let between = max(0, out.letters - letters - running.upTo)
        running = (max(0, running.worth - between * 2) + letters, out.letters)
        if out.stretch < 600, running.worth >= 600 { out.lead = out.letters - out.prose }
        out.stretch = max(out.stretch, running.worth)
    }

    /// Counts lines of verse as what they are. Not one of them is as long as a
    /// sentence, and eight together with no link in any are no menu.
    private mutating func endVerse() {
        if verse.lines >= 8, verse.letters >= verse.lines * 20 { grow(by: verse.letters) }
        verse = (0, 0)
    }

    private mutating func text(_ line: String, as tag: String) {
        let trimmed = line.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty else { return }
        out.letters += trimmed.count
        if trimmed.count >= Self.sentence {
            out.prose += trimmed.count
            out.paragraphs.append(trimmed)
        }
        out.html += "\n<\(tag)>\(Self.escaped(trimmed))</\(tag)>"
    }

    private mutating func inline(_ pieces: [Piece], or title: String) {
        before = nil
        let letters = out.letters
        pieces.forEach { inline($0) }
        if out.letters == letters, !title.isEmpty {
            out.letters += title.count
            out.html += Self.escaped(title)
        }
    }

    private mutating func inline(_ piece: Piece) {
        switch piece.role {
        case "AXStaticText":
            words(piece)
        case "AXLink":
            let letters = out.letters
            let real = piece.address.hasPrefix("http")
            if real { out.html += "<a href=\"\(Self.escaped(piece.address))\">" }
            piece.children.forEach { inline($0) }
            if real { out.html += "</a>" }
            if !leadsHere(piece) { out.linked += out.letters - letters }
        case "AXImage":
            picture(piece)
        case let role where Self.operated.contains(role):
            out.controls += 1
        case "AXGroup" where piece.subrole == "AXDocumentMath":
            formula(piece, alone: false)
        default:
            let tag = Self.styles[piece.subrole]
            let outside = isRaised
            isRaised = isRaised || tag == "sup" || tag == "sub"
            if let tag { out.html += "<\(tag)>" }
            piece.children.forEach { inline($0) }
            if let tag { out.html += "</\(tag)>" }
            isRaised = outside
        }
    }

    private mutating func words(_ piece: Piece) {
        let value = piece.value
        guard let first = value.first, let last = value.last else { return }
        if let before, !before.end.isWhitespace, !first.isWhitespace,
            !Self.closing.contains(first), !Self.opening.contains(before.end),
            !(Self.isUnspaced(first) && Self.isUnspaced(before.end))
        {
            let below = piece.frame.minY > before.frame.midY && piece.frame.height > 0
            let gap = piece.frame.minX - before.frame.maxX
            // A small raised number stands a little off the word it is on, and
            // that is measured by the word and not by the number.
            let size = max(piece.frame.height, before.frame.height)
            let raised = piece.frame.height < before.frame.height * 0.8 && first == "["
            let mark = first == "[" || first == "'" || isRaised
            let back =
                !mark
                && Self.startsBack(piece.frame, after: before.frame, letters: before.letters)
            if below || back || (gap > size * 0.2 && !raised) { out.html += " " }
        }
        if let before {
            let line = before.frame
            if column.width > 0, before.isSaid || abs(before.start - line.minX) < 1,
                isParted(line, letters: before.letters, isSaid: before.isSaid, from: piece)
            {
                gaps += 1
                out.html += "<br><br>"
            } else if endsShort(line, letters: before.letters, from: before.start, then: piece) {
                broken += 1
                out.html += "<br>"
            }
        }
        out.html += Self.escaped(value)
        out.letters += value.count
        let sameLine = before.map { piece.frame.minY < $0.frame.maxY - 4 } ?? false
        let start = sameLine ? min(before?.start ?? piece.frame.minX, piece.frame.minX) : piece.frame.minX
        // Whether a sentence ends here, inside whatever brackets or quotes.
        let isSaid = value.last { !$0.isWhitespace && !"\"\u{201D}\u{2019})]".contains($0) }
            .map { ".!?:\u{2026}".contains($0) } ?? (value == "]")
        before = (piece.frame, last, value.count, start, isSaid)
    }

    /// Whether an empty line stands between two runs of words, which is how an
    /// essay with no paragraphs in its code tells one from the next.
    ///
    /// Two lines of one paragraph are never a whole line apart, unless
    /// something on one of them is taller than the words are.
    private mutating func isParted(
        _ line: CGRect, letters: Int, isSaid: Bool, from next: Piece
    ) -> Bool {
        guard letters > 0 else { return false }
        guard line.height > 0, next.frame.height > 0 else {
            guard isSaid, isUnderUnseen(line, next) else { return false }
            if parted <= broken { unsure = true }
            return parted > broken
        }
        // What one line takes is known only of a run that is one line long. Of
        // a longer one it is worked out from how many letters fill its box.
        let filled = Double(line.width * line.height) / (Double(letters) * 0.42)
        let pitch = min(filled.squareRoot(), line.height, next.frame.height)
        guard next.frame.minY - line.maxY > pitch * 0.85 else { return false }
        let between = CGRect(
            x: min(line.minX, next.frame.minX), y: line.maxY + 2,
            width: max(line.maxX, next.frame.maxX) - min(line.minX, next.frame.minX),
            height: next.frame.minY - line.maxY - 4)
        guard !drawn.contains(where: { $0.intersects(between) }) else { return false }
        parted += 1
        return true
    }

    /// Whether a sentence scrolled out of sight, which has no height, starts
    /// under the one before it.
    ///
    /// Two sentences with not even a space between them were parted by the end
    /// of a line, for nobody writes them so. Whether an empty one followed is
    /// taken to be as it is in the part of the page that can be seen.
    private func isUnderUnseen(_ line: CGRect, _ next: Piece) -> Bool {
        guard line.width > 1, next.frame.width > 1, let first = next.value.first,
            let before, !before.end.isWhitespace
        else { return false }
        let isBack = next.frame.minX < line.maxX - 4 || next.frame.minX - line.minX < 1.5
        return isBack && (first.isUppercase || first.isNumber || "\u{201C}\u{2018}\"".contains(first))
    }

    /// Whether words that are scrolled out of sight start a line of their own.
    ///
    /// Out of sight they have no height, and all of them are said to be at the
    /// edge of the window, so that a writer's name and what they do, set one
    /// over the other, read as one word. How far along each starts is still
    /// told. One that starts to the left of where the last ended is under it,
    /// unless the last ran over several lines and this goes on from its end.
    private static func startsBack(_ next: CGRect, after last: CGRect, letters: Int) -> Bool {
        guard next.height == 0 || last.height == 0, last.width > 1, next.width > 1 else {
            return false
        }
        let together = abs(next.minX - last.minX) < 1.5
        let onOneLine = letters < 40 && last.width > CGFloat(letters) * 4.5
        return together || (onOneLine && next.minX < last.maxX - 4)
    }

    /// Whether a letter is of a script written without spaces.
    private static func isUnspaced(_ letter: Character) -> Bool {
        guard let first = letter.unicodeScalars.first?.value else { return false }
        return (0x3001...0x30FF).contains(first) || (0x3400...0x9FFF).contains(first)
            || (0xF900...0xFAFF).contains(first) || (0x20000...0x3FFFF).contains(first)
    }

    /// Whether a line was ended on purpose: the next one starts under it, and
    /// its first word would have fitted beside it. Paragraphs wrap only when
    /// they have to.
    private func endsShort(
        _ line: CGRect, letters: Int, from start: Double, then next: Piece
    ) -> Bool {
        guard column.width > 0, letters > 0, line.height > 0, next.frame.height > 0,
            next.frame.minY >= line.maxY - line.height * 0.3,
            // Two lines of one run share a box, and where the last of them
            // ended is not known.
            line.height < next.frame.height * 1.5
        else { return false }
        let first = next.value.split(whereSeparator: \.isWhitespace).first?.count ?? 0
        // How wide a letter is depends on which it is, so a few narrow ones
        // at the end of a line are no measure of the word that comes next.
        let isOneLine = next.frame.height < line.height * 1.5
        let letter = max(
            line.width / Double(letters), line.height * 0.36,
            isOneLine ? next.frame.width / Double(max(next.value.count, 1)) : 0)
        let wanted = Double(first + 3) * letter
        // Most lines end where the box they are set in does, and there is no
        // more to ask.
        guard column.width - (line.maxX - start) > wanted else { return false }
        let isUnder = abs(next.frame.minX - start) < 2
        return room(after: line, from: start, isUnder: isUnder) > wanted
    }

    /// How much more a line could have held. `isUnder` says that the next line
    /// starts where this one does, as those of a centred verse do not.
    ///
    /// It ends at the first thing drawn to its right. The box a paragraph is
    /// set in goes on behind whatever it runs beside, a picture or a table of
    /// facts, and says nothing of it.
    private func room(after line: CGRect, from start: Double, isUnder: Bool) -> Double {
        var left = column.minX
        var right = column.maxX
        for box in [drawn, beside].joined()
        where box.minY < line.maxY - 3 && box.maxY > line.minY + 3 {
            if box.minX >= line.maxX - 4 {
                right = min(right, box.minX)
            } else if box.maxX <= start + 4 {
                left = max(left, box.maxX)
            }
        }
        // Centred lines have as much free on their left as on their right.
        // Any other is set in from both edges by as much as it is from one.
        let (before, after) = (max(start - left, 0), max(right - line.maxX, 0))
        let isCentred = !isUnder && abs(before - after) <= max(8, (before + after) * 0.1)
        return isCentred ? before + after : after - before
    }

    /// Whether a piece is part of the line it is in rather than a thing of
    /// its own under it.
    private func isInline(_ piece: Piece, after last: Piece?, before next: Piece? = nil) -> Bool {
        switch piece.role {
        case "AXStaticText": return true
        case "AXLink": return !piece.children.contains(where: holdsBlock)
        case "AXImage":
            // A picture no taller than the words beside it is one of them:
            // a flag, an icon, a formula drawn as a picture.
            guard let last, last.role == "AXStaticText", piece.frame.height > 0 else {
                return false
            }
            return piece.frame.height <= last.frame.height * 2
        case "AXGroup":
            // Code of more than one line keeps its lines.
            if piece.subrole == "AXCodeStyleGroup", Self.said(piece).contains("\n") { return false }
            if Self.styles[piece.subrole] != nil { return true }
            // Several lines of a derivation cannot be read at the height of
            // one line of words, wherever the page put them.
            if Self.isDerivation(piece) { return false }
            // A formula with nothing beside it stands on a line of its own.
            guard piece.subrole.isEmpty || piece.subrole == "AXDocumentMath", !piece.children.contains(where: holdsBlock) else {
                return false
            }
            // Words standing bare beside it have no box of their own, so they
            // and it are one paragraph, unless it is a box set under them.
            let after = next.flatMap { $0.role == "AXStaticText" ? $0 : nil }
            guard last != nil || after != nil else { return false }
            if let last, Self.goesOn(from: last.frame, to: piece.frame) { return true }
            if let after, Self.goesOn(from: piece.frame, to: after.frame) { return true }
            return piece.subrole.isEmpty && Self.isDrawnTight(piece)
        default: return false
        }
    }

    /// Whether a formula is several long lines, and not a small matrix that
    /// belongs in its sentence.
    private static func isDerivation(_ piece: Piece) -> Bool {
        func rows(_ piece: Piece) -> Int {
            piece.subrole == "AXMathTable"
                ? piece.children.count : piece.children.reduce(0) { max($0, rows($1)) }
        }
        return piece.subrole == "AXDocumentMath" && piece.frame.width > 200 && rows(piece) > 1
    }

    /// Whether one box begins on the line the other ended on.
    private static func goesOn(from last: CGRect, to next: CGRect) -> Bool {
        // A page is not measured down to where nobody has scrolled yet, and
        // what has scrolled out of a list is measured as one point high. All
        // that is known there is how far along the line each thing is.
        if last.height <= 1 || next.height <= 1 {
            return abs(next.minY - last.minY) < 1 && next.minX >= last.maxX - 2
        }
        let wraps = next.height > last.height * 1.5
        return next.minY < last.maxY - 4 && next.maxY > last.minY
            && (wraps || next.minX >= last.minX - 1)
    }

    /// Whether a box is no larger than the words in it. A paragraph is as wide
    /// as its column however short its words are, and a styled word that began
    /// a new line is as wide as the word.
    private static func isDrawnTight(_ piece: Piece) -> Bool {
        var drawn = CGRect.null
        func gather(_ piece: Piece) {
            if piece.role == "AXStaticText", piece.frame.height > 0 {
                drawn = drawn.union(piece.frame)
            }
            piece.children.forEach(gather)
        }
        gather(piece)
        return !drawn.isNull && abs(drawn.width - piece.frame.width) < 2
    }

    private func holdsBlock(_ piece: Piece) -> Bool {
        switch piece.role {
        case "AXHeading", "AXList", "AXTable", "AXWebArea": return true
        case "AXImage": return piece.frame.height > 40
        case "AXGroup" where piece.subrole == "AXFigure": return true
        default: return piece.children.contains(where: holdsBlock)
        }
    }

    // MARK: Writing

    private mutating func wrap(
        _ tag: String, _ piece: Piece, _ body: (inout PageWriter) -> Void
    ) {
        out.html += "\n<\(tag)\(names(piece))>"
        body(&self)
        out.html += "</\(tag)>"
    }

    private func names(_ piece: Piece) -> String {
        (piece.domID.isEmpty ? "" : " id=\"\(Self.escaped(piece.domID))\"")
            + (piece.domClass.isEmpty ? "" : " class=\"\(Self.escaped(piece.domClass))\"")
    }

    /// Marks taken out of what is written: the one a page leaves where it put
    /// an object among the words, and the hair of space some set before a
    /// bracket, which is a whole space in a typeface without one.
    private static let left = ["\u{FFFC}", "\u{200A}", "\u{200B}", "\u{2060}", "\u{FEFF}"]
        .map { Array($0.utf8) }

    /// Words as they are written in a page. All of a page goes through here,
    /// and nearly all of it as it is, so it is gone through as bytes and only
    /// written anew when there is something in it to change.
    static func escaped(_ text: String) -> String {
        let bytes = Array(text.utf8)
        func isMark(_ at: Int) -> Bool {
            left.contains { mark in
                at + 2 < bytes.count && bytes[at + 1] == mark[1] && bytes[at + 2] == mark[2]
                    && bytes[at] == mark[0]
            }
        }
        var out: [UInt8] = []
        var done = 0
        var at = 0
        func pass(_ instead: String, over length: Int) {
            if done == 0 { out.reserveCapacity(bytes.count + 32) }
            out.append(contentsOf: bytes[done..<at])
            out.append(contentsOf: instead.utf8)
            at += length
            done = at
        }
        while at < bytes.count {
            switch bytes[at] {
            case 0x26: pass("&amp;", over: 1)
            case 0x3C: pass("&lt;", over: 1)
            case 0x3E: pass("&gt;", over: 1)
            case 0x22: pass("&quot;", over: 1)
            case 0xE2 where isMark(at), 0xEF where isMark(at): pass("", over: 3)
            default: at += 1
            }
        }
        guard done > 0 else { return text }
        out.append(contentsOf: bytes[done...])
        return String(decoding: out, as: UTF8.self)
    }

    /// The fewest letters a run has to be a sentence somebody reads and not
    /// a label they glance at.
    static let sentence = 80

    /// Marks with no space before them, and with none after.
    private static let closing: Set<Character> = [")", "]", ",", ".", ";", ":", "\u{2019}", "\u{201D}"]
    private static let opening: Set<Character> = ["(", "[", "\u{2018}", "\u{201C}"]

    private static let landmarks = [
        "AXLandmarkNavigation": "nav", "AXLandmarkBanner": "header",
        "AXLandmarkContentInfo": "footer", "AXLandmarkComplementary": "aside",
        "AXLandmarkMain": "main", "AXDocumentArticle": "article", "AXLandmarkSearch": "nav",
    ]

    private static let besides: Set<String> = [
        "AXLandmarkNavigation", "AXLandmarkBanner", "AXLandmarkContentInfo",
        "AXLandmarkComplementary", "AXLandmarkSearch", "AXApplicationDialog",
        "AXApplicationAlertDialog", "AXApplicationAlert", "AXUserInterfaceTooltip",
    ]

    private static let styles = [
        "AXStrongStyleGroup": "strong", "AXEmphasisStyleGroup": "em",
        "AXCodeStyleGroup": "code", "AXSuperscriptStyleGroup": "sup",
        "AXSubscriptStyleGroup": "sub", "AXDeleteStyleGroup": "del",
        "AXInsertStyleGroup": "ins",
    ]

    private static let operated: Set<String> = [
        "AXButton", "AXPopUpButton", "AXTextField", "AXMenuButton", "AXCheckBox",
        "AXRadioButton", "AXSlider", "AXComboBox", "AXIncrementor", "AXSwitch",
        "AXDisclosureTriangle", "AXMenuItem", "AXTabGroup",
    ]

    private static let passedOver: Set<String> = [
        "AXColumn", "AXListMarker", "AXScrollBar", "AXToolbar", "AXMenu", "AXMenuBar",
        "AXSplitter", "AXProgressIndicator", "AXBusyIndicator",
    ]
}
