import Foundation
import PDFKit
import zlib

// Reads one PDF for a tab and ends with it. It hears over its input what the
// page that shows the file wants of it, and has nothing else: the system lets
// it open no file but those of its own frameworks and reach nobody.
//
//   o  bytes             the file
//   R  id, path, body    what a page wants, see `answer`
//   H  id, status, kind, bytes   what it gets

struct Outline: Encodable { let name: String, depth: Int, page: Int }
struct Head: Encodable { let locked: Bool, title: String, pages: [[Double]], outline: [Outline] }
struct Words: Encodable { let at: [Double], text: String, face: String }
struct Link: Encodable { let at: [Double], to: String }
struct Sheet: Encodable { let words: [Words], links: [Link], turned: Int }

let box = PDFDisplayBox.cropBox
var document: PDFDocument?

/// Its size as it is looked at, in points.
func size(_ p: PDFPage) -> CGSize {
    let b = p.bounds(for: box).size
    let size = p.rotation % 180 == 0 ? b : CGSize(width: b.height, height: b.width)
    // One that says it is nothing, or as large as a house, is a sheet of paper.
    let isUsual = (1...20000).contains(size.width) && (1...20000).contains(size.height)
    return isUsual ? size : CGSize(width: 612, height: 792)
}
func isEmpty(_ r: CGRect) -> Bool { !r.width.isFinite || !r.height.isFinite || r.width <= 0 || r.height <= 0 }
/// Left, top, width and height of something on a page as it is looked at.
func place(_ r: CGRect, _ p: PDFPage) -> [Double] {
    let r = r.applying(p.transform(for: box))
    let all: [Double] = [r.minX, size(p).height - r.maxY, r.width, r.height]
    return all.map { ($0 * 100).rounded() / 100 }
}

func head() -> Head {
    guard let d = document, !d.isLocked else { return Head(locked: true, title: "", pages: [], outline: []) }
    var all: [Outline] = []
    func walk(_ o: PDFOutline, _ depth: Int) {
        for i in 0..<o.numberOfChildren where all.count < 2000 && depth < 8 {
            guard let c = o.child(at: i) else { continue }
            if let page = (c.destination ?? (c.action as? PDFActionGoTo)?.destination)?.page {
                all.append(Outline(name: c.label ?? "", depth: depth, page: d.index(for: page) + 1))
            }
            walk(c, depth + 1)
        }
    }
    if let root = d.outlineRoot { walk(root, 0) }
    let title = d.documentAttributes?[PDFDocumentAttribute.titleAttribute] as? String ?? ""
    let pages = (0..<d.pageCount).map { i -> [Double] in
        let s = d.page(at: i).map(size) ?? CGSize(width: 612, height: 792)
        return [s.width, s.height]
    }
    return Head(locked: false, title: title, pages: pages, outline: all)
}

/// The words of a page, a piece of a line at a time: what is far from the word
/// before it, in the next column say, is a piece of its own.
func sheet(_ p: PDFPage) -> Sheet {
    var words: [Words] = []
    let all = (p.string ?? "") as NSString
    let blank = CharacterSet.whitespacesAndNewlines
    func isBlank(_ at: Int) -> Bool { UnicodeScalar(all.character(at: at)).map(blank.contains) ?? false }
    /// Where some of the letters are. The system has another way to ask for one
    /// of them, which loses count at the end of each line.
    func bounds(_ from: Int, _ to: Int) -> CGRect {
        p.selection(for: NSRange(location: from, length: to - from))?.bounds(for: p) ?? .null
    }
    for line in p.selection(for: p.bounds(for: box))?.selectionsByLine() ?? [] where words.count < 5000 {
        var name = ""
        for i in 0..<line.numberOfTextRanges(on: p) {
            let range = line.range(at: i, on: p)
            guard range.location != NSNotFound, NSMaxRange(range) <= all.length, range.length > 0 else { continue }
            if name.isEmpty, let one = p.selection(for: NSRange(location: range.location, length: 1))?.attributedString, one.length > 0 {
                name = (one.attribute(.font, at: 0, effectiveRange: nil) as? NSFont)?.fontName.lowercased() ?? "?"
            }
            let isWide = ["mono", "courier", "typewriter", "cmtt", "consol", "menlo"].contains { name.contains($0) }
            let isPlain = ["helvetica", "arial", "sans", "gothic", "verdana", "calibri", "cmss"].contains { name.contains($0) }
            func add(_ from: Int, _ to: Int) {
                guard from < to else { return }
                let r = bounds(from, to)
                if r.isNull || isEmpty(r) { return }
                let text = all.substring(with: NSRange(location: from, length: to - from))
                words.append(Words(at: place(r, p), text: text, face: isWide ? "monospace" : isPlain ? "sans-serif" : "serif"))
            }
            var from = range.location, end = NSMaxRange(range)
            while from < end, isBlank(from) { from += 1 }
            while end > from, isBlank(end - 1) { end -= 1 }
            var at = from
            while at < end {
                guard isBlank(at) else { at += 1; continue }
                var next = at
                while next < end, isBlank(next) { next += 1 }
                let (a, b) = (bounds(at - 1, at), bounds(next, next + 1))
                if !a.isNull, !b.isNull, p.rotation == 0, max(b.minX - a.maxX, a.minX - b.maxX) > max(a.height, b.height) * 1.2 {
                    add(from, at)
                    from = next
                }
                at = next
            }
            add(from, end)
        }
    }
    let links = p.annotations.prefix(5000).compactMap { a -> Link? in
        guard a.type == "Link" else { return nil }
        if let url = a.url ?? (a.action as? PDFActionURL)?.url { return Link(at: place(a.bounds, p), to: url.absoluteString) }
        guard let page = (a.destination ?? (a.action as? PDFActionGoTo)?.destination)?.page, let d = document else { return nil }
        return Link(at: place(a.bounds, p), to: "#page=\(d.index(for: page) + 1)")
    }
    return Sheet(words: words, links: links, turned: p.rotation)
}

/// Draws a page so many dots wide, and gives its rows of red, green and blue.
func drawn(_ p: PDFPage, _ wide: Int) -> (w: Int, h: Int, rows: [UInt8])? {
    let s = size(p)
    var w = Double(min(max(wide, 16), 6000)), h = (w * s.height / s.width).rounded()
    // A strip of paper that is very long.
    if w * h > 40e6 {
        let less = (40e6 / (w * h)).squareRoot()
        (w, h) = (max((w * less).rounded(.down), 1), max((h * less).rounded(.down), 1))
    }
    let (wide, high) = (Int(w), Int(max(h, 1)))
    guard let c = CGContext(
        data: nil, width: wide, height: high, bitsPerComponent: 8, bytesPerRow: wide * 4, space: CGColorSpace(name: CGColorSpace.sRGB)!,
        bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue), let data = c.data else { return nil }
    c.setFillColor(CGColor(gray: 1, alpha: 1))
    c.fill(CGRect(x: 0, y: 0, width: wide, height: high))
    c.interpolationQuality = .high
    c.scaleBy(x: Double(wide) / s.width, y: Double(high) / s.height)
    p.draw(with: box, to: c)
    let from = data.assumingMemoryBound(to: UInt8.self)
    let rows = [UInt8](unsafeUninitializedCapacity: wide * high * 3) { out, count in
        for i in 0..<wide * high { (out[i * 3], out[i * 3 + 1], out[i * 3 + 2]) = (from[i * 4], from[i * 4 + 1], from[i * 4 + 2]) }
        count = wide * high * 3
    }
    return (wide, high, rows)
}
/// A PNG that is quick to make. The system's own is a few times smaller and
/// takes ten times as long, and this one only goes from one process to another.
func png(_ w: Int, _ h: Int, _ rows: [UInt8]) -> Data {
    let line = w * 3
    let plain = [UInt8](unsafeUninitializedCapacity: (line + 1) * h) { out, count in
        rows.withUnsafeBufferPointer { from in
            for y in 0..<h {
                out[y * (line + 1)] = 0
                (out.baseAddress! + y * (line + 1) + 1).update(from: from.baseAddress! + y * line, count: line)
            }
        }
        count = (line + 1) * h
    }
    var long = compressBound(uLong(plain.count))
    var packed = [UInt8](repeating: 0, count: Int(long))
    compress2(&packed, &long, plain, uLong(plain.count), 1)
    func four(_ n: Int) -> [UInt8] { withUnsafeBytes(of: UInt32(truncatingIfNeeded: n).bigEndian) { Array($0) } }
    func piece(_ kind: String, _ body: ArraySlice<UInt8>) -> Data {
        let all = Array(kind.utf8) + body
        return Data(four(body.count) + all + four(Int(crc32(0, all, uInt(all.count)))))
    }
    var out = Data([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A])
    out += piece("IHDR", (four(w) + four(h) + [8, 2, 0, 0, 0])[...])
    out += piece("IDAT", packed[..<Int(long)])
    out += piece("IEND", [])
    return out
}

func json(_ v: some Encodable) -> (Int, String, Data) { (200, "application/json", (try? JSONEncoder().encode(v)) ?? Data()) }
/// `open` for what kind of file it is, `unlock` with its password, `words/3`
/// for the words and links of a page, `page/3/1600` for a picture of it so many
/// dots wide, and `dots/3/1600` for one that needs no decoder.
func answer(_ path: String, _ body: Data) -> (Int, String, Data) {
    let parts = path.split(separator: "/").map(String.init)
    guard let d = document else { return (415, "text/plain", Data()) }
    switch parts.first {
    case "open": return json(head())
    case "unlock":
        guard d.unlock(withPassword: String(decoding: body, as: UTF8.self)) else { return (403, "text/plain", Data()) }
        return json(head())
    default: break
    }
    guard parts.count > 1, let n = Int(parts[1]), !d.isLocked, n >= 1, n <= d.pageCount, let p = d.page(at: n - 1) else {
        return (404, "text/plain", Data())
    }
    if parts[0] == "words" { return json(sheet(p)) }
    guard parts.count > 2, let wide = Int(parts[2]), let (w, h, rows) = drawn(p, wide) else { return (404, "text/plain", Data()) }
    return parts[0] == "dots" ? (200, "\(w) \(h)", Data(rows)) : (200, "image/png", png(w, h, rows))
}

let input = FileHandle.standardInput, output = FileHandle.standardOutput
func read(_ count: Int) -> Data? {
    guard let d = try? input.read(upToCount: count), d.count == count else { return nil }
    return d
}
while let size = read(4) {
    guard let body = read(size.reduce(0) { $0 << 8 | Int($1) }), let m = Msg(body: body) else { break }
    autoreleasepool {
        if m.kind == "o" {
            document = m.fields.first.flatMap(PDFDocument.init(data:))
            // What a file wants to have done by a program is not done.
        } else if m.kind == "R" {
            let (status, kind, body) = answer(m.text(1), m.fields.count > 2 ? m.fields[2] : Data())
            var out = Msg("H", 0, [m.text(0), "\(status)", kind])
            out.fields.append(body)
            try? output.write(contentsOf: out.bytes)
        }
    }
}
