import Foundation
import Testing
@testable import CobaltKit

/// Builds a value by the same decoding the client uses, so an example in a
/// test is an answer the server could have given.
func decoded<Answer: Decodable>(_ json: String) -> Answer {
    do {
        return try Wire.decode(Answer.self, from: Data(json.utf8))
    } catch {
        fatalError("the example is not an answer the server could give: \(error)")
    }
}

func reader(_ more: String = "", volume: String = "/Volumes/KOBOeReader", model: String = "Kobo Clara BW", supported: Bool = true, standing: String = "absent") -> Reader {
    decoded("""
    {"volume": "\(volume)", "model": "\(model)", "firmware": "4.45.23697", "supported": \(supported), "standing": "\(standing)"\(more.isEmpty ? "" : ", " + more)}
    """)
}

func readerWithCobalt(_ version: String, _ standing: String, _ more: String = "", supported: Bool = true) -> Reader {
    reader("\"cobalt\": {\"cobalt_version\": \"\(version)\", \"channel\": \"stable\"}" + (more.isEmpty ? "" : ", " + more), supported: supported, standing: standing)
}

let withRelease: Computer = decoded(#"{"kobo": "0.3.37", "release": "0.3.37", "release_problem": null}"#)
let withoutRelease: Computer = decoded(#"{"kobo": "0.3.37", "release": null, "release_problem": "This copy of the kobo command has nothing to put on a reader."}"#)

func state(_ body: String) -> ServerState {
    decoded(#"{"api": 1, "computer": {"kobo": "0.3.37", "release": "0.3.37"}, "#  + body + "}")
}

@Suite("What the Reader place says")
struct ReaderAdviceTests {
    let clara = reader()
    let libra = reader(volume: "/Volumes/KOBOeReader 1", model: "Kobo Libra 2")

    @Test("One reader needs no choosing and two are never chosen between for the owner")
    func choosing() {
        #expect(Advice.chosen(among: [], volume: nil) == .none)
        #expect(Advice.chosen(among: [clara], volume: nil) == .one(clara, among: []))
        #expect(Advice.chosen(among: [clara, libra], volume: nil) == .several([clara, libra]))
        #expect(Advice.chosen(among: [clara, libra], volume: libra.volume) == .one(libra, among: [clara, libra]))
        // The chosen one was unplugged: back to asking, not on to the other.
        #expect(Advice.chosen(among: [clara, libra], volume: "/Volumes/Gone") == .several([clara, libra]))
        // A choice made among two is not held against the one that is left.
        #expect(Advice.chosen(among: [clara], volume: libra.volume) == .one(clara, among: []))
    }

    @Test("A reader without Cobalt is offered an install only when there is one to give it")
    func withoutCobalt() {
        #expect(Advice.standing(of: clara, on: withRelease) == ReaderAdvice(reason: "", primary: .install, repair: false, removable: false))
        #expect(Advice.standing(of: clara, on: withoutRelease) == ReaderAdvice(reason: withoutRelease.releaseProblem ?? "", primary: nil, repair: false, removable: false))
    }

    @Test("A reader Cobalt cannot start on is told why and offered nothing")
    func refusedReader() {
        let refused = Advice.standing(
            of: reader(#""refusal": "firmware 5.2.190625 cannot start Cobalt: NickelMenu does not hook the 5.x firmware""#, supported: false),
            on: withRelease
        )
        #expect(refused.reason == "Cobalt cannot be installed on this reader. Firmware 5.2.190625 cannot start Cobalt: NickelMenu does not hook the 5.x firmware.")
        #expect(refused.primary == nil)
        #expect(refused.repair == false)
        #expect(refused.removable == false)
    }

    @Test("A reader with Cobalt is offered an update only when this computer's release is newer")
    func withCobalt() {
        #expect(Advice.standing(of: readerWithCobalt("0.3.30", "behind"), on: withRelease) == ReaderAdvice(reason: "", primary: .update, repair: false, removable: true))
        // In order, nothing is said: the facts already show both releases.
        #expect(Advice.standing(of: readerWithCobalt("0.3.37", "current"), on: withRelease) == ReaderAdvice(reason: "", primary: nil, repair: true, removable: true))

        let ahead = Advice.standing(of: readerWithCobalt("0.4.0", "ahead"), on: withRelease)
        #expect(ahead.primary == nil)
        #expect(ahead.repair == false)
        #expect(ahead.reason.contains("newer version of Cobalt than this Mac (0.3.37)"))
        #expect(ahead.reason.contains("kobo update"))

        let unknown = Advice.standing(of: readerWithCobalt("0.3.30", "unknown"), on: withoutRelease)
        #expect(unknown.primary == nil)
        #expect(unknown.reason == withoutRelease.releaseProblem)
        #expect(unknown.removable)
    }

    @Test("Cobalt can always be taken off, even from a reader it can no longer be put on")
    func alwaysRemovable() {
        let stranded = Advice.standing(of: readerWithCobalt("0.3.30", "behind", #""refusal": "firmware 5.2 cannot start Cobalt""#, supported: false), on: withRelease)
        #expect(stranded.primary == nil)
        #expect(stranded.removable)
        #expect(stranded.reason.hasPrefix("Cobalt cannot be installed on this reader. Firmware 5.2"))
        let damaged = Advice.standing(of: reader(#""cobalt_problem": "The Cobalt on the reader does not say which release it is.""#), on: withRelease)
        #expect(damaged.reason == "The Cobalt on the reader does not say which release it is.")
        #expect(damaged.primary == .install)
        #expect(damaged.removable)
    }

    @Test("A standing this build has not heard of is treated as one it cannot compare")
    func unheardOfStanding() {
        #expect(readerWithCobalt("0.3.30", "sideways").standing == .unknown)
    }

    @Test("No reader showing is told apart: nothing plugged in, Connect not tapped, or the system in the way")
    func absences() {
        #expect(Advice.absence(nil) == .none)
        #expect(Advice.absence(state(#""readers": []"#)) == .none)
        #expect(Advice.absence(state(#""attached": 0, "readers": []"#)) == .none)
        #expect(Advice.absence(state(#""attached": 1, "readers": []"#)) == .unconnected)
        #expect(Advice.absence(state(#""attached": 1, "blocked": ["/Volumes/KOBOeReader"], "readers": []"#)) == .blocked(volume: "/Volumes/KOBOeReader"))
        #expect(Advice.absence(state(#""attached": 2, "readers": [{"volume": "/Volumes/KOBOeReader", "model": "Kobo Clara BW", "supported": true, "standing": "absent"}]"#)) == .present)
    }

    @Test("After a job that did not finish the owner is told what the reader has now")
    func afterFailure() {
        let gone = state(#""readers": []"#)
        #expect(Advice.afterFailure(volume: "/Volumes/KOBOeReader", state: gone) == "Reconnect your Kobo and tap Connect to check the installation.")
        let bare = state(#""readers": [{"volume": "/Volumes/KOBOeReader", "model": "Kobo Clara BW", "supported": true, "standing": "absent"}]"#)
        #expect(Advice.afterFailure(volume: "/Volumes/KOBOeReader", state: bare) == "Cobalt isn’t installed on your Kobo.")
        let kept = state(#""readers": [{"volume": "/Volumes/KOBOeReader", "model": "Kobo Clara BW", "supported": true, "standing": "behind", "cobalt": {"cobalt_version": "0.3.30", "channel": "stable"}}]"#)
        #expect(Advice.afterFailure(volume: "/Volumes/KOBOeReader", state: kept) == "Cobalt 0.3.30 is on your Kobo.")
        let damaged = state(#""readers": [{"volume": "/Volumes/KOBOeReader", "model": "Kobo Clara BW", "supported": true, "standing": "unknown", "cobalt_problem": "It does not say which release it is."}]"#)
        #expect(Advice.afterFailure(volume: "/Volumes/KOBOeReader", state: damaged) == "Cobalt is damaged. Reinstall it while your Kobo is connected.")
        // A job that named no reader has nothing to say about one.
        #expect(Advice.afterFailure(volume: nil, state: gone) == "")
    }
}

/// An app as the catalog would describe it, with the fields in `more`
/// laid over the usual ones the way the page's own examples do.
func app(_ id: String, _ title: String, _ more: String = "") -> AppEntry {
    var fields: [String: Any] = [
        "id": id, "title": title, "summary": "The \(title) app.", "version": "1.0.0", "installed_version": NSNull(),
        "update_available": false, "runs_on_this_reader": true, "minimum_cobalt_version": "0.3.0",
    ]
    if !more.isEmpty, let extra = try? JSONSerialization.jsonObject(with: Data("{\(more)}".utf8)) as? [String: Any] {
        fields.merge(extra) { _, new in new }
    }
    do {
        return try Wire.decode(AppEntry.self, from: JSONSerialization.data(withJSONObject: fields))
    } catch {
        fatalError("the example is not an app the server could describe: \(error)")
    }
}

@Suite("What the Apps place lists")
struct ShelfTests {
    @Test("The reader's apps come first, with what the catalog knows about each, then the rest")
    func installedThenAvailable() {
        let installed = [app("rss", "Feeds", #""installed_version": "1.0.0""#), app("almanac", "Almanac", #""installed_version": "1.0.0""#)]
        let catalog = [
            app("almanac", "Almanac", #""version": "1.2.0", "installed_version": "1.0.0", "update_available": true"#),
            app("rss", "Feeds", #""installed_version": "1.0.0""#),
            app("tide-table", "Tide Table"),
            app("backgammon", "Backgammon"),
        ]
        let shelf = Shelf.arrange(installed: installed, catalog: catalog, query: "")
        #expect(shelf.installed.map(\.id) == ["almanac", "rss"])
        #expect(shelf.available.map(\.id) == ["backgammon", "tide-table"])
        #expect(shelf.updates == ["almanac"])
        #expect(shelf.total == 4)
        #expect(shelf.installed[0].app.version == "1.2.0")
        #expect(shelf.installed[0].app.installedVersion == "1.0.0")
        #expect(shelf.installed[0].app.updateAvailable)
        #expect(shelf.installed[1].app.updateAvailable == false)
    }

    @Test("What an app is for is said in the catalog's words where the catalog has them")
    func catalogSummaryIsPreferred() {
        let installed = [app("rss", "Feeds", #""installed_version": "1.0.0", "summary": "The reader's own words for it.""#), app("vault", "Vault", #""installed_version": "1.0.0", "summary": "Only the reader knows this one.""#)]
        let catalog = [app("rss", "Feeds", #""installed_version": "1.0.0", "summary": "The sites you follow, read as pages.""#)]
        let shelf = Shelf.arrange(installed: installed, catalog: catalog, query: "")
        #expect(shelf.installed.first { $0.id == "rss" }?.app.summary == "The sites you follow, read as pages.")
        #expect(shelf.installed.first { $0.id == "vault" }?.app.summary == "Only the reader knows this one.")
        // The search looks at the words that are shown.
        #expect(Shelf.arrange(installed: installed, catalog: catalog, query: "sites").installed.map(\.id) == ["rss"])
    }

    @Test("With no catalog the reader's own apps are still listed and nothing is called an update")
    func withoutCatalog() {
        let installed = [app("rss", "Feeds", #""installed_version": "1.0.0", "update_available": true"#)]
        let shelf = Shelf.arrange(installed: installed, catalog: nil, query: "")
        #expect(shelf.installed.map(\.id) == ["rss"])
        #expect(shelf.installed[0].app.updateAvailable == false)
        #expect(shelf.installed[0].inCatalog == false)
        #expect(shelf.available.isEmpty)
        #expect(shelf.updates.isEmpty)
        #expect(Shelf.arrange(installed: nil, catalog: nil, query: "") == Shelf(installed: [], available: [], updates: [], total: 0))
    }

    @Test("An update the reader's Cobalt is too old for is not counted among the updates")
    func updateTooNew() {
        let installed = [app("almanac", "Almanac", #""installed_version": "1.0.0""#)]
        let catalog = [app("almanac", "Almanac", #""version": "2.0.0", "update_available": true, "runs_on_this_reader": false, "minimum_cobalt_version": "0.4.0""#)]
        let shelf = Shelf.arrange(installed: installed, catalog: catalog, query: "")
        #expect(shelf.updates.isEmpty)
        #expect(shelf.installed[0].app.runsOnThisReader == false)
        #expect(shelf.installed[0].app.minimumCobaltVersion == "0.4.0")
    }

    @Test("The search narrows both lists by name, id or summary and leaves the counts alone")
    func searching() {
        let installed = [app("rss", "Feeds", #""installed_version": "1.0.0""#)]
        let catalog = [app("rss", "Feeds", #""installed_version": "1.0.0""#), app("tide-table", "Tide Table"), app("backgammon", "Backgammon", #""summary": "A board game.""#)]
        #expect(Shelf.arrange(installed: installed, catalog: catalog, query: "TIDE").available.map(\.id) == ["tide-table"])
        #expect(Shelf.arrange(installed: installed, catalog: catalog, query: "rss").installed.map(\.id) == ["rss"])
        #expect(Shelf.arrange(installed: installed, catalog: catalog, query: "board").available.map(\.id) == ["backgammon"])
        let none = Shelf.arrange(installed: installed, catalog: catalog, query: "zzz")
        #expect(none.installed.isEmpty && none.available.isEmpty)
        #expect(none.total == 3)
    }

    @Test("An app that cannot go on this reader as it stands says which of the two reasons it is")
    func obstacles() {
        let clara = reader(#""free_bytes": 1200000"#)
        #expect(Advice.obstacle(to: app("almanac", "Almanac"), on: clara) == "")
        #expect(Advice.obstacle(to: app("almanac", "Almanac", #""runs_on_this_reader": false, "minimum_cobalt_version": "0.4.0""#), on: clara) == "Needs Cobalt 0.4.0 or newer.")
        #expect(Advice.obstacle(to: app("atlas", "Atlas", #""bytes": 1900412, "fits": false"#), on: clara) == "Needs 1.9 MB; the reader has 1.2 MB free.")
        #expect(Advice.obstacle(to: app("atlas", "Atlas", #""bytes": 1900412, "fits": false"#), on: nil) == "Needs 1.9 MB.")
    }
}

@Suite("What Send to Kobo and its browsers say")
struct SendingTests {
    @Test("A browser's one step is split into what to do, what to pick and what to know")
    func browserSteps() {
        #expect(Advice.browserStep("Chrome: open chrome://extensions, turn on Developer mode, choose Load unpacked and pick\n  /Users/me/.config/kobo/clip/extension", title: "Chrome") == Advice.BrowserStep(
            instruction: "Open chrome://extensions, turn on Developer mode, choose Load unpacked and pick:",
            paths: ["/Users/me/.config/kobo/clip/extension"],
            notes: []
        ))
        let firefox = Advice.browserStep(
            "Firefox: open about:debugging#/runtime/this-firefox, choose Load Temporary Add-on and pick\n  /home/me/.config/kobo/clip/extension/manifest.json\n  Firefox forgets it when it restarts, so load it again after a restart.",
            title: "Firefox"
        )
        #expect(firefox.paths == ["/home/me/.config/kobo/clip/extension/manifest.json"])
        #expect(firefox.notes == ["Firefox forgets it when it restarts, so load it again after a restart."])
        let safari = Advice.browserStep(
            "Safari: right-click a link and choose Services, then Send to Kobo. For the page you are on, select its address and do the same.\n  A full Safari extension needs a signed Mac app, which this is not.",
            title: "Safari"
        )
        #expect(safari.instruction == "Right-click a link and choose Services, then Send to Kobo. For the page you are on, select its address and do the same.")
        #expect(safari.paths.isEmpty)
        #expect(safari.notes == ["A full Safari extension needs a signed Mac app, which this is not."])
        #expect(Advice.browserStep("Edge: open edge://extensions and pick\n  C:\\Users\\me\\.config\\kobo\\clip\\extension", title: "Edge").paths == ["C:\\Users\\me\\.config\\kobo\\clip\\extension"])
        #expect(Advice.browserStep("", title: "Chrome") == Advice.BrowserStep(instruction: "", paths: [], notes: []))
    }

    @Test("A size reads the way a person says it")
    func sizes() {
        #expect(Advice.lastBackup(nil) == "Never")
        #expect(Advice.lastBackup(ReaderBackup(folder: "/b", taken: "not a time", bytes: 1500)) == "1.5 KB")
        #expect(Advice.lastBackup(ReaderBackup(folder: "/b", taken: "2026-12-03T09:15:07Z", bytes: 1500)).hasSuffix(", 1.5 KB"))
        #expect(Advice.fileSize(0) == "0 bytes")
        #expect(Advice.fileSize(999) == "999 bytes")
        #expect(Advice.fileSize(1500) == "1.5 KB")
        #expect(Advice.fileSize(48_300_000) == "48.3 MB")
        #expect(Advice.fileSize(536_870_912) == "537 MB")
        #expect(Advice.fileSize(3_200_000_000) == "3.2 GB")
        #expect(Advice.fileSize(-1) == "")
        #expect(Advice.fileSize(nil) == "")
    }

    @Test("A repair finding that names a kobo command in a terminal points at the window's own button here")
    func repairWords() {
        let absent: RepairFinding = decoded(#"{"kind": "nickelmenu-absent", "text": "NickelMenu is not installed, so there is no menu to start Cobalt from. kobo setup --menu installs it.", "fixable": false}"#)
        #expect(absent.said == "NickelMenu is not installed, so there is no menu to start Cobalt from. Installing Cobalt from here puts it back.")
        #expect(!RepairWords.sentence(kind: "program-incomplete", text: "").contains("kobo "))
        // The rest read as the terminal says them, and so does anything from
        // a command too old to name its findings.
        let entry: RepairFinding = decoded(#"{"kind": "entry-missing", "text": "The Cobalt entry in NickelMenu's folder is missing.", "fixable": true}"#)
        #expect(entry.said == entry.text)
        let old: RepairFinding = decoded(#"{"text": "Something kobo setup --menu fixes.", "fixable": false}"#)
        #expect(old.said == "Something kobo setup --menu fixes.")
        let plan: RepairPlan = decoded(#"{"found": ["a", "b"], "kinds": ["entry-missing", "nickelmenu-absent"], "lines": []}"#)
        #expect(plan.said.first == "a")
        #expect(plan.said.last?.hasSuffix("Installing Cobalt from here puts it back.") == true)
        let older: RepairPlan = decoded(#"{"found": ["a"], "lines": []}"#)
        #expect(older.said == ["a"])
    }

    @Test("A backup's bar follows its last progress line once the total is known")
    func backupProgress() {
        #expect(JobScene.backupFraction("copying Cobalt data from the reader\n") == nil)
        #expect(JobScene.backupFraction("copied 12.3 MB\n") == nil)
        #expect(JobScene.backupFraction("copied 61.5 MB of 246.0 MB\ncopied 123.0 MB of 246.0 MB\n") == 0.5)
        #expect(JobScene.backupFraction("copied 900 bytes of 1.8 kB\n") == 0.5)
        #expect(JobScene.backupFraction("copied 300.0 MB of 246.0 MB\n") == 1)
    }

    @Test("A file that cannot be sent is refused before any of it is, with the reason")
    func uploadRefusals() {
        let limit: Int64 = 536_870_912
        #expect(Advice.uploadRefusal(name: "Winter.cbz", size: 48_300_000, limit: limit) == "")
        #expect(Advice.uploadRefusal(name: "Winter.cbz", size: limit, limit: limit) == "")
        #expect(Advice.uploadRefusal(name: nil, size: 0, limit: limit) == "Choose a file to send.")
        #expect(Advice.uploadRefusal(name: "empty.md", size: 0, limit: limit) == "empty.md is empty. Choose a different file.")
        #expect(Advice.uploadRefusal(name: "Everything.cbz", size: limit + 1, limit: limit) == "Everything.cbz is too large to send here. Use kobo send in Terminal for files over 537 MB.")
        // A server that names no limit is one the app does not second-guess.
        #expect(Advice.uploadRefusal(name: "Everything.cbz", size: limit + 1, limit: nil) == "")
    }

    @Test("Only something that starts as a web address is sent as one")
    func webAddresses() {
        #expect(Advice.webAddress("  https://example.org/a?b=c  ") == ("https://example.org/a?b=c", ""))
        #expect(Advice.webAddress("HTTP://example.org") == ("HTTP://example.org", ""))
        #expect(Advice.webAddress("") == ("", ""))
        for typed in ["example.org", "file:///etc/passwd", "--out=x", "https://a b", "javascript:alert(1)", "https://"] {
            let (address, problem) = Advice.webAddress(typed)
            #expect(address == "", "\(typed)")
            #expect(problem.contains("starts with http:// or https://"), "\(typed)")
        }
    }

    @Test("How long a thing has waited is said in the roughest words that are still true, as the kobo command says it")
    func ages() {
        let now = Date(timeIntervalSince1970: 1_000_000)
        func ago(_ seconds: Int) -> String { Advice.age(since: 1_000_000 - seconds, now: now) }
        #expect(ago(20) == "just now")
        #expect(ago(120) == "2 minutes ago")
        #expect(ago(59 * 60) == "59 minutes ago")
        #expect(ago(3_600) == "1 hour ago")
        #expect(ago(3 * 3_600) == "3 hours ago")
        #expect(ago(23 * 3_600) == "23 hours ago")
        #expect(ago(26 * 3_600) == "1 day ago")
        #expect(ago(3 * 86_400) == "3 days ago")
        // A clock that was set back, and a server that gave no time at all.
        #expect(Advice.age(since: 1_000_050, now: now) == "just now")
        #expect(Advice.age(since: nil, now: now) == "")
    }

    @Test("Under something sent is what it was, where from and when; under something that failed, that it was not sent")
    func sentFacts() throws {
        let now = Date(timeIntervalSince1970: 1_000_000)
        let info = try Wire.decode(SendInfo.self, from: Data(#"""
        {"readers": [], "waiting": [], "history": [
          {"id": "a", "at": 999900, "title": "https://example.org/app", "url": "https://example.org/app", "kind": "article", "outcome": "failed", "note": "No article was found on this page."},
          {"id": "b", "at": 989200, "title": "Tides", "url": "https://example.org/tides", "site": "example.org", "kind": "article", "outcome": "sent"},
          {"id": "c", "at": 913600, "title": "Middlemarch", "kind": "book", "outcome": "sent", "note": "It was already on your Kobo."}
        ]}
        """#.utf8))
        #expect(info.history.count == 3)
        #expect(info.history[0].failed)
        #expect(Advice.sentFacts(info.history[0], now: now) == "Not sent · 2 minutes ago")
        #expect(Advice.sentFacts(info.history[1], now: now) == "Article · example.org · 3 hours ago")
        #expect(info.history[1].url == "https://example.org/tides")
        #expect(Advice.sentFacts(info.history[2], now: now) == "Book · 1 day ago")
        // A server from before the history sends none, and that is no history.
        let older = try Wire.decode(SendInfo.self, from: Data(#"{"readers": [], "waiting": []}"#.utf8))
        #expect(older.history.isEmpty)
    }

    @Test("Under a waiting thing are the facts that tell it from the next one, and only the ones that are known")
    func waitingFacts() {
        let now = Date(timeIntervalSince1970: 1_000_000)
        let article: WaitingItem = decoded(#"{"id": "a", "title": "Tides", "kind": "article", "bytes": 412000, "site": "example.org", "since": 989200}"#)
        #expect(Advice.waitingFacts(article, readers: 1, now: now) == "Article · example.org · 3 hours ago")
        let book: WaitingItem = decoded(#"{"id": "b", "title": "Middlemarch", "file": "Middlemarch.epub", "kind": "book", "bytes": 1240000, "reader": "study", "since": 913600}"#)
        #expect(Advice.waitingFacts(book, readers: 1, now: now) == "EPUB · 1.2 MB · 1 day ago")
        // The reader is named only where there is more than one to tell apart.
        #expect(Advice.waitingFacts(book, readers: 2, now: now) == "EPUB · 1.2 MB · for “study” · 1 day ago")
        let notes: WaitingItem = decoded(#"{"id": "c", "title": "Notes", "file": "Notes.md", "kind": "book", "bytes": 900}"#)
        #expect(Advice.waitingFacts(notes, readers: 1, now: now) == "Document · 900 bytes")
        let missing: WaitingItem = decoded(#"{"title":"Notes","kind":"book","reader_missing":true}"#)
        #expect(Advice.waitingFacts(missing, readers: 1, now: now) == "Document · Reader no longer saved. Pair it again to send.")
        // A list from before things had kinds or sizes still reads.
        let old: WaitingItem = decoded(#"{"title": "Tides", "site": "example.org"}"#)
        #expect(Advice.waitingFacts(old, readers: 1, now: now) == "Article · example.org")
        #expect(old.id == "Tides")
        // A kind this app has not heard of is drawn, as an article, and not left out.
        let newer: WaitingItem = decoded(#"{"id": "d", "title": "A recording", "kind": "audiobook"}"#)
        #expect(newer.kind == .article)
    }

    @Test("Send Now respects the single default reader, a chosen reader and a forgotten reader")
    func sendingWaiting() {
        var info: SendInfo = decoded(#"{"readers":[{"name":"study"}],"waiting":[{"title":"Notes","reader":"study"}]}"#)
        #expect(info.canSendWaiting(to: ""))
        info.readers.append(decoded(#"{"name":"desk"}"#))
        #expect(!info.canSendWaiting(to: "desk"))
        #expect(info.canSendWaiting(to: "study"))
        info.waiting = [decoded(#"{"title":"Notes","reader_missing":true}"#)]
        #expect(!info.canSendWaiting(to: "desk"))
        info.waiting.append(decoded(#"{"title":"News"}"#))
        #expect(info.canSendWaiting(to: "desk"))
        info.readers = []
        #expect(!info.canSendWaiting(to: ""))
    }

    @Test("Files kept for an app are listed by what they are and the app, and say why the reader would not take them")
    func waitingForApps() {
        let now = Date(timeIntervalSince1970: 1_000_000)
        let photos: WaitingItem = decoded(#"{"id": "e", "title": "12 photos for Frame", "file": "12 photos for Frame", "kind": "app", "app": "frame", "bytes": 4200000, "reader": "study", "since": 996400}"#)
        #expect(photos.kind == .app)
        #expect(photos.app == "frame")
        #expect(Advice.waitingFacts(photos, readers: 2, now: now) == "4.2 MB · for “study” · 1 hour ago")
        let scores: WaitingItem = decoded(#"{"id": "f", "title": "Etude.pdf for Music Stand", "kind": "app", "app": "musicstand", "bytes": 900, "refused": "Music Stand is not installed on this reader."}"#)
        #expect(Advice.waitingFacts(scores, readers: 1, now: now) == "900 bytes · Couldn’t send · Music Stand is not installed on this reader")
        let away = "Your Kobo did not answer. It may be asleep or away from Wi-Fi."
        #expect(Advice.keptWaiting("Waiting for your Kobo: 12 photos for Frame (4.2 MB). \(away) It goes over later.\n")
            == "Queued until your Kobo reconnects · 12 photos for Frame (4.2 MB)")
        #expect(Advice.keptName("Waiting for your Kobo: 2 photos to take off Frame. \(away) It goes over later.\n") == "2 photos to take off Frame")
    }

    @Test("A change kept for a reader that did not answer has nothing new to show of the reader")
    func keptChange() throws {
        let kept = try Wire.decode(Changed<FrameShelf>.self, from: Data(#"{"said": "Waiting for your Kobo: 1 photo to take off Frame.", "now": null, "kept": true}"#.utf8))
        #expect(kept.kept)
        #expect(kept.now == nil)
        let done = try Wire.decode(Changed<FrameShelf>.self, from: Data(#"{"said": "Removed photo photo-a from Frame.", "now": {"photos": []}}"#.utf8))
        #expect(!done.kept)
        #expect(done.now?.photos.isEmpty == true)
    }

    @Test("When the reader was last reached names the reader only when there is more than one")
    func lastReached() {
        let now = Date(timeIntervalSince1970: 1_000_000)
        let reached: Reached = decoded(#"{"reader": "libra", "at": 982000}"#)
        #expect(Advice.lastReached(reached, readers: 1, now: now) == "Last reached 5 hours ago")
        #expect(Advice.lastReached(reached, readers: 2, now: now) == "“libra” last reached 5 hours ago")
    }

    @Test("A send that ended with the thing kept says what waits and why, without the terminal's advice")
    func keptWaiting() {
        let goes = "It goes over when the reader is next on Wi-Fi, if background sending is on or Cobalt is open, and at once with kobo queue send."
        let away = "Your Kobo did not answer. It may be asleep or away from Wi-Fi."
        #expect(Advice.keptWaiting("preparing Middlemarch.epub for Books\nWaiting for your Kobo: Middlemarch.epub (1.2 MB). \(away) \(goes)\n")
            == "Queued until your Kobo reconnects · Middlemarch.epub (1.2 MB)")
        #expect(Advice.keptWaiting("Waiting for your Kobo: Mr. Fox and the U.S. Mail. \(away) \(goes)\n")
            == "Queued until your Kobo reconnects · Mr. Fox and the U.S. Mail")
        #expect(Advice.keptWaiting("Waiting for your Kobo: Tides.epub (1 KB). \(goes)\n") == "Queued for your Kobo · Tides.epub (1 KB)")
        #expect(Advice.keptWaiting("Waiting for your Kobo: Tides. No reader is saved on this computer yet. Run kobo setup with the reader plugged in. \(goes)\n")
            == "Set up a Kobo to send this item · Tides")
        #expect(Advice.keptWaiting("Tides.epub is already waiting for your Kobo. \(goes)\n") == "Tides.epub is already in the queue.")
        // Anything that went is not a thing that waits.
        #expect(Advice.keptWaiting("Sent Tides.epub to Books on \"kobo\".\n") == nil)
        #expect(Advice.keptWaiting("Landed on your Kobo: Tides (2 pictures, 412 KB).\n") == nil)
        #expect(Advice.keptWaiting("") == nil)
    }

    @Test("A note that something waits goes once the queue has sent it, and stays while it still waits or the history does not have it")
    func keptAndSinceSent() {
        let said = "Waiting for your Kobo: The Singularity. Your Kobo did not answer. It may be asleep or away from Wi-Fi.\n"
        let began = Date(timeIntervalSince1970: 1_000)
        let waiting: [WaitingItem] = decoded(#"[{"id": "a1", "title": "The Singularity", "kind": "article"}]"#)
        let sentAfter: [SentItem] = decoded(#"[{"id": "s1", "at": 1060, "title": "The Singularity", "kind": "article", "outcome": "sent"}]"#)
        let sentBefore: [SentItem] = decoded(#"[{"id": "s0", "at": 900, "title": "The Singularity", "kind": "article", "outcome": "sent"}]"#)
        let failed: [SentItem] = decoded(#"[{"id": "s2", "at": 1060, "title": "The Singularity", "kind": "article", "outcome": "failed"}]"#)
        #expect(Advice.keptName(said) == "The Singularity")
        #expect(Advice.keptAndSinceSent(said, began: began, waiting: [], history: sentAfter))
        // Still in the queue, or never sent since: the note holds.
        #expect(!Advice.keptAndSinceSent(said, began: began, waiting: waiting, history: sentAfter))
        #expect(!Advice.keptAndSinceSent(said, began: began, waiting: [], history: sentBefore))
        #expect(!Advice.keptAndSinceSent(said, began: began, waiting: [], history: failed))
        // A file is named with its size; the history names it without.
        let file = "Waiting for your Kobo: Tides.epub (1 KB). It goes over when the reader is next on Wi-Fi.\n"
        let fileSent: [SentItem] = decoded(#"[{"id": "s3", "at": 1060, "title": "Tides.epub", "kind": "book", "outcome": "sent"}]"#)
        #expect(Advice.keptAndSinceSent(file, began: began, waiting: [], history: fileSent))
        // A send that went at once left nothing waiting to clear.
        #expect(!Advice.keptAndSinceSent("Sent Tides.epub to Books on \"kobo\".\n", began: began, waiting: [], history: fileSent))
    }

    @Test("A window that opens mid-job picks up the one still running in a place and nothing that has finished")
    func runningJobs() {
        let jobs: [JobSummary] = decoded("""
        [{"id": 1, "kind": "reader", "title": "Installing Cobalt", "running": false, "ok": true},
         {"id": 2, "kind": "send", "title": "Sending Winter.cbz", "running": true, "ok": null},
         {"id": 3, "kind": "reader", "title": "Installing apps", "running": true, "ok": null}]
        """)
        #expect(Advice.runningJob(jobs, kind: .reader)?.id == 3)
        #expect(Advice.runningJob(jobs, kind: .send)?.id == 2)
        #expect(Advice.runningJob(Array(jobs.prefix(1)), kind: .reader) == nil)
        #expect(Advice.runningJob([], kind: .reader) == nil)
    }

    @Test("The window has three places, opens on Reader, and an unknown name is Reader too")
    func places() {
        #expect(Place.allCases.map(\.rawValue) == ["reader", "apps", "send"])
        #expect(Place.allCases.map(\.title) == ["Reader", "Apps", "Send to Kobo"])
        #expect(Place(named: "") == .reader)
        #expect(Place(named: "apps") == .apps)
        #expect(Place(named: "send") == .send)
        #expect(Place(named: "settings") == .reader)
        #expect(Place(named: nil) == .reader)
    }

    @Test("A window last left on the place that set up browsers opens on Send, where they are listed now")
    func theBrowserPlaceMoved() {
        #expect(Place(named: "browser") == .send)
    }
}

@Suite("What the window says around a place")
struct ChromeTests {
    let clara = readerWithCobalt("0.3.37", "current", #""saved_as": "kobo""#)
    let libra = reader(volume: "/Volumes/KOBOeReader 1", model: "Kobo Libra 2")
    let noon = Date(timeIntervalSince1970: 1_795_176_000)

    @Test("The sidebar calls the reader by its model while one is chosen and Reader otherwise")
    func namingTheReader() {
        #expect(Chrome.readerTitle(.one(clara, among: [])) == "Kobo Clara BW")
        #expect(Chrome.readerTitle(.none) == "Reader")
        #expect(Chrome.readerTitle(.several([clara, libra])) == "Reader")
    }

    @Test("The line under the title says what the reader has, which reader apps are for, and when a send last arrived")
    func subtitles() {
        let plugged = state(#""readers": []"#)
        let send: SendInfo = decoded(#"{"readers": [{"name": "kobo"}], "waiting": [], "reached": {"reader": "kobo", "at": 1795003200}}"#)
        func line(_ place: Place, _ chosen: Chosen, connected: Bool = true, send: SendInfo? = nil) -> String {
            Chrome.subtitle(for: place, connected: connected, state: plugged, chosen: chosen, send: send, now: noon)
        }
        #expect(line(.reader, .one(clara, among: [])) == "Cobalt 0.3.37")
        #expect(line(.reader, .one(libra, among: [])) == "Cobalt not installed")
        #expect(line(.reader, .one(reader(#""cobalt_problem": "It does not say which release it is.""#), among: [])) == "Cobalt damaged")
        #expect(line(.reader, .none) == "")
        #expect(line(.reader, .several([clara, libra])) == "")
        #expect(line(.apps, .one(clara, among: [])) == "Kobo Clara BW")
        #expect(line(.apps, .none) == "Browse only")
        #expect(Chrome.subtitle(for: .apps, connected: true, state: plugged, chosen: .none, send: send, now: noon, wifiReader: "Clara") == "Clara · Wi-Fi")
        #expect(Chrome.subtitle(for: .apps, connected: true, state: plugged, chosen: .none, send: nil, now: noon, scanning: true) == "Looking for readers…")
        #expect(Chrome.subtitle(for: .send, connected: true, state: plugged, chosen: .none, send: send, now: noon, wifiReader: "kobo") == "Connected via Wi-Fi")
        #expect(Chrome.subtitle(for: .apps, connected: true, state: plugged, chosen: .none, send: nil, now: noon, wifiReader: "Clara", route: .cable) == "Clara · USB")
        #expect(Chrome.subtitle(for: .apps, connected: true, state: plugged, chosen: .none, send: nil, now: noon, wifiReader: "Clara", route: .tailscale) == "Clara · Tailscale")
        #expect(Chrome.subtitle(for: .send, connected: true, state: plugged, chosen: .none, send: send, now: noon, wifiReader: "kobo", route: .cable) == "Connected via USB")
        #expect(Chrome.subtitle(for: .send, connected: true, state: plugged, chosen: .none, send: send, now: noon, wifiReader: "study") == "Last reached 2 days ago")
        #expect(line(.send, .none, send: send) == "Last reached 2 days ago")
        #expect(line(.send, .none) == "")
        // With no server there is nothing known to say.
        #expect(line(.reader, .none, connected: false) == "")
        #expect(Chrome.subtitle(for: .reader, connected: true, state: nil, chosen: .none, send: nil, now: noon) == "")
    }

    @Test("A transfer receipt leaves progress and batch contents in the log")
    func deliverySummary() {
        #expect(Advice.deliverySummary("Using your saved reader.\npreparing Winter.cbz\nSent Winter.cbz to Panels.\n") == "Sent Winter.cbz to Panels.")
        #expect(Advice.deliverySummary("Landed on your Kobo: 2 books.\n  Winter\n  Spring\n") == "Landed on your Kobo: 2 books.")
        #expect(Advice.deliverySummary("") == "Transfer complete.")
    }

    @Test("A plugged-in reader is said to be connected, with the name this computer sends to it by")
    func connection() {
        #expect(Chrome.connection(of: clara) == "Connected · Saved as “kobo”")
        #expect(Chrome.connection(of: libra) == "Connected")
    }

    @Test("What is waiting is headed by the reader it waits for, and the name every first reader gets is not treated as a name")
    func waitingHeading() {
        func saved(_ names: [String]) -> [SavedReader] {
            names.map { decoded(#"{"name": "\#($0)"}"#) }
        }
        #expect(Chrome.waitingHeading(readers: saved(["kobo"]), chosen: "kobo") == "Waiting for Your Kobo")
        #expect(Chrome.waitingHeading(readers: saved(["study"]), chosen: "study") == "Waiting for “study”")
        #expect(Chrome.waitingHeading(readers: saved(["kobo", "study"]), chosen: "study") == "Waiting")
        #expect(Chrome.waitingHeading(readers: [], chosen: "") == "Waiting for a Reader")
    }

    @Test("A browser that still wants a folder picked in its own window is not called set up")
    func browserStates() {
        func browser(_ setUp: Bool, _ step: String = "") -> Browser {
            let fields: [String: Any] = ["id": "chrome", "title": "Chrome", "set_up": setUp, "step": step]
            let json = (try? JSONSerialization.data(withJSONObject: fields)) ?? Data()
            return decoded(String(decoding: json, as: UTF8.self))
        }
        #expect(Chrome.browserState(browser(false)) == "Not set up")
        #expect(Chrome.browserState(browser(true)) == "Set up")
        #expect(Chrome.browserState(browser(true, "Chrome: open chrome://extensions and pick\n  /Users/me/.config/kobo/clip/extension")) == "One step left")
        // Safari's step is how to use it, with nothing left to do.
        #expect(Chrome.browserState(browser(true, "Chrome: right-click a link and choose Services.\n  A full extension needs a signed app.")) == "Set up")
    }

    @Test("A browser whose extension has reached the kobo command is set up, and an older server never says so")
    func contactedBrowsers() {
        let step = "Chrome: open chrome://extensions and pick\n  /Users/me/.config/kobo/clip/extension"
        func browser(_ fields: [String: Any]) -> Browser {
            let base: [String: Any] = ["id": "chrome", "title": "Chrome", "step": step]
            let all = base.merging(fields) { $1 }
            let json = (try? JSONSerialization.data(withJSONObject: all)) ?? Data()
            return decoded(String(decoding: json, as: UTF8.self))
        }
        #expect(Chrome.browserState(browser(["set_up": true, "contacted": true])) == "Set up")
        #expect(Chrome.browserState(browser(["set_up": true, "contacted": false])) == "One step left")
        #expect(browser(["set_up": true]).contacted == false)
        #expect(Chrome.browserState(browser(["set_up": false, "contacted": true])) == "Not set up")
    }

    @Test("Each browser the server names has an application to take its icon from, and a new one has none")
    func browserIcons() {
        for id in ["chrome", "edge", "brave", "chromium", "firefox", "safari"] {
            #expect(Chrome.browserBundle(id) != nil)
        }
        #expect(Chrome.browserBundle("safari") == "com.apple.Safari")
        #expect(Chrome.browserBundle("lynx") == nil)
    }
}

@Test("Adding a reader waits through an eject, even when Finder reuses the mount point")
func addReaderAfterEject() {
    let clara = reader()
    var arrival = ReaderArrival([clara])
    let unchanged = arrival.arrived([clara])
    let ejected = arrival.arrived([])
    let replaced = arrival.arrived([reader(model: "Kobo Libra 2")])
    #expect(!unchanged)
    #expect(!ejected)
    #expect(replaced)
}

@Test("An additional mount is detected without picking an install target")
func addAnotherReader() {
    let first = reader()
    let second = reader(volume: "/Volumes/KOBOeReader 1")
    var arrival = ReaderArrival([first])
    let added = arrival.arrived([first, second])
    #expect(added)
    #expect(Advice.chosen(among: [first, second], volume: nil) == .several([first, second]))
}
