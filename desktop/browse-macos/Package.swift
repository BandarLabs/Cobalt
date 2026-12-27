// swift-tools-version: 5.9
import PackageDescription

// The window of Browse on the Mac. It draws the pictures that a page process
// sends and passes on what the hand does; it never reads anything of the web.
// The engine beside it is a program of its own, see engine/.
let package = Package(
    name: "Browse",
    platforms: [.macOS(.v13)],
    targets: [
        .executableTarget(name: "Browse"),
        .testTarget(name: "BrowseTests", dependencies: ["Browse"]),
    ]
)
