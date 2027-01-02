import AppKit

/// Something about a page that did not go as it should, kept on this computer
/// for whoever improves the engine. Nothing is sent anywhere.
///
/// Cookies are not in it. The picture shows whatever the page showed, which may
/// be something that was typed there.
struct Report: Codable {
    var version = 1
    var url: String
    var title: String
    var note: String
    var kind: String
    var at: Date
    var smalt: String
    var revision: String
    var system: String
    /// Width, height, dots to a pixel, zoom, and how far down.
    var window: [Double]
    /// What the page process counted and noted: times, what failed, the
    /// console, what is still on its way.
    var engine: [String: String]
    var way: [String]

    static let kinds = ["Looks wrong", "Something does not work", "Slow or stuck", "Video or sound", "Other"]
    static var folder: URL { Folder.named("Reports") }

    static func numbers(_ m: Msg) -> [String: String] {
        var all: [String: String] = [:]
        // The first is the number of the question.
        for i in stride(from: 1, to: m.fields.count - 1, by: 2) { all[m.text(i)] = m.text(i + 1) }
        return all
    }
    static func about() -> (String, String, String) {
        let i = Bundle.main.infoDictionary ?? [:]
        return (i["CFBundleShortVersionString"] as? String ?? "", i["SmaltRevision"] as? String ?? "", ProcessInfo.processInfo.operatingSystemVersionString)
    }

    /// Writes it into a folder of its own and says which.
    func save(picture: Data?, html: String?) throws -> URL {
        let f = DateFormatter()
        (f.locale, f.dateFormat) = (Locale(identifier: "en_US_POSIX"), "yyyy-MM-dd HH.mm.ss")
        let place = Downloads.place(f.string(from: at) + " " + (URL(string: url)?.host ?? "page"), in: Self.folder)
        try FileManager.default.createDirectory(at: place, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        let e = JSONEncoder()
        e.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        e.dateEncodingStrategy = .iso8601
        try e.encode(self).write(to: place.appendingPathComponent("report.json"))
        try picture?.write(to: place.appendingPathComponent("page.png"))
        try html.map { Data($0.utf8) }?.write(to: place.appendingPathComponent("page.html"))
        return place
    }
}

/// Asks for a few words. What the page was like has been noted by then, or the
/// fault might be gone.
final class ReportView: NSViewController {
    var save: (_ kind: String, _ note: String, _ withHTML: Bool) -> Void = { _, _, _ in }
    private let kind = NSPopUpButton()
    private let note = NSTextView(frame: NSRect(x: 0, y: 0, width: 312, height: 80))
    private let html = NSButton(checkboxWithTitle: "Include the page's HTML", target: nil, action: nil)
    override func loadView() {
        let v = NSView(frame: NSRect(x: 0, y: 0, width: 344, height: 286))
        let title = NSTextField(labelWithString: "Report a Problem with This Page")
        title.font = .boldSystemFont(ofSize: 13)
        kind.addItems(withTitles: Report.kinds)
        let scroll = NSScrollView()
        (scroll.documentView, scroll.borderType, scroll.hasVerticalScroller) = (note, .bezelBorder, true)
        (note.font, note.isRichText, note.allowsUndo) = (.systemFont(ofSize: 13), false, true)
        note.autoresizingMask = [.width]
        let more = NSTextField(wrappingLabelWithString: "Saves the address, a picture of the page as you see it and engine details on this Mac. Nothing is sent. Cookies are left out.")
        (more.font, more.textColor) = (.systemFont(ofSize: 11), .secondaryLabelColor)
        let ok = NSButton(title: "Save Report", target: self, action: #selector(done))
        ok.keyEquivalent = "\r"
        ok.keyEquivalentModifierMask = []
        title.frame = NSRect(x: 16, y: 254, width: 312, height: 18)
        kind.frame = NSRect(x: 14, y: 220, width: 316, height: 26)
        scroll.frame = NSRect(x: 16, y: 124, width: 312, height: 88)
        html.frame = NSRect(x: 16, y: 98, width: 312, height: 18)
        more.frame = NSRect(x: 16, y: 52, width: 312, height: 42)
        ok.frame = NSRect(x: 216, y: 12, width: 114, height: 30)
        [title, kind, scroll, html, more, ok].forEach(v.addSubview)
        view = v
    }
    override func viewDidAppear() { view.window?.makeFirstResponder(note) }
    @objc private func done() { save(kind.titleOfSelectedItem ?? "", note.string, html.state == .on) }
}

/// A picture as the page process sends it: three bytes to a dot.
func image(rgb: Data, _ w: Int, _ h: Int, alpha: Bool = false) -> CGImage? {
    let each = alpha ? 4 : 3
    guard w > 0, h > 0, w < 20_000, h < 20_000, rgb.count == w * h * each, let from = CGDataProvider(data: rgb as CFData),
          let space = CGColorSpace(name: CGColorSpace.sRGB) else { return nil }
    let info = CGBitmapInfo(rawValue: alpha ? CGImageAlphaInfo.last.rawValue : CGImageAlphaInfo.none.rawValue)
    return CGImage(width: w, height: h, bitsPerComponent: 8, bitsPerPixel: each * 8, bytesPerRow: w * each, space: space, bitmapInfo: info, provider: from, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
}
func png(_ i: CGImage) -> Data? { NSBitmapImageRep(cgImage: i).representation(using: .png, properties: [:]) }
