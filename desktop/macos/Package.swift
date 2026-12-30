// swift-tools-version: 6.0
import PackageDescription

// The Mac front end for `kobo ui`. CobaltKit is everything that decides
// something and can be held to an example without a window: the wire
// format, the client, the words, and the record of what the owner is in the
// middle of. Cobalt is the windows drawn from it. Nothing here depends on
// anything but the system. The bundle carries two things beside the
// executable and its list, both copied in by the build script from the one
// place the project keeps them: the reader's book face, which the small
// drawing of a reader sets its screen in, and the capture of Cobalt's
// launcher the site publishes, which is on the screen of the reader drawn
// at the head of the Reader page.
let package = Package(
    name: "Cobalt",
    platforms: [.macOS(.v13)],
    targets: [
        .target(name: "CobaltKit"),
        .target(name: "DisplayBridge", linkerSettings: [.linkedFramework("CoreGraphics")]),
        .target(name: "LiveKit", dependencies: ["DisplayBridge"], swiftSettings: [.swiftLanguageMode(.v5)]),
        .testTarget(name: "LiveKitTests", dependencies: ["LiveKit"]),
        .executableTarget(name: "Cobalt", dependencies: ["CobaltKit", "MirrorKit", "LiveKit"]),
        // Mirror: what is on this Mac's screen, read for the Kobo. A library
        // for the window and a command of its own for everything else, since
        // it runs with no window open.
        .target(name: "MirrorKit", swiftSettings: [.swiftLanguageMode(.v5)]),
        .executableTarget(
            name: "CobaltMirror", dependencies: ["CobaltKit", "MirrorKit"],
            swiftSettings: [.swiftLanguageMode(.v5)]),
        .testTarget(name: "CobaltKitTests", dependencies: ["CobaltKit"]),
        .testTarget(name: "MirrorKitTests", dependencies: ["MirrorKit"]),
    ]
)
