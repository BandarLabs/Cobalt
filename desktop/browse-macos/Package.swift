// swift-tools-version: 5.9
import PackageDescription

// The window of Smalt. It shows the tiles that a page process sends and passes
// on what the hand does; it never reads a page itself. The engine beside it is
// a program of its own, see engine/. What it shares with other windows is built
// before it: cargo build --release, in desktop/.
let package = Package(
    name: "Smalt",
    platforms: [.macOS(.v14)],
    targets: [
        .systemLibrary(name: "SmaltC"),
        .executableTarget(name: "Smalt", dependencies: ["SmaltC"], linkerSettings: [.unsafeFlags(["-L../target/release"])]),
        .executableTarget(name: "smalt-paper", path: "Sources/Paper"),
        .testTarget(name: "SmaltTests", dependencies: ["Smalt"]),
    ]
)
