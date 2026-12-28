import AppKit
import Foundation
import MirrorKit

/// `cobalt-mirror`: the part of Mirror that watches this Mac's screen.
///
/// The Mac app runs the same engine in itself. This is how it runs from a
/// terminal, and how one window is looked at to see what is made of it.
let usage = """
    usage: cobalt-mirror watch --kobo PATH [--only PID,PID] [--always]
           cobalt-mirror look PID [--html FILE]
           cobalt-mirror tell on|off|hold|follow|state
           cobalt-mirror tell never|allow [APP]...
           cobalt-mirror pdf FILE --out FOLDER [--pages FIRST-LAST] [--look] [--model]
    """

let arguments = Array(CommandLine.arguments.dropFirst())
func option(_ name: String) -> String? {
    guard let at = arguments.firstIndex(of: name), at + 1 < arguments.count else { return nil }
    return arguments[at + 1]
}
setvbuf(stdout, nil, _IOLBF, 0)

let application = NSApplication.shared
application.setActivationPolicy(.prohibited)

switch arguments.first {
case "watch":
    guard let kobo = option("--kobo") else {
        print(usage)
        exit(2)
    }
    var settings = Engine.Settings()
    settings.only = Set((option("--only") ?? "").split(separator: ",").compactMap { Int32($0) })
    settings.always = arguments.contains("--always")
    let engine = try Engine(command: URL(fileURLWithPath: kobo), settings: settings) { event in
        let at = String(format: "%.3f", Date().timeIntervalSince1970)
        switch event {
        case .showing(let title, let source, _, let kind, let ms):
            print("\(at) showing \(title) | \(source) | \(kind) | \(ms) ms")
        case .watching(let watching): print("\(at) reader \(watching ? "watching" : "away")")
        case .trouble(let why): print("\(at) trouble \(why)")
        case .letGo: print("\(at) let go")
        case .ended: print("\(at) ended")
        }
    }
    engine.start()
    signal(SIGTERM, SIG_IGN)
    signal(SIGINT, SIG_IGN)
    var sources: [DispatchSourceSignal] = []
    for number in [SIGTERM, SIGINT] {
        let source = DispatchSource.makeSignalSource(signal: number, queue: .main)
        source.setEventHandler {
            engine.stop()
            exit(0)
        }
        source.resume()
        sources.append(source)
    }
    // Nothing here uses them again, and an optimised build lets go of what is
    // not used again, after which nothing could stop this but force.
    withExtendedLifetime((engine, sources)) { application.run() }
case "look":
    guard arguments.count > 1, let pid = Int32(arguments[1]) else {
        print(usage)
        exit(2)
    }
    print(Look.describe(pid: pid, html: option("--html").map { URL(fileURLWithPath: $0) }))
case "tell":
    guard arguments.count > 1 else {
        print(usage)
        exit(2)
    }
    Task { @MainActor in
        let ended = await Tell.run(arguments[1], Array(arguments.dropFirst(2)))
        if ended == 2 { print(usage) }
        exit(ended)
    }
    application.run()
case "pdf":
    guard arguments.count > 1, let out = option("--out"),
        let reader = PdfReader(URL(fileURLWithPath: arguments[1]))
    else {
        print(usage)
        exit(2)
    }
    if let page = option("--lines").flatMap({ Int($0) }) {
        print(reader.lines(page - 1))
        exit(0)
    }
    let folder = URL(fileURLWithPath: out)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    let ends = (option("--pages") ?? "").split(separator: "-").compactMap { Int($0) }
    let range = ends.count == 2 ? (ends[0] - 1)..<ends[1] : 0..<reader.pageCount
    let began = Date()
    if arguments.contains("--model") {
        for number in range where reader.isHard(number) {
            let at = Date()
            let better = reader.improve(number, with: .shared, stop: { false })
            print("page \(number + 1) \(better ? "written out" : "left as it was"), "
                + "\(Int(Date().timeIntervalSince(at) * 1000)) ms")
        }
        Scribe.shared.end()
    }
    guard let made = reader.read(range, into: folder, looking: arguments.contains("--look")) else {
        exit(1)
    }
    let milliseconds = Int(Date().timeIntervalSince(began) * 1000)
    try made.written.html.write(
        to: folder.appendingPathComponent("page.html"), atomically: true, encoding: .utf8)
    try made.title.write(
        to: folder.appendingPathComponent("title.txt"), atomically: true, encoding: .utf8)
    print(
        "\(made.title) | \(range.count) of \(made.pages) pages, \(made.written.letters) letters, "
            + "\(made.written.headings) headings, \(made.written.pictures) pictures, "
            + "blind \(made.blind.map { $0 + 1 }), \(milliseconds) ms")
default:
    print(usage)
    exit(2)
}
