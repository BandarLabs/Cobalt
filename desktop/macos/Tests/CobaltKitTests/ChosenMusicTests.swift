import Foundation
import Testing
@testable import CobaltKit

@Suite struct ChosenMusicTests {
    private func chosen(_ names: String...) -> ChosenMusic {
        ChosenMusic(names.map { URL(fileURLWithPath: "/music/\($0)") })
    }

    @Test("Scores, pages, songs and setlists are told apart by their names")
    func sorting() {
        let music = chosen("Suite.PDF", "one.png", "two.jpg", "home.cho", "plain.txt", "friday.setlist")
        #expect(music.pdfs.map(\.lastPathComponent) == ["Suite.PDF"])
        #expect(music.pages.map(\.lastPathComponent) == ["one.png", "two.jpg"])
        #expect(music.songs.map(\.lastPathComponent) == ["home.cho", "plain.txt"])
        #expect(music.setlists.map(\.lastPathComponent) == ["friday.setlist"])
        #expect(music.whole.count == 4)
        #expect(music.summary == "1 PDF, 2 page images, 2 chord sheets, 1 setlist")
    }

    @Test("A file Music Stand cannot open is not taken for a page of a score")
    func others() {
        let music = chosen("notes.md", "main.swift", "home.cho")
        #expect(!music.hasScores)
        #expect(music.whole.count == 1)
        #expect(music.summary == "1 chord sheet")
    }

    @Test("The songs offered here are the ones the app's manifest takes")
    func manifest() throws {
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<5 { root.deleteLastPathComponent() }
        let data = try Data(contentsOf: root.appendingPathComponent("apps/musicstand/cobalt-app.json"))
        let app = try #require(JSONSerialization.jsonObject(with: data) as? [String: Any])
        let companion = try #require(app["companion"] as? [String: Any])
        let receives = try #require(companion["receives"] as? [[String: Any]])
        let types = receives.flatMap { $0["types"] as? [String] ?? [] }
        #expect(Set(types) == ChosenMusic.songExtensions.union([ChosenMusic.setlistExtension]))
    }
}
