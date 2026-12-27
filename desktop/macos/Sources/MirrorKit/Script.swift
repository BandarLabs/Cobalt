import CoreGraphics
import Foundation

/// Reads what the page model wrote.
///
/// The model is shown a picture of a page and writes the page out: headings
/// and paragraphs in Markdown, formulas in TeX, tables in HTML, and where on
/// the page each figure is. This makes the same blocks of it that the file's
/// own words are made into, and from there on nobody can tell which was which.
enum Script {
    static func blocks(_ text: String, page: Int, sheet: PdfSheet, furniture: Set<String> = [])
        -> [PdfBlock]
    {
        var out: [PdfBlock] = []
        for part in parts(text) {
            switch part {
            case .table(let html):
                let (table, letters) = table(html)
                if letters > 0 { out.append(.table(table, letters: letters)) }
            case .formula(let tex):
                if !tex.isEmpty { out.append(.formula(tex)) }
            case .listing(let code):
                if !code.isEmpty { out.append(.listing(code)) }
            case .words(let words):
                add(words, page: page, sheet: sheet, to: &out)
            }
        }
        return tidied(out, sheet: sheet, furniture: furniture)
    }

    // MARK: Parts

    private enum Part { case table(String), formula(String), listing(String), words(String) }

    private static func parts(_ text: String) -> [Part] {
        var out: [Part] = []
        var rest = text[...]
        let opens = [("<table", "</table>"), ("$$", "$$"), ("\\[", "\\]"), ("```", "```")]
        while !rest.isEmpty {
            let next = opens.compactMap { open, close in
                rest.range(of: open).map { (at: $0, open: open, close: close) }
            }.min { $0.at.lowerBound < $1.at.lowerBound }
            guard let next,
                let end = rest[next.at.upperBound...].range(of: next.close)
            else {
                out += words(rest)
                break
            }
            out += words(rest[..<next.at.lowerBound])
            let inside = rest[next.at.upperBound..<end.lowerBound]
            switch next.open {
            case "<table": out.append(.table(String(rest[next.at.lowerBound..<end.upperBound])))
            case "```":
                // What follows the marks on their own line is a language.
                let code = inside.split(separator: "\n", omittingEmptySubsequences: false).dropFirst()
                out.append(.listing(code.joined(separator: "\n").trimmingCharacters(in: .newlines)))
            default:
                out.append(.formula(mended(inside.trimmingCharacters(in: .whitespacesAndNewlines))))
            }
            rest = rest[end.upperBound...]
        }
        return out
    }

    private static func words(_ text: Substring) -> [Part] {
        text.replacing("\r", with: "").split(separator: #/\n\s*\n/#).compactMap {
            let words = $0.trimmingCharacters(in: .whitespacesAndNewlines)
            return words.isEmpty ? nil : .words(words)
        }
    }

    // MARK: Blocks

    private static func add(
        _ words: String, page: Int, sheet: PdfSheet, to out: inout [PdfBlock]
    ) {
        if let box = words.firstMatch(of: #/bbox_(\d+)_(\d+)_(\d+)_(\d+)/#) {
            let edges = [box.1, box.2, box.3, box.4].map { (Double($0) ?? 0) / 1000 }
            let area = CGRect(
                x: edges[0] * sheet.size.width, y: edges[1] * sheet.size.height,
                width: (edges[2] - edges[0]) * sheet.size.width,
                height: (edges[3] - edges[1]) * sheet.size.height)
            // A crest, a rule and a bullet are pictures to it too.
            if edges[2] - edges[0] > 0.08, edges[3] - edges[1] > 0.03 {
                out.append(.picture(page: page, area: area, formula: false))
            }
            return
        }
        if words.hasPrefix("<") && !words.contains(#/<(sup|sub|br|b|i|u|em|strong)\b/#) { return }
        // The number a formula goes by is written after it, on the same line.
        if words.wholeMatch(of: #/\(\s*[\w.\-]{1,6}\s*\)/#) != nil, case .formula(let tex) = out.last {
            out[out.count - 1] = .formula(tex + " \\qquad " + words)
            return
        }
        if let heading = words.firstMatch(of: #/^(#{1,6})\s+(.*)$/#.dotMatchesNewlines()) {
            let level = min(heading.1.count, 4)
            out.append(.heading(level, runs(String(heading.2).replacingOccurrences(of: "\n", with: " "))))
            return
        }
        var lines: [String] = []
        func close() {
            guard !lines.isEmpty else { return }
            let joined = lines.joined(separator: " ")
            lines = []
            let runs = runs(joined)
            let said = runs.map(\.text).joined()
            if said.firstMatch(of: #/^(Figure|Fig\.|Table|Algorithm|Abb\.|Tabelle)\s*\w{1,5}\s*[:.]/#) != nil {
                out.append(.caption(runs))
            } else if let first = runs.first, first.raised > 0,
                first.text.wholeMatch(of: #/[\d*†‡§]{1,3}\s*/#) != nil
            {
                out.append(.note(runs))
            } else {
                out.append(.paragraph(runs))
            }
        }
        for line in words.split(separator: "\n").map({ $0.trimmingCharacters(in: .whitespaces) }) {
            if let item = line.firstMatch(of: #/^[-*•]\s+(.+)$/#) {
                close()
                out.append(.item(runs(String(item.1))))
            } else if line.firstMatch(of: #/^\d{1,3}[.)]\s/#) != nil {
                close()
                lines = [line]
            } else {
                lines.append(line)
            }
        }
        close()
    }

    /// Takes out what belongs to the page and not to what it says: its number,
    /// the line along its head, and the labels inside a figure, which are in
    /// the picture of the figure.
    private static func tidied(
        _ blocks: [PdfBlock], sheet: PdfSheet, furniture: Set<String>
    ) -> [PdfBlock] {
        var out = blocks
        func said(_ block: PdfBlock) -> String? {
            switch block {
            case .heading(_, let runs), .paragraph(let runs), .caption(let runs), .note(let runs):
                return runs.map(\.text).joined().trimmingCharacters(in: .whitespaces)
            default: return nil
            }
        }
        for index in out.indices.reversed() where index < 3 || index >= out.count - 3 {
            guard let said = said(out[index]) else { continue }
            let plain = said.filter { !$0.isNumber }.trimmingCharacters(in: .whitespacesAndNewlines)
                .lowercased()
            if plain.isEmpty || plain == "-" || furniture.contains(plain) { out.remove(at: index) }
        }
        let size = sheet.size
        for index in out.indices {
            guard case .picture(let page, var area, let formula) = out[index] else { continue }
            let near = area.insetBy(dx: -size.width * 0.03, dy: -size.height * 0.05)
            for other in out.indices where other != index {
                guard case .paragraph = out[other], let words = said(out[other]), words.count < 80,
                    let line = sheet.lines.first(where: {
                        near.contains(CGPoint(x: $0.frame.midX, y: $0.frame.midY))
                            && holds($0.text, words)
                    })
                else { continue }
                area = area.union(line.frame)
                out[other] = .paragraph([])
            }
            out[index] = .picture(page: page, area: area, formula: formula)
        }
        return out.filter { $0 != .paragraph([]) }
    }

    /// Whether some words are in a line, or are all of it when they are few.
    private static func holds(_ line: String, _ words: String) -> Bool {
        func plain(_ text: String) -> String { text.lowercased().filter { $0.isLetter || $0.isNumber } }
        let (line, words) = (plain(line), plain(words))
        return words.count > 7 ? line.contains(words) : line == words
    }

    // MARK: Runs

    /// One paragraph's words, with their styles and the formulas among them.
    static func runs(_ text: String) -> [PdfLine.Run] {
        var out: [PdfLine.Run] = []
        var style = PdfLine.Run(text: "")
        func add(_ letter: Character) {
            if letter == " ", out.last?.text.last == " " || out.isEmpty && style.text.isEmpty {
                if style.text.isEmpty { return }
            }
            if letter == " ", style.text.last == " " { return }
            style.text.append(letter)
        }
        func turn(_ change: (inout PdfLine.Run) -> Void) {
            if !style.text.isEmpty { out.append(style) }
            style.text = ""
            change(&style)
        }
        let letters = Array(text)
        var at = 0
        func matches(_ mark: String) -> Bool {
            let mark = Array(mark)
            return at + mark.count <= letters.count
                && zip(mark, letters[at...]).allSatisfy { $0 == $1 }
        }
        func end(_ mark: Character, from: Int) -> Int? {
            var index = from
            while index < letters.count {
                if letters[index] == "\\" { index += 2; continue }
                if letters[index] == mark { return index }
                index += 1
            }
            return nil
        }
        let tags: [(String, (inout PdfLine.Run) -> Void)] = [
            ("<sup>", { $0.raised = 1 }), ("</sup>", { $0.raised = 0 }),
            ("<sub>", { $0.raised = -1 }), ("</sub>", { $0.raised = 0 }),
            ("<b>", { $0.bold = true }), ("</b>", { $0.bold = false }),
            ("<i>", { $0.italic = true }), ("</i>", { $0.italic = false }),
            ("**", { $0.bold.toggle() }),
        ]
        while at < letters.count {
            let letter = letters[at]
            if letter == "\\", at + 1 < letters.count, "$*_#`[]\\&%~".contains(letters[at + 1]) {
                add(letters[at + 1])
                at += 2
            } else if letter == "$", let close = end("$", from: at + 1), close > at + 1,
                isFormula(String(letters[(at + 1)..<close]))
            {
                let tex = String(letters[(at + 1)..<close]).trimmingCharacters(in: .whitespaces)
                turn { _ in }
                out.append(formula(tex))
                at = close + 1
            } else if let tag = tags.first(where: { matches($0.0) }) {
                turn(tag.1)
                at += tag.0.count
            } else if letter == "*", at + 1 < letters.count,
                style.italic || !letters[at + 1].isWhitespace
            {
                turn { $0.italic.toggle() }
                at += 1
            } else if letter == "`" {
                at += 1
            } else if letter == "<", let close = end(">", from: at), close - at < 40,
                at + 1 < letters.count, letters[at + 1].isLetter || letters[at + 1] == "/"
            {
                add(" ")
                at = close + 1
            } else if letter == "&", let close = end(";", from: at), close - at < 8,
                let mark = entities[String(letters[(at + 1)..<close])]
            {
                add(mark)
                at = close + 1
            } else {
                add(letter.isWhitespace ? " " : letter)
                at += 1
            }
        }
        turn { _ in }
        return out
    }

    private static let entities: [String: Character] = [
        "amp": "&", "lt": "<", "gt": ">", "quot": "\"", "nbsp": " ", "apos": "'",
    ]

    /// Whether what stands between two dollar signs is a formula and not the
    /// words between two prices.
    private static func isFormula(_ text: String) -> Bool {
        guard let first = text.first, !text.contains("\n\n") else { return false }
        if first.isNumber, !text.contains("\\"), text.contains(#/[a-z]{4,}/#) { return false }
        return text.count < 600
    }

    private static func formula(_ tex: String) -> PdfLine.Run {
        // The mark of a note, and the box some files draw round a reference,
        // are set as formulas and are not any.
        if let mark = tex.wholeMatch(of: #/(?:\{\})?\^\{?([\d,*†‡§]{1,5})\}?/#) {
            return PdfLine.Run(text: String(mark.1), raised: 1)
        }
        if let boxed = tex.wholeMatch(of: #/\\boxed\{([^{}\\]*)\}/#) {
            return PdfLine.Run(text: String(boxed.1))
        }
        return PdfLine.Run(text: spoken(tex), tex: mended(tex))
    }

    /// Words set upright in a formula lose the spaces round them, and a
    /// condition runs into what it is about.
    private static func mended(_ tex: String) -> String {
        tex.replacing(
            #/\\mathrm\s*\{\s*(where|if|otherwise|and|or|for|with|when|such that|subject to|s\.t\.)\s*\}/#
        ) { "\\text{ \($0.1) }" }
    }

    /// A formula in a line of letters, for finding it and for a reader that
    /// cannot set it.
    static func spoken(_ tex: String) -> String {
        var text = tex
        for _ in 0..<4 {
            text = text.replacing(#/\\[dt]?frac\s*\{([^{}]*)\}\s*\{([^{}]*)\}/#) { "\($0.1)/\($0.2)" }
            text = text.replacing(#/\\sqrt\s*\{([^{}]*)\}/#) { "√\($0.1)" }
            text = text.replacing(
                #/\\(?:mathrm|mathbf|mathcal|mathbb|mathit|text|textbf|operatorname|boldsymbol|widehat|hat|bar|tilde|vec|overline)\s*\{([^{}]*)\}/#
            ) { "\($0.1)" }
        }
        text = text.replacing(#/\\([A-Za-z]+)/#) { symbols[String($0.1)] ?? "" }
        text = text.replacing(#/\\[,;:! ]/#) { _ in " " }
        return text.filter { !"{}\\".contains($0) }.split(separator: " ").joined(separator: " ")
    }

    private static let symbols: [String: String] = [
        "alpha": "α", "beta": "β", "gamma": "γ", "delta": "δ", "epsilon": "ε", "varepsilon": "ε",
        "zeta": "ζ", "eta": "η", "theta": "θ", "iota": "ι", "kappa": "κ", "lambda": "λ", "mu": "μ",
        "nu": "ν", "xi": "ξ", "pi": "π", "rho": "ρ", "sigma": "σ", "tau": "τ", "phi": "φ",
        "varphi": "φ", "chi": "χ", "psi": "ψ", "omega": "ω", "Gamma": "Γ", "Delta": "Δ",
        "Theta": "Θ", "Lambda": "Λ", "Sigma": "Σ", "Phi": "Φ", "Psi": "Ψ", "Omega": "Ω",
        "times": "×", "cdot": "·", "leq": "≤", "le": "≤", "geq": "≥", "ge": "≥", "neq": "≠",
        "approx": "≈", "sim": "~", "infty": "∞", "sum": "∑", "prod": "∏", "int": "∫", "in": "∈",
        "partial": "∂", "nabla": "∇", "pm": "±", "to": "→", "rightarrow": "→", "leftarrow": "←",
        "odot": "⊙", "oplus": "⊕", "ldots": "…", "cdots": "…", "dots": "…", "log": "log ",
        "exp": "exp ", "max": "max ", "min": "min ", "softmax": "softmax", "mid": "|", "circ": "°",
        "quad": " ", "qquad": " ", "forall": "∀", "exists": "∃", "subset": "⊂", "cup": "∪",
        "cap": "∩", "ll": "≪", "gg": "≫", "equiv": "≡", "propto": "∝", "ell": "ℓ", "prime": "′",
    ]

    // MARK: Tables

    /// A table with nothing left in it but rows and cells, and how many
    /// letters it holds.
    private static func table(_ html: String) -> (String, Int) {
        var out = ""
        var letters = 0
        var rest = html[...]
        while let tag = rest.firstMatch(of: #/<(\/?)(\w+)([^>]*)>/#) {
            let runs = runs(String(rest[..<tag.range.lowerBound]))
            out += PdfReader.html(runs)
            letters += runs.reduce(0) { $0 + $1.text.count }
            let name = tag.2.lowercased()
            switch name {
            case "table", "tr", "thead", "tbody": out += "<\(tag.1)\(name)>"
            case "td", "th":
                let spans = tag.3.matches(of: #/(rowspan|colspan)\s*=\s*"?(\d{1,2})"?/#)
                    .map { " \($0.1)=\"\($0.2)\"" }.joined()
                out += "<\(tag.1)\(name)\(tag.1.isEmpty ? spans : "")>"
            case "br": out += "<br>"
            default: break
            }
            rest = rest[tag.range.upperBound...]
        }
        return (out, letters)
    }

    // MARK: Checking

    /// Whether a page written by the model is the page that was there.
    ///
    /// A model asked for words has been known to write some of its own. The
    /// file's words, or the ones the system read, say which were on the page:
    /// nearly all of the model's have to be among them, and most of them
    /// among the model's. Labels inside figures are what it leaves out.
    static func agrees(_ blocks: [PdfBlock], with sheet: PdfSheet, least: Double) -> Bool {
        var there: [String: Int] = [:]
        for word in counted(sheet.lines.map(\.text).joined(separator: "\n")) {
            there[word, default: 0] += 1
        }
        let known = there.values.reduce(0, +)
        var wrote = ""
        for block in blocks {
            switch block {
            case .heading(_, let runs), .paragraph(let runs), .caption(let runs), .note(let runs),
                .item(let runs):
                wrote += runs.filter { $0.tex.isEmpty }.map(\.text).joined() + "\n"
            case .table(let html, _): wrote += html.replacing(#/<[^>]*>/#) { _ in " " } + "\n"
            case .listing(let code): wrote += code + "\n"
            default: break
            }
        }
        let written = counted(wrote)
        guard known > 8, !written.isEmpty else { return false }
        var found = 0
        for word in written where there[word, default: 0] > 0 {
            there[word]! -= 1
            found += 1
        }
        return Double(found) >= least * Double(written.count) && found * 2 >= known
    }

    /// Words long enough to be told apart, and single characters where words
    /// are not spaced.
    private static func counted(_ text: String) -> [String] {
        text.replacing(#/-\s*\n\s*/#) { _ in "" }.lowercased()
            .split { !$0.isLetter && !$0.isNumber }.flatMap { word -> [String] in
                if word.unicodeScalars.contains(where: { $0.value > 0x2E80 }) {
                    return word.map(String.init)
                }
                return word.count > 2 ? [String(word)] : []
            }
    }
}
