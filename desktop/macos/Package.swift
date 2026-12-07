// swift-tools-version: 6.0
import PackageDescription

// The Mac front end for `kobo ui`. CobaltKit is everything that decides
// something and can be held to an example without a window: the wire
// format, the client, the words, and the record of what the owner is in the
// middle of. Cobalt is the windows drawn from it. Nothing here depends on
// anything but the system. The one thing the bundle carries beside the
// executable and its list is the reader's book face, which the drawing of
// a reader sets its screen in and the build script copies in from where the
// reader's own build takes it.
let package = Package(
    name: "Cobalt",
    platforms: [.macOS(.v13)],
    targets: [
        .target(name: "CobaltKit"),
        .executableTarget(name: "Cobalt", dependencies: ["CobaltKit"]),
        .testTarget(name: "CobaltKitTests", dependencies: ["CobaltKit"]),
    ]
)
