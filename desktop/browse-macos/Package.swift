// swift-tools-version: 5.9
import PackageDescription

// The window of Smalt. It shows the tiles that a page process sends and passes
// on what the hand does; it never reads a page itself. The engine beside it is
// a program of its own, see engine/.
let package = Package(
    name: "Smalt",
    platforms: [.macOS(.v14)],
    targets: [
        .executableTarget(name: "Smalt"),
        .executableTarget(name: "smalt-paper", path: "Sources/Paper"),
        .testTarget(name: "SmaltTests", dependencies: ["Smalt"]),
    ]
)
