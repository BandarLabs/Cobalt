import AppKit
import CobaltKit

// Cobalt, the Mac app for a Kobo running Cobalt.
//
// Started with no arguments it is the app. --read-page is for kobo clip,
// which asks it to load a page the way Safari would. The two arguments after
// it are for whoever is working on it: one draws every state of the app to
// files, and the other puts one of those states on screen. None is in any
// menu.

let arguments = Array(CommandLine.arguments.dropFirst())

func value(after flag: String) -> String? {
    guard let index = arguments.firstIndex(of: flag), index + 1 < arguments.count else { return nil }
    return arguments[index + 1]
}

let application = NSApplication.shared
// Asked for before any view is made, so the first reader drawn already has
// its screen in the reader's own face.
_ = Faces.literata

if let page = value(after: "--read-page"), let address = URL(string: page),
   ["http", "https"].contains(address.scheme?.lowercased() ?? ""),
   let out = value(after: "--out") {
    // For kobo clip: the page as Safari would show it, written to a file.
    // Nothing is shown and nothing is kept. See PageLoad.
    application.setActivationPolicy(.prohibited)
    Task { @MainActor in
        exit(await PageLoad.run(address: address, into: URL(fileURLWithPath: out)))
    }
    application.run()
} else if let directory = value(after: "--render-states") {
    // An accessory takes no Dock icon and never comes to the front, which
    // is right for something that only writes files.
    application.setActivationPolicy(.accessory)
    let scale = value(after: "--scale").flatMap(Double.init).map { CGFloat($0) } ?? 2
    let only = value(after: "--only")
    let tall = value(after: "--height").flatMap(Double.init).map { CGFloat($0) }
    let kinds = value(after: "--kinds").map { Set($0.split(separator: ",").map(String.init)) }
    // A folder of the project's published screenshots, to draw the store
    // with real pictures in it. Without one, plain stand-ins are drawn.
    Scenarios.pictures = value(after: "--pictures").map { URL(fileURLWithPath: $0, isDirectory: true) }
    Task { @MainActor in
        let status = await Renderer.run(into: URL(fileURLWithPath: directory), only: only, scale: scale, height: tall, kinds: kinds)
        exit(status)
    }
    application.run()
} else if let name = value(after: "--show-state") {
    application.setActivationPolicy(.accessory)
    Scenarios.pictures = value(after: "--pictures").map { URL(fileURLWithPath: $0, isDirectory: true) }
    Task { @MainActor in
        let shown = await Renderer.show(name, narrow: arguments.contains("--narrow"), dark: arguments.contains("--dark"))
        if !shown {
            FileHandle.standardError.write(Data("there is no state named \(name)\n".utf8))
            exit(2)
        }
    }
    application.run()
} else {
    let delegate = AppDelegate()
    application.delegate = delegate
    application.setActivationPolicy(delegate.windowLaunch.isPrimary ? .regular : .accessory)
    application.run()
}
