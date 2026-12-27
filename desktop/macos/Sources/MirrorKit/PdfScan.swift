import CoreGraphics
import Foundation

/// What a page of a PDF is told to draw, other than the words themselves.
///
/// The system reads a PDF's text and forgets which fonts it was in, so a
/// heading and a sentence of the same size look the same, and a formula looks
/// like a spelling mistake. It says nothing of drawings at all. Both are in
/// the instructions the page is drawn from, and following those far enough to
/// know where each thing goes is much less than following them all.
struct PdfScan {
    /// Where a run of text starts, and the font it is set in.
    struct Show {
        var at: CGPoint
        var font: String
        /// How many runs were drawn before it.
        var order = 0
    }

    var shows: [Show] = []
    /// Photographs, and drawings kept as one thing.
    var pictures: [CGRect] = []
    /// Lines and shapes drawn on the page itself.
    var strokes: [CGRect] = []

    /// Reads a page. Everything is in the page's own space, from its bottom
    /// left.
    static func read(_ page: CGPDFPage) -> PdfScan {
        let walk = Walk()
        walk.run(CGPDFContentStreamCreateWithPage(page), depth: 0)
        return walk.out
    }

    /// Follows the instructions, holding what they have set.
    private final class Walk {
        var out = PdfScan()
        private var place = CGAffineTransform.identity
        private var saved: [CGAffineTransform] = []
        private var line = CGAffineTransform.identity
        private var leading: CGFloat = 0
        private var font = ""
        private var path = CGRect.null
        private var depth = 0
        private var stream: CGPDFContentStreamRef?
        /// A page can be told to draw a million things. Past this it is a map,
        /// and the drawing is one picture however many lines are in it.
        private var left = 60_000

        func run(_ content: CGPDFContentStreamRef, depth: Int) {
            let outer = (stream, self.depth)
            stream = content
            self.depth = depth
            defer {
                (stream, self.depth) = outer
                CGPDFContentStreamRelease(content)
            }
            guard let table = CGPDFOperatorTableCreate() else { return }
            defer { CGPDFOperatorTableRelease(table) }
            for (name, act) in Self.acts { CGPDFOperatorTableSetCallback(table, name, act) }
            let scanner = CGPDFScannerCreate(
                content, table, Unmanaged.passUnretained(self).toOpaque())
            CGPDFScannerScan(scanner)
            CGPDFScannerRelease(scanner)
        }

        private static func walk(_ info: UnsafeMutableRawPointer?) -> Walk {
            Unmanaged<Walk>.fromOpaque(info!).takeUnretainedValue()
        }

        private static func numbers(_ scanner: CGPDFScannerRef, _ count: Int) -> [CGFloat]? {
            var found = [CGFloat](repeating: 0, count: count)
            for index in (0..<count).reversed() {
                guard CGPDFScannerPopNumber(scanner, &found[index]) else { return nil }
            }
            return found
        }

        private static func matrix(_ scanner: CGPDFScannerRef) -> CGAffineTransform? {
            numbers(scanner, 6).map {
                CGAffineTransform(a: $0[0], b: $0[1], c: $0[2], d: $0[3], tx: $0[4], ty: $0[5])
            }
        }

        private func add(_ point: CGPoint) {
            path = path.union(CGRect(origin: point.applying(place), size: .zero))
        }

        private func show() {
            guard left > 0 else { return }
            left -= 1
            let at = CGPoint.zero.applying(line).applying(place)
            out.shows.append(Show(at: at, font: font, order: out.shows.count))
        }

        private func paint() {
            if !path.isNull, left > 0 {
                left -= 1
                out.strokes.append(path)
            }
            path = .null
        }

        private func next(_ x: CGFloat, _ y: CGFloat) {
            line = CGAffineTransform(translationX: x, y: y).concatenating(line)
        }

        private func setFont(_ name: String) {
            guard let stream,
                let object = CGPDFContentStreamGetResource(stream, "Font", name)
            else { return }
            var dictionary: CGPDFDictionaryRef?
            var base: UnsafePointer<CChar>?
            guard CGPDFObjectGetValue(object, .dictionary, &dictionary), let dictionary,
                CGPDFDictionaryGetName(dictionary, "BaseFont", &base), let base
            else {
                font = ""
                return
            }
            // Six letters and a plus mark a font only partly in the file.
            let whole = String(cString: base)
            font = whole.split(separator: "+").last.map(String.init) ?? whole
        }

        private func draw(_ name: String) {
            guard let stream,
                let object = CGPDFContentStreamGetResource(stream, "XObject", name)
            else { return }
            var found: CGPDFStreamRef?
            guard CGPDFObjectGetValue(object, .stream, &found), let found,
                let dictionary = CGPDFStreamGetDictionary(found)
            else { return }
            var kind: UnsafePointer<CChar>?
            CGPDFDictionaryGetName(dictionary, "Subtype", &kind)
            if kind.map({ String(cString: $0) }) == "Image" {
                out.pictures.append(CGRect(x: 0, y: 0, width: 1, height: 1).applying(place))
                return
            }
            let outer = (place, line, font, saved)
            defer { (place, line, font, saved) = outer }
            var array: CGPDFArrayRef?
            if CGPDFDictionaryGetArray(dictionary, "Matrix", &array), let array {
                var six = [CGFloat](repeating: 0, count: 6)
                for index in 0..<6 { CGPDFArrayGetNumber(array, index, &six[index]) }
                place = CGAffineTransform(
                    a: six[0], b: six[1], c: six[2], d: six[3], tx: six[4], ty: six[5]
                ).concatenating(place)
            }
            var box = CGRect.null
            if CGPDFDictionaryGetArray(dictionary, "BBox", &array), let array {
                var four = [CGFloat](repeating: 0, count: 4)
                for index in 0..<4 { CGPDFArrayGetNumber(array, index, &four[index]) }
                box = CGRect(x: four[0], y: four[1], width: four[2] - four[0],
                    height: four[3] - four[1]).standardized.applying(place)
            }
            guard depth < 6 else { return }
            let before = (out.strokes.count, out.pictures.count)
            var resources: CGPDFDictionaryRef?
            CGPDFDictionaryGetDictionary(dictionary, "Resources", &resources)
            // A drawing with no list of its own uses the page's.
            if let resources {
                run(CGPDFContentStreamCreateWithStream(found, resources, stream), depth: depth + 1)
            }
            // What was drawn as one thing is one picture. A whole page wrapped
            // in one, as some printers do, is still a page.
            let drew = out.strokes.count - before.0 + out.pictures.count - before.1
            if drew > 0, !box.isNull, box.height < 640 || box.width < 480 {
                out.strokes.removeSubrange(before.0...)
                out.pictures.removeSubrange(before.1...)
                out.pictures.append(box)
            }
        }

        private typealias Act = CGPDFOperatorCallback

        private static let acts: [(String, Act)] =
            [
                ("q", { _, info in let w = walk(info); w.saved.append(w.place) }),
                ("Q", { _, info in let w = walk(info); w.place = w.saved.popLast() ?? w.place }),
                ("cm", { s, info in
                    let w = walk(info)
                    if let by = matrix(s) { w.place = by.concatenating(w.place) }
                }),
                ("BT", { _, info in walk(info).line = .identity }),
                ("Tf", { s, info in
                    var size: CGFloat = 0
                    var name: UnsafePointer<CChar>?
                    CGPDFScannerPopNumber(s, &size)
                    if CGPDFScannerPopName(s, &name), let name {
                        walk(info).setFont(String(cString: name))
                    }
                }),
                ("TL", { s, info in if let by = numbers(s, 1) { walk(info).leading = by[0] } }),
                ("Td", { s, info in if let by = numbers(s, 2) { walk(info).next(by[0], by[1]) } }),
                ("TD", { s, info in
                    if let by = numbers(s, 2) {
                        walk(info).leading = -by[1]
                        walk(info).next(by[0], by[1])
                    }
                }),
                ("Tm", { s, info in if let to = matrix(s) { walk(info).line = to } }),
                ("T*", { _, info in let w = walk(info); w.next(0, -w.leading) }),
                ("Tj", { _, info in walk(info).show() }),
                ("TJ", { _, info in walk(info).show() }),
                ("'", { _, info in let w = walk(info); w.next(0, -w.leading); w.show() }),
                ("\"", { _, info in let w = walk(info); w.next(0, -w.leading); w.show() }),
                ("m", { s, info in
                    if let to = numbers(s, 2) { walk(info).add(CGPoint(x: to[0], y: to[1])) }
                }),
                ("l", { s, info in
                    if let to = numbers(s, 2) { walk(info).add(CGPoint(x: to[0], y: to[1])) }
                }),
                ("c", { s, info in
                    if let to = numbers(s, 6) { walk(info).add(CGPoint(x: to[4], y: to[5])) }
                }),
                ("v", { s, info in
                    if let to = numbers(s, 4) { walk(info).add(CGPoint(x: to[2], y: to[3])) }
                }),
                ("y", { s, info in
                    if let to = numbers(s, 4) { walk(info).add(CGPoint(x: to[2], y: to[3])) }
                }),
                ("re", { s, info in
                    if let box = numbers(s, 4) {
                        walk(info).add(CGPoint(x: box[0], y: box[1]))
                        walk(info).add(CGPoint(x: box[0] + box[2], y: box[1] + box[3]))
                    }
                }),
                ("n", { _, info in walk(info).path = .null }),
                ("Do", { s, info in
                    var name: UnsafePointer<CChar>?
                    if CGPDFScannerPopName(s, &name), let name {
                        walk(info).draw(String(cString: name))
                    }
                }),
                ("EI", { _, info in
                    let w = walk(info)
                    w.out.pictures.append(
                        CGRect(x: 0, y: 0, width: 1, height: 1).applying(w.place))
                }),
            ]
            + ["S", "s", "f", "F", "f*", "B", "B*", "b", "b*"].map { name in
                (name, { _, info in walk(info).paint() })
            }
    }
}
