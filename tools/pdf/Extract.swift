// Local extraction for kobo convert. The helper receives a private working
// directory and never writes next to the source PDF.
import AppKit
import PDFKit
import Vision

struct Page: Codable {
    var lines: [String]
    var scanned: Bool
    var illustration: Bool
}
struct Book: Codable {
    var title: String
    var author: String?
    var modified: String
    var pages: [Page]
}
enum Failure: Error { case invalid, locked, unreadable, tooLarge }

// A chart drawn with paths has no image object. Count painting operations
// so a single running rule does not make every page an illustration.
func hasDrawing(_ page: CGPDFPage) -> Bool {
    guard let table = CGPDFOperatorTableCreate() else { return true }
    defer { CGPDFOperatorTableRelease(table) }
    for op in ["S", "s", "f", "F", "f*", "B", "B*", "b", "b*", "sh", "BI", "Do"] {
        CGPDFOperatorTableSetCallback(table, op) { _, info in
            info?.assumingMemoryBound(to: Int.self).pointee += 1
        }
    }
    let stream = CGPDFContentStreamCreateWithPage(page)
    defer { CGPDFContentStreamRelease(stream) }
    var count = 0
    return withUnsafeMutablePointer(to: &count) { ptr in
        let scanner = CGPDFScannerCreate(stream, table, ptr)
        defer { CGPDFScannerRelease(scanner) }
        return !CGPDFScannerScan(scanner) || ptr.pointee > 2
    }
}

func inspect(_ page: PDFPage, number: Int, directory: URL) throws -> Page {
    let bounds = page.bounds(for: .cropBox)
    guard bounds.width.isFinite, bounds.height.isFinite, bounds.width > 0, bounds.height > 0 else {
        throw Failure.unreadable
    }
    let text = page.string ?? ""
    let scanned = text.trimmingCharacters(in: .whitespacesAndNewlines).count < 16
    let lines = text.components(separatedBy: .newlines)
    // A page with embedded figures, maths or parallel columns gets an
    // original-layout illustration too. Never silently discard a plate.
    var figures = false
    if let dict = page.pageRef?.dictionary {
        var resources: CGPDFDictionaryRef?
        var objects: CGPDFDictionaryRef?
        if CGPDFDictionaryGetDictionary(dict, "Resources", &resources), let resources,
           CGPDFDictionaryGetDictionary(resources, "XObject", &objects), let objects {
            figures = CGPDFDictionaryGetCount(objects) > 0
        }
    }
    let complex = text.contains(where: { "∫∑√≈≤≥∂∇".contains($0) }) ||
        lines.filter { $0.contains("    ") }.count >= 3
    let illustration = scanned || figures || complex || (page.pageRef.map(hasDrawing) ?? false)
    if illustration {
        let factor = 2048 / max(bounds.width, bounds.height)
        let size = NSSize(width: bounds.width * factor, height: bounds.height * factor)
        let thumb = page.thumbnail(of: size, for: .cropBox)
        guard let image = thumb.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
            throw Failure.unreadable
        }
        guard let data = NSBitmapImageRep(cgImage: image).representation(using: .jpeg, properties: [.compressionFactor: 0.85]) else { throw Failure.unreadable }
        try data.write(to: directory.appendingPathComponent("\(number).jpg"), options: .withoutOverwriting)
    }
    return Page(lines: lines, scanned: scanned, illustration: illustration)
}

do {
    guard CommandLine.arguments.count == 3 else { throw Failure.invalid }
    let input = URL(fileURLWithPath: CommandLine.arguments[1])
    let directory = URL(fileURLWithPath: CommandLine.arguments[2])
    guard let document = PDFDocument(url: input) else { throw Failure.invalid }
    guard !document.isLocked, document.allowsCopying else { throw Failure.locked }
    guard (1...2000).contains(document.pageCount) else { throw Failure.tooLarge }
    let attributes = document.documentAttributes
    let title = (attributes?[PDFDocumentAttribute.titleAttribute] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
    let date = try input.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate ?? Date()
    var book = Book(title: title.flatMap { $0.isEmpty ? nil : $0 } ?? input.deletingPathExtension().lastPathComponent,
                    author: attributes?[PDFDocumentAttribute.authorAttribute] as? String,
                    modified: ISO8601DateFormatter().string(from: date), pages: [])
    var total = 0
    for i in 0..<document.pageCount {
        let extracted = try autoreleasepool {
            guard let page = document.page(at: i) else { throw Failure.unreadable }
            return try inspect(page, number: i, directory: directory)
        }
        total += extracted.lines.reduce(0) { $0 + $1.utf8.count }
        if extracted.illustration {
            total += try directory.appendingPathComponent("\(i).jpg").resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
        }
        guard total < 31 * 1024 * 1024 else { throw Failure.tooLarge }
        book.pages.append(extracted)
    }
    // Illustration bytes dominate long scans. Finish the size check on the
    // whole set before running Vision, keeping only one image in memory.
    for i in book.pages.indices where book.pages[i].scanned {
        let lines = try autoreleasepool {
            let request = VNRecognizeTextRequest()
            request.recognitionLevel = .accurate
            request.usesLanguageCorrection = true
            request.automaticallyDetectsLanguage = true
            let image = directory.appendingPathComponent("\(i).jpg")
            try VNImageRequestHandler(url: image, options: [:]).perform([request])
            return request.results?.compactMap { $0.topCandidates(1).first?.string } ?? []
        }
        if !lines.isEmpty {
            total -= book.pages[i].lines.reduce(0) { $0 + $1.utf8.count }
            total += lines.reduce(0) { $0 + $1.utf8.count }
            guard total < 31 * 1024 * 1024 else { throw Failure.tooLarge }
            book.pages[i].lines = lines
        }
    }
    try JSONEncoder().encode(book).write(to: directory.appendingPathComponent("book.json"), options: .withoutOverwriting)
} catch {
    let message: String
    switch error {
    case Failure.locked: message = "This PDF is locked or restricts copying."
    case Failure.tooLarge: message = "The converted book would be too large."
    default: message = "Some pages could not be read."
    }
    FileHandle.standardError.write(Data(message.utf8))
    exit(1)
}
