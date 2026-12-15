import Foundation
import ImageIO
import Testing
@testable import CobaltKit

// The JSON here is what the kobo commands print with --json, taken from a
// run against the simulator, so a change to either side shows up here.

@Suite struct PanelTests {
    @Test("Retrying keeps the cached value without displaying the previous error during loading")
    func retryDisplay() {
        var reading = Reading(value: "cached")
        reading.problem = "Offline"
        reading.busy = true
        #expect(reading.problem.isEmpty)
        #expect(reading.value == "cached")
        reading.busy = false
        #expect(reading.problem == "Offline")
        reading = Reading(value: "updated")
        #expect(reading.problem.isEmpty)
    }

    private func decode<Answer: Decodable>(_ type: Answer.Type, _ json: String) throws -> Answer {
        try Wire.decode(type, from: Data(json.utf8))
    }

    @Test("Only the apps a reader has get a panel, in the order the sidebar lists them")
    func panelsFollowInstalledApps() {
        #expect(PanelApp.shown(for: ["syncthing", "frame", "lichess", "vault"]) == [.frame, .vault, .syncthing])
        #expect(PanelApp.shown(for: []).isEmpty)
    }

    @Test("A score is found in the job's text as kobo musicstand score --json prints it, after the lines it says first")
    func madeScoreFromJob() throws {
        let text = """
        Listening for the notes in /tmp/drop-1/melody.wav…
        Drawing the pages…
        {"command":"musicstand score","data":{"bars":5,"beats_per_bar":4,"bpm":99.5,"folder":"/tmp/drop-2/Melody band","key":"G major","midi":"/tmp/drop-2/Melody band/Melody band.mid","musicxml":"/tmp/drop-2/Melody band/Melody band.musicxml","notes":11,"pages":["/tmp/drop-2/Melody band/page-01.png"],"parts":["electric piano"],"title":"Melody band"},"version":1}

        """
        let made = try #require(MadeScore.from(jobText: text))
        #expect(made.title == "Melody band")
        #expect(made.pages.count == 1)
        #expect(made.parts == ["electric piano"])
        #expect(made.summary == "G major, 4/4, 99.5 beats a minute, 5 bars")
        #expect(MadeScore.from(jobText: "kobo: no notes were heard; try a louder or longer recording\n") == nil)
        #expect(MadeScore.from(jobText: #"{"command":"musicstand models","data":{"solo":true,"band":false,"folder":"/x"},"version":1}"#) == nil)
    }

    @Test("Whether the score models are installed is read as kobo musicstand models status prints it")
    func scoreModelsDecode() throws {
        let models = try decode(ScoreModels.self, #"{"band":false,"folder":"/Users/owner/.local/share/kobo/musicstand-models","solo":true}"#)
        #expect(models.solo && !models.band)
    }

    @Test("Music Stand's setup jobs are named for what they do to the models")
    @MainActor
    func modelsJobTitles() {
        #expect(Companion.helperTitle(.musicstand, "models") == "Installing Music Stand's models")
        #expect(Companion.helperTitle(.musicstand, "remove-models") == "Removing Music Stand's models")
        #expect(Companion.helperTitle(.birds, "listen") == "Starting the Birds listener")
    }

    @Test("Sleep settings are read as kobo sleep status prints them")
    func sleepDecodes() throws {
        let sleep = try decode(SleepSettings.self, """
        {"after_choices":[5,15,30,60],"after_minutes":15,"stay":false,"wallpaper":{"border":false,"chosen":"cobalt.great-wave.jpg","logo":"bottom","pictures":[{"chosen":false,"name":"cobalt","sent":false,"title":"Cobalt"},{"chosen":true,"name":"cobalt.great-wave.jpg","sent":false,"title":"The Great Wave"}]}}
        """)
        #expect(sleep.appearance == nil)
        #expect(sleep.afterMinutes == 15)
        #expect(sleep.wallpaper.pictures.first?.drawn == true)
        #expect(sleep.wallpaper.pictures.last?.chosen == true)
        #expect(sleep.wallpaper.logo == "bottom")
    }

    @Test("Release notes are read as kobo updates notes prints them, whole and newest first")
    func releaseNotesDecode() throws {
        let notes = try decode(ReleaseNotes.self, """
        {"channel":"beta","installed":"0.3.63","releases":[{"notes":"- Paperterm shows colours.","published":"2026-12-09T10:00:00Z","url":"https://example.org/65","version":"0.3.65"},{"notes":"","published":"","url":"","version":"0.3.64"}]}
        """)
        #expect(notes.installed == "0.3.63")
        #expect(notes.releases.map(\.version) == ["0.3.65", "0.3.64"])
        #expect(notes.releases.first?.notes == "- Paperterm shows colours.")
        let unknown = try decode(ReleaseNotes.self, #"{"channel":"stable","installed":null,"releases":[]}"#)
        #expect(unknown.installed == nil)
        #expect(unknown.releases.isEmpty)
        #expect(unknown.canUpdateNow == nil)
        let current = try decode(ReleaseNotes.self, #"{"channel":"beta","installed":"0.3.73","can_update_now":false,"releases":[]}"#)
        #expect(current.canUpdateNow == false)
        let supported = try decode(ReleaseNotes.self, #"{"channel":"beta","installed":"0.3.73","can_update_now":true,"releases":[]}"#)
        #expect(supported.canUpdateNow == true)
    }

    @Test("The last backup is read as kobo backup last prints it, and a Kobo never backed up has none")
    func lastBackupDecodes() throws {
        let backup = try decode(LastBackup.self, #"{"bytes":21852384,"folder":"/b/N1/20261203T230139Z","taken":"2026-12-03T23:01:39Z"}"#)
        #expect(backup.bytes == 21_852_384)
        #expect(backup.takenDate == Date(timeIntervalSince1970: 1_796_338_899))
        let none = try decode(LastBackup.self, #"{"bytes":0,"folder":null,"taken":null}"#)
        #expect(none.taken == nil)
        #expect(none.takenDate == nil)
    }

    @Test("A time zone's offset is written the way a clock writes one")
    func offsets() throws {
        let zones = try decode(TimeZoneList.self, """
        {"zones":[{"city":"Kolkata","id":"Asia/Kolkata","offset_minutes":330},{"city":"Abidjan","id":"Africa/Abidjan","offset_minutes":0},{"city":"St. John's","id":"America/St_Johns","offset_minutes":-210},{"city":"Nowhere","id":"X/Y","offset_minutes":null}]}
        """)
        #expect(zones.zones.map(\.offset) == ["GMT+5:30", "GMT", "GMT-3:30", ""])
    }

    @Test("Frame's photos are grouped by album in the order the albums first appear, and a photo sent alone is in none")
    func albums() throws {
        let shelf = try decode(FrameShelf.self, """
        {"photos":[{"id":"a","taken":1786376612,"album":"Goa","name":"Beach.jpg"},{"id":"b","taken":null,"album":"","name":"Loose.jpg"},{"id":"c","taken":1786612907,"album":"Goa","name":"Fort.jpg"},{"id":"d","taken":1786995969,"album":"harbour.jpg","name":"harbour.jpg"}]}
        """)
        #expect(shelf.albums.map(\.name) == ["Goa", "Photos"])
        #expect(shelf.albums.first?.photos.map(\.id) == ["a", "c"])
        #expect(shelf.albums.last?.photos.map(\.id) == ["b", "d"])
        #expect(shelf.photos.first?.taken == 1_786_376_612)
    }

    @Test("Vault's notes are counted by the folder they are in, top level first")
    func noteFolders() throws {
        let shelf = try decode(NoteShelf.self, """
        {"notes":[{"id":"1","path":"Journal/a.md","bytes":10,"synced":false},{"id":"2","path":"index.md","bytes":5,"synced":false},{"id":"3","path":"Journal/b.md","bytes":7,"synced":true},{"id":"4","path":"Areas/x.md","bytes":1,"synced":false}],"failures":[]}
        """)
        #expect(shelf.folders.map(\.name) == ["", "Areas", "Journal"])
        #expect(shelf.folders.map(\.count) == [1, 1, 2])
    }

    @Test("Sync that was never set up reads as not set up, and set up reads as such without saying so")
    func syncState() throws {
        let never = try decode(SyncState.self, #"{"set_up":false}"#)
        #expect(never.setUp == false)
        #expect(never.folders.isEmpty)
        let running = try decode(SyncState.self, """
        {"format":"kobo-sync-status","version":1,"running":true,"home":"/x","host_id":"H","kobo_id":"K","syncthing":"1.27","folders":[{"id":"kobo-vault","direction":"sendonly","path":"/Users/me/Notes","state":"idle","last_change":1765000000,"errors":0}]}
        """)
        #expect(running.setUp)
        #expect(running.running)
        #expect(running.folders.first?.which == "vault")
    }

    @Test("The Birds listener reads as kobo birds status prints it, stopped or not")
    func birds() throws {
        let stopped = try decode(BirdsListener.self, """
        {"cause":null,"delivered_at":null,"failing_since":null,"log":"/x/listener.log","running":false,"source":null,"state":"stopped"}
        """)
        #expect(!stopped.running)
        #expect(stopped.source == nil)
        let failing = try decode(BirdsListener.self, """
        {"cause":"the station did not answer","delivered_at":null,"failing_since":1765000000,"log":"/x","running":true,"source":"http://localhost:8080","state":"failing"}
        """)
        #expect(failing.state == "failing")
        #expect(failing.cause == "the station did not answer")
    }

    @Test("Which apps a reader had, and what Frame held, are remembered per reader with when they were read")
    func memory() async {
        await PanelMemoryLease.take()
        defer { PanelMemoryLease.end() }
        #expect(PanelMemory.apps(of: "Clara") == nil)
        let at = Date(timeIntervalSince1970: 1_765_000_000)
        PanelMemory.remember(["frame", "vault"], of: "Clara", at: at)
        #expect(PanelMemory.apps(of: "Clara")?.apps == ["frame", "vault"])
        #expect(PanelMemory.apps(of: "Clara")?.at == at)
        #expect(PanelMemory.apps(of: "Libra") == nil)

        // What Frame held is kept the same way, so a reader asleep still
        // shows its photos and when they were read.
        #expect(PanelMemory.frame(of: "Clara") == nil)
        let shelf = FrameShelf(photos: [FramePhoto(id: "photo-a", taken: 1, album: "Sea", name: "a.jpg", bytes: 12)])
        PanelMemory.remember(frame: shelf, of: "Clara", at: at)
        #expect(PanelMemory.frame(of: "Clara")?.shelf == shelf)
        #expect(PanelMemory.frame(of: "Clara")?.at == at)
        #expect(PanelMemory.frame(of: "Libra") == nil)
    }

    @Test("Frame's photos are read with the size of each file, which names the small copy kept of it")
    func framePhotosDecodeWithSizes() throws {
        let shelf = try decode(FrameShelf.self, """
        {"photos":[{"album":"11 December 2026","bytes":970549,"id":"photo-0123456789abcdef","name":"IMG_0001.jpg","taken":1765000000},{"album":"Photos","bytes":null,"id":"photo-fedcba9876543210","name":"api-check.png","taken":0}]}
        """)
        #expect(shelf.photos.first?.bytes == 970_549)
        #expect(shelf.photos.last?.bytes == nil)
        #expect(shelf.photos.first?.pictureName == "frame.photo-0123456789abcdef.png")
        #expect(shelf.albums.map(\.name) == ["11 December 2026", "Photos"])
    }

    @Test("A photo the reader sends at screen size is kept as a copy no wider than a tile needs")
    func thumbnailsAreSmall() throws {
        let width = 1072, height = 1448
        let space = CGColorSpaceCreateDeviceGray()
        let context = try #require(CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0, space: space, bitmapInfo: CGImageAlphaInfo.none.rawValue))
        context.setFillColor(gray: 0.5, alpha: 1)
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        let image = try #require(context.makeImage())
        let out = NSMutableData()
        let destination = try #require(CGImageDestinationCreateWithData(out, "public.png" as CFString, 1, nil))
        CGImageDestinationAddImage(destination, image, nil)
        #expect(CGImageDestinationFinalize(destination))
        let small = try #require(ThumbnailShelf.shrink(out as Data))
        let source = try #require(CGImageSourceCreateWithData(small as CFData, nil))
        let properties = try #require(CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any])
        #expect(properties[kCGImagePropertyPixelHeight] as? Int == ThumbnailShelf.longest)
        #expect((properties[kCGImagePropertyPixelWidth] as? Int ?? 0) < ThumbnailShelf.longest)
    }
}

@Suite struct CommandGuideTests {
    @Test("Command reference collects wrapped descriptions and subcommands, stopping before output notes")
    func index() {
        let entries = CommandGuide.parse("""
        Getting started:
          apps setup APP  Show setup
          apps update-all
                         Update installed apps
          app-list  List packages
        Reading the output:
          skip  This is not a command
        """)
        #expect(entries.map(\.id) == ["apps", "app-list"])
        #expect(entries.first?.summary.contains("update-all Update installed apps") == true)
    }

    @Test("Terminal prompt quotes the launcher and treats arguments as data")
    func arguments() throws {
        let script = TerminalWindow.promptScript(launcher: "/usr/bin/printf", command: "kobo")
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/bin/zsh")
        let split = try #require(script.components(separatedBy: "\n").first { $0.hasPrefix("args=(") })
        process.arguments = ["-f", "-c", "line=$1\n\(split)\nprint -rl -- \"${args[@]}\"", "test",
                             #""two words" 'another name' $(echo bad) ; touch *.epub"#]
        let out = Pipe()
        process.standardOutput = out
        try process.run()
        process.waitUntilExit()
        let text = String(decoding: out.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        #expect(text == "two words\nanother name\n$(echo bad)\n;\ntouch\n*.epub\n")
        #expect(process.terminationStatus == 0)
    }
}
