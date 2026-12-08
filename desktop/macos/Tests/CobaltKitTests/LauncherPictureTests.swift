import Foundation
import Testing
@testable import CobaltKit

@Suite("The picture of the launcher on the Reader page")
struct LauncherPictureTests {
    @Test("A build run from the package finds the picture where the site keeps it")
    func fromTheRepository() throws {
        let found = try #require(LauncherPicture.url(resources: nil))
        #expect(found.path.hasSuffix("docs/media/site/apps/launcher.png"))
        // The capture the site publishes: a whole screen of the reader.
        let bytes = try Data(contentsOf: found)
        #expect(bytes.starts(with: [0x89, 0x50, 0x4E, 0x47]))
    }

    @Test("The bundle's copy is used before the repository's")
    func fromTheBundle() throws {
        let resources = FileManager.default.temporaryDirectory.appendingPathComponent("cobalt-launcher-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: resources, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: resources) }
        let copy = resources.appendingPathComponent("launcher.png")
        try Data([0x89, 0x50, 0x4E, 0x47]).write(to: copy)
        #expect(LauncherPicture.url(resources: resources)?.path == copy.path)
    }
}
