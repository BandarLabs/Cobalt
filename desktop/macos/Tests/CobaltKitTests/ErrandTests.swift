import Foundation
import Testing
@testable import CobaltKit

/// The state of a computer whose Cobalt the installer put there.
private func installedJSON(_ version: String = "0.3.37", running: Bool = true, readers: String = "", jobs: String = "") -> String {
    stateJSON(readers: readers, jobs: jobs)
        .replacingOccurrences(of: #""upload_limit": 536870912"#, with: #""upload_limit": 536870912, "update": {"channel": "stable", "installed": "\#(version)", "app": "/hosts/\#(version)/Cobalt.app", "running": \#(running)}"#)
}

private func saved(_ names: [String]) -> String {
    #"{"readers": [\#(names.map { #"{"name": "\#($0)", "paired": true}"# }.joined(separator: ", "))], "waiting": []}"#
}

private func body(_ asked: StandIn.Asked?) -> [String: String] {
    (try? JSONSerialization.jsonObject(with: asked?.body ?? Data()) as? [String: String]) ?? [:]
}

@MainActor
@Suite("Updating this computer and checking a saved reader")
struct ErrandTests {
    @Test("An update is asked for before it is run, and one that finds nothing newer says the release is current")
    func updateFindsNothing() async {
        let board = Board([
            "GET /api/state": .json(200, installedJSON()),
            "POST /api/update": .json(200, #"{"job": 12}"#),
            "GET /api/job": .json(200, jobJSON(id: 12, title: "Updating Cobalt on this computer", running: false, ok: "true", text: "kobo 0.3.37 is already current on the stable channel.\n", next: 54, kind: "computer", volume: nil)),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage, place: .send)
        await store.start()
        store.open(errand: .update)
        // Opening it goes to the place it is shown in and starts nothing.
        #expect(store.place == .reader)
        #expect(!stage.asked.contains { $0.method == "POST" })
        var scene = ErrandScene.scene(for: store.errand, computer: store.computer, now: Date())
        #expect(scene.phase == .asking)
        #expect(scene.verb == "Update")

        await store.startErrand()
        #expect(store.errand.job?.kind == .computer)
        scene = ErrandScene.scene(for: store.errand, computer: store.computer, now: Date())
        #expect(scene.phase == .done)
        #expect(scene.heading == "Cobalt 0.3.37 is current on the stable channel.")
        #expect(scene.newer == nil)
        #expect(store.newerInstalled == nil)
        store.closeErrand()
        #expect(store.errand.open == nil)
    }

    @Test("An update that installed a newer release offers to open it, in the errand and then in every place")
    func updateInstallsNewer() async {
        let board = Board([
            "GET /api/state": .json(200, installedJSON()),
            "POST /api/update": .json(200, #"{"job": 12}"#),
        ])
        board.inTurn("GET /api/job", [
            .json(200, jobJSON(id: 12, title: "Updating Cobalt on this computer", running: true, text: "Update kobo to 0.3.38 (stable)\n", next: 31, kind: "computer", volume: nil)),
            .json(200, jobJSON(id: 12, title: "Updating Cobalt on this computer", running: false, ok: "true", text: "Updated kobo to 0.3.38 (stable) at /Users/owner/.local/bin/kobo.\n", next: 96, kind: "computer", volume: nil)),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let clock = Clock()
        let store = companion(stage, clock: clock)
        await store.start()
        store.open(errand: .update)
        await store.startErrand()
        clock.pass(9)
        var scene = ErrandScene.scene(for: store.errand, computer: store.computer, now: clock.now)
        #expect(scene.phase == .running)
        #expect(scene.elapsed == "9 s")
        #expect(store.running.map(\.id) == [12])
        // An errand in hand is not closed, or replaced by another, under
        // the owner.
        store.closeErrand()
        store.open(errand: .check)
        #expect(store.errand.open == .update)
        #expect(store.quitQuestion?.title == "Updating Cobalt on this computer is still running.")

        // The installer has selected the new release by the time the job
        // ends, and the state read as it ends is what says so.
        board["GET /api/state"] = .json(200, installedJSON("0.3.38", running: false))
        await store.tick()
        scene = ErrandScene.scene(for: store.errand, computer: store.computer, now: clock.now)
        #expect(scene.phase == .done)
        #expect(scene.heading == "Cobalt 0.3.38 is installed.")
        #expect(scene.newer?.app == "/hosts/0.3.38/Cobalt.app")
        store.closeErrand()
        #expect(store.newerInstalled?.installed == "0.3.38")
    }

    @Test("An update that fails gives the server's reason, keeps what was said, and can be run again")
    func updateFails() async {
        let failed = jobJSON(id: 12, title: "Updating Cobalt on this computer", running: false, ok: "false", text: "kobo installer: cannot download the release manifest\nkobo: host update exited with exit status: 1\n", next: 99, kind: "computer", volume: nil)
            .replacingOccurrences(of: #""code": 1"#, with: #""code": 1, "reason": "The update could not be downloaded. Check this computer's internet connection and try again.""#)
        let board = Board([
            "GET /api/state": .json(200, installedJSON()),
            "POST /api/update": .json(200, #"{"job": 12}"#),
            "GET /api/job": .json(200, failed),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        store.open(errand: .update)
        await store.startErrand()
        let scene = ErrandScene.scene(for: store.errand, computer: store.computer, now: Date())
        #expect(scene.phase == .failed)
        #expect(scene.heading == "Update failed")
        #expect(scene.reason.hasPrefix("The update could not be downloaded."))
        #expect(!scene.said.isEmpty)
        await store.startErrand()
        #expect(stage.asked.filter { $0.route == "POST /api/update" }.count == 2)
    }

    @Test("An errand whose request is still out is not closed or replaced, so its job finds the desk it was started from")
    func requestOut() async {
        let board = Board([
            "GET /api/state": .json(200, installedJSON()),
            "POST /api/update": .silence,
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        store.open(errand: .update)
        let asking = Task { await store.startErrand() }
        while !store.errand.starting { await Task.yield() }
        store.closeErrand()
        store.open(errand: .check)
        #expect(store.errand.open == .update)
        #expect(store.errand.starting)
        asking.cancel()
    }

    @Test("An update the server will not start says why and stays on the question")
    func updateRefused() async {
        let board = Board([
            "GET /api/state": .json(200, installedJSON()),
            "POST /api/update": .json(409, #"{"error": "Cobalt 0.3.38 is already installed on this computer. Close this window and open Cobalt again to use it.", "kind": "refused"}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        store.open(errand: .update)
        await store.startErrand()
        #expect(store.errand.job == nil)
        #expect(store.errand.problem.hasPrefix("Cobalt 0.3.38 is already installed"))
        #expect(ErrandScene.scene(for: store.errand, computer: store.computer, now: Date()).phase == .asking)
    }

    @Test("A reader is checked by the name chosen for sends, and one that answers is said to have answered")
    func checkAnswers() async {
        let board = Board([
            "GET /api/state": .json(200, stateJSON()),
            "GET /api/send": .json(200, saved(["kobo", "study"])),
            "POST /api/reader/check": .json(200, #"{"job": 14}"#),
            "GET /api/job": .json(200, jobJSON(id: 14, title: "Checking the reader", running: false, ok: "true", text: "device 192.168.1.23 reachable after 0s and 1 probe(s)\n", next: 54, kind: "send", volume: nil)),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        await store.loadSend()
        store.sendTo(reader: "study")
        store.open(errand: .check)
        await store.startErrand()
        #expect(body(stage.asked.last { $0.route == "POST /api/reader/check" }) == ["reader": "study"])
        let scene = ErrandScene.scene(for: store.errand, computer: store.computer, now: Date())
        #expect(scene.phase == .done)
        #expect(scene.heading == "The reader answered.")
        #expect(scene.said == [.paragraph("device 192.168.1.23 reachable after 0s and 1 probe(s)")])
    }

    @Test("A reader that stays silent is said to be silent, and a retry the server refuses says why beside it")
    func checkSilent() async {
        let silent = jobJSON(id: 14, title: "Checking the reader", running: false, ok: "false", text: "kobo: device 192.168.1.23 did not answer within 20s; wake it and try again\n", next: 80, kind: "send", volume: nil)
            .replacingOccurrences(of: #""code": 1"#, with: #""code": 1, "reason": "Couldn’t reach your Kobo. Wake it and check that both devices are on the same Wi-Fi network.""#)
        let board = Board([
            "GET /api/state": .json(200, stateJSON()),
            "GET /api/send": .json(200, saved(["kobo"])),
            "POST /api/reader/check": .json(200, #"{"job": 14}"#),
            "GET /api/job": .json(200, silent),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        store.open(errand: .check)
        await store.startErrand()
        // With one reader saved none is named: the server means the one.
        #expect(body(stage.asked.last { $0.route == "POST /api/reader/check" }).isEmpty)
        var scene = ErrandScene.scene(for: store.errand, computer: store.computer, now: Date())
        #expect(scene.phase == .failed)
        #expect(scene.heading == "Couldn’t reach your Kobo.")
        #expect(scene.reason.hasPrefix("Couldn’t reach your Kobo. Wake it"))

        board["POST /api/reader/check"] = .json(409, #"{"error": "Sending Winter.cbz has not finished yet. Wait for it, then try again.", "kind": "busy"}"#)
        await store.startErrand()
        scene = ErrandScene.scene(for: store.errand, computer: store.computer, now: Date())
        #expect(scene.phase == .failed)
        #expect(store.errand.problem.hasPrefix("Sending Winter.cbz has not finished yet."))
    }

    @Test("A check or an update found running when the window opens is followed, and an account being connected is left to finish")
    func resumed() async {
        func summary(_ id: Int, _ title: String, _ kind: String) -> String {
            #"{"id": \#(id), "kind": "\#(kind)", "title": "\#(title)", "running": true, "ok": null, "volume": null}"#
        }
        for (jobs, expected) in [
            (summary(4, "Checking the reader", "send"), Errand.check),
            (summary(5, "Updating Cobalt on this computer", "computer"), Errand.update),
        ] {
            let stage = StandIn.stage(Board(["GET /api/state": .json(200, stateJSON(jobs: jobs))]).script)
            defer { stage.close() }
            let store = companion(stage)
            await store.start()
            #expect(store.errand.open == expected)
            #expect(store.errand.job?.running == true)
            #expect(store.send.job == nil)
        }
        let stage = StandIn.stage(Board(["GET /api/state": .json(200, stateJSON(jobs: summary(6, "Connecting Home Panel", "send")))]).script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        #expect(store.errand.open == nil)
        #expect(store.send.job == nil)
        #expect(store.connecting == nil)
    }

    @Test("A reader that is ahead of this computer is pointed at the update only where the window can run it")
    func aheadReader() async throws {
        let ahead = readerJSON(standing: "ahead", cobalt: "0.4.0")
        for (state, expected) in [
            (installedJSON(readers: ahead), "Update Cobalt on this Mac first."),
            (stateJSON(readers: ahead), "Run kobo update in Terminal first."),
            (installedJSON("0.3.38", running: false, readers: ahead), "Run kobo update in Terminal first."),
        ] {
            let decoded = try Wire.decode(ServerState.self, from: Data(state.utf8))
            let advice = Advice.standing(of: decoded.readers[0], on: decoded.computer)
            #expect(advice.reason.hasSuffix(expected))
            #expect(advice.primary == nil)
        }
    }
}

@MainActor
@Suite("Connecting an account from an app's page")
struct ConnectTests {
    private static let store = #"{"groups": [{"id": "home", "title": "Home", "apps": ["homepanel"]}], "apps": {"homepanel": {"id": "homepanel", "title": "Home Panel", "summary": "See and switch the things in your home.", "version": "1.0.0", "setup": [{"text": "Connect it.", "command": "kobo connect homepanel", "link": null}], "account": {"service": "Home Assistant", "asks_server": true, "server_example": "https://homeassistant.example:8123", "asks_username": false, "hint": "Create a long-lived access token on your Home Assistant profile page."}, "shots": []}}}"#

    @Test("The store says what an account app's form asks for, and an app without an account has no form")
    func form() async {
        let stage = StandIn.stage(Board(["GET /api/state": .json(200, stateJSON()), "GET /api/store": .json(200, Self.store)]).script)
        defer { stage.close() }
        let store = companion(stage, place: .apps)
        await store.start()
        await store.loadStore()
        let entry = store.storefront.entry("homepanel")
        #expect(entry?.account?.service == "Home Assistant")
        #expect(entry?.account?.asksServer == true)
        #expect(entry?.account?.asksUsername == false)
        #expect(entry?.account?.serverExample == "https://homeassistant.example:8123")
    }

    @Test("What is typed goes to the server trimmed, in one request, and the form is not followed until the server takes it")
    func connects() async {
        let board = Board([
            "GET /api/state": .json(200, stateJSON()),
            "GET /api/store": .json(200, Self.store),
            "POST /api/apps/connect": .json(400, #"{"error": "ha.example?x is not an address Cobalt can use.", "kind": "bad_request"}"#),
        ])
        board.inTurn("GET /api/job", [
            .json(200, jobJSON(id: 13, title: "Connecting Home Panel", running: true, next: 0, kind: "send", volume: nil)),
            .json(200, jobJSON(id: 13, title: "Connecting Home Panel", running: false, ok: "true", text: "Connected Home Panel to Home Assistant at https://ha.example on 192.168.1.23.\n", next: 78, kind: "send", volume: nil)),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage, place: .apps)
        await store.start()
        await store.loadStore()
        store.open(app: "homepanel")
        store.openConnect(app: "homepanel")
        await store.connect(server: "ha.example?x", username: "", token: "secret")
        #expect(store.connecting?.job == nil)
        #expect(store.connecting?.problem == "ha.example?x is not an address Cobalt can use.")

        board["POST /api/apps/connect"] = .json(200, #"{"job": 13}"#)
        await store.connect(server: "  https://ha.example \n", username: "", token: " secret ")
        #expect(body(stage.asked.last { $0.route == "POST /api/apps/connect" }) == ["app": "homepanel", "server": "https://ha.example", "token": "secret"])
        #expect(store.connecting?.problem == "")
        #expect(store.connecting?.job?.title == "Connecting Home Panel")
        #expect(store.connecting?.job?.running == true)
        // A page left while its account is being connected still shows
        // how that went when it is opened again.
        store.closeApp()
        #expect(store.connecting != nil)
        await store.tick()
        #expect(store.connecting?.job?.ok == true)
        store.closeConnect()
        #expect(store.connecting == nil)
    }

    @Test("A form whose request is still out stays, whether Cancel is pressed or the page is left")
    func requestOut() async {
        let board = Board([
            "GET /api/state": .json(200, stateJSON()),
            "GET /api/store": .json(200, Self.store),
            "POST /api/apps/connect": .silence,
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage, place: .apps)
        await store.start()
        await store.loadStore()
        store.open(app: "homepanel")
        store.openConnect(app: "homepanel")
        let asking = Task { await store.connect(server: "https://ha.example", username: "", token: "secret") }
        while store.connecting?.starting != true { await Task.yield() }
        store.closeConnect()
        store.closeApp()
        #expect(store.connecting?.app == "homepanel")
        asking.cancel()
    }

    @Test("A token the service refuses leaves the form open with the command's sentence")
    func refusedByTheService() async {
        let board = Board([
            "GET /api/state": .json(200, stateJSON()),
            "GET /api/store": .json(200, Self.store),
            "POST /api/apps/connect": .json(200, #"{"job": 13}"#),
            "GET /api/job": .json(200, jobJSON(id: 13, title: "Connecting Home Panel", running: false, ok: "false", text: "kobo: Home Assistant at https://ha.example did not accept the token. It may be mistyped, expired or revoked. Nothing was installed.\n", next: 130, kind: "send", volume: nil)),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage, place: .apps)
        await store.start()
        await store.loadStore()
        store.openConnect(app: "homepanel")
        await store.connect(server: "https://ha.example", username: "", token: "wrong")
        #expect(store.connecting?.job?.failed == true)
        #expect(store.connecting?.job?.whyFailed == "Home Assistant at https://ha.example did not accept the token. It may be mistyped, expired or revoked. Nothing was installed.")
        // Nothing the record keeps holds what was typed into the form.
        #expect(!String(describing: store.connecting).contains("wrong"))
    }
}

@MainActor
@Suite("The dictionaries on the reader that is plugged in")
struct DictionaryTests {
    private static let priberam = #"{"name": "Priberam", "language": "pt-BR", "files": 1, "bytes": 6120000, "unloaded": 0}"#
    private static let webster = #"{"name": "Webster's 1913", "language": "en", "files": 4, "bytes": 27400000, "unloaded": 0}"#

    private static func held(_ dictionaries: [String]) -> String {
        #"{"dictionaries": [\#(dictionaries.joined(separator: ", "))], "files": \#(dictionaries.count), "bytes": 6120000, "most_files": 32, "most_bytes": 67108864}"#
    }

    private static func file(_ name: String) -> URL {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("cobalt-dictionary-tests-\(name)")
        try? Data("apple\ta fruit\n".utf8).write(to: url)
        return url
    }

    /// What a request carried, whatever kinds of value it held.
    private func fields(of asked: StandIn.Asked?) -> [String: Any] {
        ((try? JSONSerialization.jsonObject(with: asked?.body ?? Data())) as? [String: Any]) ?? [:]
    }

    @Test("A saved Kobo found on Wi-Fi is asked for its dictionaries by name once its settings are open, and changed by name")
    func ofASavedKobo() async {
        let saved = #""saved": [{"name": "clara", "volume": null}, {"name": "study", "volume": null}]"#
        let found = #"{"found": [{"name": "clara", "address": "192.168.1.23", "moved_from": null}, {"name": "study", "address": null, "moved_from": null}], "saved": [{"name": "clara", "volume": null}, {"name": "study", "volume": null}]}"#
        let board = Board([
            "GET /api/state": .json(200, stateJSON(more: saved)),
            "POST /api/readers/find": .json(200, found),
            "GET /api/dictionaries": .json(200, Self.held([Self.priberam])),
            "POST /api/dictionaries/remove": .json(200, Self.held([])),
            "POST /api/dictionaries/file": .json(200, #"{"upload": 4, "name": "webster.tsv", "bytes": 14}"#),
            "POST /api/dictionaries/install": .json(200, #"{"job": 41}"#),
            "GET /api/job": .json(200, #"{"id": 41, "title": "Installing a dictionary", "kind": "reader", "running": false, "ok": true, "text": "", "volume": null}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        await store.lookForSavedReaders()

        // A Kobo that did not answer is not asked: its Cobalt is not there
        // to say.
        store.sendTo(reader: "study")
        await store.loadDictionaries()
        #expect(store.dictionaryTarget == nil)
        #expect(!stage.asked.contains { $0.path == "/api/dictionaries" })

        store.sendTo(reader: "clara")
        await store.loadDictionaries()
        #expect(store.dictionaryTarget == .wifi("clara"))
        #expect(stage.asked.last?.query == ["reader": "clara"])
        #expect(store.dictionary.held?.dictionaries.map(\.name) == ["Priberam"])

        await store.removeDictionary(named: "Priberam", on: store.dictionaryPin)
        #expect(stage.asked.last?.route == "POST /api/dictionaries/remove")
        let removal = fields(of: stage.asked.last)
        #expect(removal["reader"] as? String == "clara")
        #expect(removal["volume"] == nil)
        #expect(store.dictionary.held?.dictionaries.isEmpty == true)

        await store.addDictionary(file: Self.file("webster.tsv"), on: store.dictionaryPin)
        let install = stage.asked.last { $0.route == "POST /api/dictionaries/install" }
        #expect(fields(of: install)["reader"] as? String == "clara")
        #expect(fields(of: install)["volume"] == nil)
        #expect(store.dictionary.job?.volume == nil)

        // Another Kobo's settings are another list.
        store.sendTo(reader: "study")
        await store.loadDictionaries()
        #expect(store.dictionary.held == nil)
    }

    /// A saved Kobo whose settings are open, with Priberam listed, and a
    /// board on which a reader can be plugged in part way through.
    private static let saved = #""saved": [{"name": "clara", "volume": null}, {"name": "study", "volume": null}]"#

    private func savedKoboWithPriberam(_ more: [String: StandIn.Reply] = [:]) async -> (Board, StandIn.Stage, Companion) {
        let saved = Self.saved
        let found = #"{"found": [{"name": "clara", "address": "192.168.1.23", "moved_from": null}, {"name": "study", "address": null, "moved_from": null}], "saved": [{"name": "clara", "volume": null}, {"name": "study", "volume": null}]}"#
        let board = Board([
            "GET /api/state": .json(200, stateJSON(more: saved)),
            "POST /api/readers/find": .json(200, found),
            "GET /api/dictionaries": .json(200, Self.held([Self.priberam])),
            "POST /api/dictionaries/remove": .json(200, Self.held([])),
            "POST /api/dictionaries/file": .json(200, #"{"upload": 4, "name": "webster.tsv", "bytes": 14}"#),
            "POST /api/dictionaries/install": .json(200, #"{"job": 41}"#),
        ].merging(more) { $1 })
        let stage = StandIn.stage(board.script)
        let store = companion(stage)
        await store.start()
        await store.lookForSavedReaders()
        store.sendTo(reader: "clara")
        await store.loadDictionaries()
        return (board, stage, store)
    }

    @Test("A removal confirmed for a saved Kobo is not carried out on a reader plugged in while the question was open")
    func removalKeepsItsReader() async {
        let (board, stage, store) = await savedKoboWithPriberam()
        defer { stage.close() }
        #expect(store.dictionaryTarget == .wifi("clara"))
        let pin = store.dictionaryPin

        // The refresh behind the open question finds a reader on the cable,
        // which the dictionaries then follow.
        board["GET /api/state"] = .json(200, stateJSON(readers: readerJSON(standing: "current", cobalt: "0.3.37"), more: Self.saved))
        await store.refresh()
        #expect(store.appsReader?.volume == "/Volumes/KOBOeReader")

        await store.removeDictionary(named: "Priberam", on: pin)
        #expect(!stage.asked.contains { $0.route == "POST /api/dictionaries/remove" })
        #expect(store.dictionary.refusal == "Nothing was removed: the reader changed while the question was open.")
    }

    @Test("A dictionary chosen for a saved Kobo is not installed on a reader plugged in while the file was being chosen")
    func installKeepsItsReader() async {
        let (board, stage, store) = await savedKoboWithPriberam()
        defer { stage.close() }
        let pin = store.dictionaryPin

        board["GET /api/state"] = .json(200, stateJSON(readers: readerJSON(standing: "current", cobalt: "0.3.37"), more: Self.saved))
        await store.refresh()

        await store.addDictionary(file: Self.file("webster.tsv"), on: pin)
        #expect(!stage.asked.contains { $0.route == "POST /api/dictionaries/file" || $0.route == "POST /api/dictionaries/install" })
        #expect(store.dictionary.refusal == "Nothing was installed: the reader changed while the question was open.")
    }

    @Test("A removal asked about with no reader to pin is not carried out on the one that appears")
    func removalWithNoPin() async {
        let (_, stage, store) = await savedKoboWithPriberam()
        defer { stage.close() }
        await store.removeDictionary(named: "Priberam", on: nil)
        #expect(!stage.asked.contains { $0.route == "POST /api/dictionaries/remove" })
    }

    @Test("A saved Kobo is given the time its dictionaries take over Wi-Fi to be listed and removed")
    func wifiTimeouts() async throws {
        let held = Self.held([])
        let stage = StandIn.stage { _ in .json(200, held) }
        defer { stage.close() }
        let client = stage.client()
        _ = try await client.dictionaries(reader: "clara")
        _ = try await client.removeDictionary(reader: "clara", name: "Priberam")
        let limits = stage.asked.map(\.timeout)
        #expect(limits == [client.patience.overWifi, client.patience.dictionaryRemovalOverWifi])
        // A listing is one minute-long exchange with the reader and a
        // removal four, with room for the server around them.
        #expect(client.patience.overWifi > 60)
        #expect(client.patience.dictionaryRemovalOverWifi > 4 * 60)
    }

    @Test("A removal the window stopped waiting for reads the list again, since it may have gone through")
    func timedOutRemovalRereads() async {
        let (board, stage, store) = await savedKoboWithPriberam(["POST /api/dictionaries/remove": .silence])
        defer { stage.close() }
        // Meanwhile the reader did remove it.
        board["GET /api/dictionaries"] = .json(200, Self.held([]))
        let listings = stage.asked.filter { $0.route == "GET /api/dictionaries" }.count

        await store.removeDictionary(named: "Priberam", on: store.dictionaryPin)
        #expect(stage.asked.filter { $0.route == "GET /api/dictionaries" }.count == listings + 1)
        #expect(store.dictionary.held?.dictionaries.isEmpty == true)
        #expect(store.dictionary.removing == nil)
        #expect(!store.dictionary.refusal.isEmpty)
    }

    @Test("They are read from the card of a reader with Cobalt, and from no other")
    func listed() async {
        let board = Board([
            "GET /api/state": .json(200, stateJSON(readers: readerJSON())),
            "GET /api/dictionaries": .json(200, Self.held([Self.priberam, Self.webster])),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        await store.loadDictionaries()
        // A reader without Cobalt has nothing to look words up with.
        #expect(store.dictionary.held == nil)
        #expect(!stage.asked.contains { $0.path == "/api/dictionaries" })

        board["GET /api/state"] = .json(200, stateJSON(readers: readerJSON(standing: "current", cobalt: "0.3.37"), more: Self.saved))
        await store.refresh()
        await store.loadDictionaries()
        #expect(stage.asked.last?.query == ["volume": "/Volumes/KOBOeReader"])
        #expect(store.dictionary.held?.dictionaries.map(\.name) == ["Priberam", "Webster's 1913"])
        #expect(store.dictionary.held?.mostFiles == 32)

        // Another reader on the cable is another list.
        board["GET /api/state"] = .json(200, stateJSON(readers: readerJSON(volume: "/Volumes/KOBOeReader 1", standing: "current", cobalt: "0.3.37")))
        await store.refresh()
        #expect(store.dictionary.held == nil)
        #expect(store.dictionary.key == "/Volumes/KOBOeReader 1")
    }

    @Test("A kobo command from before dictionaries were listed is not complained about, and a reader that cannot be read is")
    func olderCommand() async {
        let board = Board([
            "GET /api/state": .json(200, stateJSON(readers: readerJSON(standing: "current", cobalt: "0.3.37"))),
            "GET /api/dictionaries": .json(404, #"{"error": "Not Found", "kind": "not_found"}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        await store.loadDictionaries()
        #expect(store.dictionary.unknownToServer)
        #expect(store.dictionary.problem == nil)

        board["GET /api/dictionaries"] = .json(500, #"{"error": "The card could not be read.", "kind": "failed"}"#)
        let other = companion(StandIn.stage(board.script))
        await other.start()
        await other.loadDictionaries()
        #expect(!other.dictionary.unknownToServer)
        #expect(other.dictionary.problem?.sentence == "The card could not be read.")
    }

    @Test("What is said under a dictionary's name is its language in words, its size, and what the reader will not load")
    func facts() throws {
        let english = Locale(identifier: "en_GB")
        func facts(_ json: String) throws -> String {
            Advice.dictionaryFacts(try Wire.decode(ReaderDictionary.self, from: Data(json.utf8)), locale: english)
        }
        #expect(try facts(Self.webster) == "English · 4 files · 27.4 MB")
        #expect(try facts(Self.priberam) == "Portuguese (Brazil) · 6.1 MB")
        #expect(try facts(#"{"name": "Wiktionary", "language": "en", "files": 9, "bytes": 61000000, "unloaded": 5}"#) == "English · 9 files · 61.0 MB · 5 of its files not loaded, past the reader’s limits")
        #expect(try facts(#"{"name": "Huge", "language": "", "files": 1, "bytes": 9000000, "unloaded": 1}"#) == "9.0 MB · not loaded, past the reader’s limits")
        // A dictionary that names no language is listed without one.
        #expect(try facts(#"{"name": "My Words", "language": "und", "files": 1, "bytes": 1200, "unloaded": 0}"#) == "1.2 KB")
    }

    @Test("A dictionary is handed over, installed as a job, and the list is read again when the job ends")
    func added() async {
        let board = Board([
            "GET /api/state": .json(200, stateJSON(readers: readerJSON(standing: "current", cobalt: "0.3.37"))),
            "GET /api/dictionaries": .json(200, Self.held([Self.priberam])),
            "POST /api/dictionaries/file": .json(200, #"{"upload": 4, "name": "webster.tsv", "bytes": 14}"#),
            "POST /api/dictionaries/install": .json(200, #"{"job": 15}"#),
        ])
        board.inTurn("GET /api/job", [
            .json(200, jobJSON(id: 15, title: "Installing a dictionary", running: true)),
            .json(200, jobJSON(id: 15, title: "Installing a dictionary", running: false, ok: "true", text: "Installed Webster's 1913.\n", next: 26)),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        await store.loadDictionaries()
        await store.addDictionary(file: Self.file("webster.tsv"), on: store.dictionaryPin)
        #expect(stage.asked.first { $0.route == "POST /api/dictionaries/file" }?.query == ["name": "cobalt-dictionary-tests-webster.tsv"])
        let install = stage.asked.last { $0.route == "POST /api/dictionaries/install" }
        let asked = (try? JSONSerialization.jsonObject(with: install?.body ?? Data())) as? [String: Any]
        #expect(asked?["volume"] as? String == "/Volumes/KOBOeReader")
        #expect(asked?["upload"] as? Int == 4)
        #expect(store.dictionary.job?.running == true)
        #expect(store.dictionary.adding == nil)
        // It writes to the reader, so the window treats it as work the
        // reader must stay plugged in for.
        #expect(store.quitQuestion?.detail.contains("Keep your Kobo plugged in") == true)

        board["GET /api/dictionaries"] = .json(200, Self.held([Self.priberam, Self.webster]))
        await store.tick()
        #expect(store.dictionary.job?.ok == true)
        #expect(store.dictionary.held?.dictionaries.count == 2)
        store.dismissDictionaryJob()
        #expect(store.dictionary.job == nil)
    }

    @Test("A file the server will not take as a dictionary is said and nothing is installed")
    func notADictionary() async {
        let board = Board([
            "GET /api/state": .json(200, stateJSON(readers: readerJSON(standing: "current", cobalt: "0.3.37"))),
            "GET /api/dictionaries": .json(200, Self.held([])),
            "POST /api/dictionaries/file": .json(422, #"{"error": "A StarDict dictionary is several files that belong together.", "kind": "unsupported_file"}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        await store.addDictionary(file: Self.file("oxford.ifo"), on: store.dictionaryPin)
        #expect(store.dictionary.refusal == "A StarDict dictionary is several files that belong together.")
        #expect(store.dictionary.job == nil)
        #expect(!stage.asked.contains { $0.route == "POST /api/dictionaries/install" })
    }

    @Test("Removing one leaves the list the server answers with, and a refusal leaves the list as it was")
    func removed() async {
        let board = Board([
            "GET /api/state": .json(200, stateJSON(readers: readerJSON(standing: "current", cobalt: "0.3.37"))),
            "GET /api/dictionaries": .json(200, Self.held([Self.priberam, Self.webster])),
            "POST /api/dictionaries/remove": .json(409, #"{"error": "Installing an app has not finished yet. Wait for it, then try again.", "kind": "busy"}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        await store.loadDictionaries()
        await store.removeDictionary(named: "Priberam", on: store.dictionaryPin)
        #expect(store.dictionary.refusal.hasPrefix("Installing an app has not finished yet."))
        #expect(store.dictionary.held?.dictionaries.count == 2)

        board["POST /api/dictionaries/remove"] = .json(200, Self.held([Self.webster]))
        await store.removeDictionary(named: "Priberam", on: store.dictionaryPin)
        #expect(body(stage.asked.last { $0.route == "POST /api/dictionaries/remove" }) == ["volume": "/Volumes/KOBOeReader", "name": "Priberam"])
        #expect(store.dictionary.held?.dictionaries.map(\.name) == ["Webster's 1913"])
        #expect(store.dictionary.refusal == "")
        #expect(store.dictionary.removing == nil)
    }
}

@Suite("Asking a Kobo to update now")
@MainActor
struct UpdateNowTests {
    private static let found = "Cobalt 0.3.74 is available. The reader downloads it once its screen has been untouched for a minute, and runs it the next time Cobalt starts."

    @Test("The Kobo whose settings are open is asked by name, and what it found is kept in its own sentence")
    func asked() async {
        let board = Board([
            "GET /api/state": .json(200, stateJSON(more: #""saved": [{"name": "clara", "volume": null}]"#)),
            "POST /api/reader/change": .json(200, #"{"said": "\#(Self.found)", "now": {"cobalt": false, "apps": true, "channel": "stable"}, "kept": false}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        store.sendTo(reader: "clara")
        store.settlePanels()
        await store.askForUpdate()
        #expect(body(stage.asked.last) == ["what": "updates.now", "value": "", "reader": "clara"])
        #expect(store.panels.updateSaid == Self.found)
        #expect(store.panels.updateProblem.isEmpty)
        // The switches it came back with are the Kobo's, drawn as they are.
        #expect(store.panels.updates.value?.cobalt == false)
        #expect(store.panels.changing == nil)
        board["POST /api/reader/change"] = .json(200, #"{"said": "Beta", "now": {"cobalt": false, "apps": true, "channel": "beta"}, "kept": false}"#)
        await store.changeReader("updates.channel", to: "beta")
        #expect(store.panels.updates.value?.channel == "beta")
        #expect(store.panels.updateSaid.isEmpty)
    }

    @Test("A Kobo that could not be asked says why beside the button, and not among the switches")
    func refused() async {
        let why = "The Cobalt on the reader at 192.168.1.23 is too old to be asked to update. Update it once from the reader's Settings."
        let board = Board([
            "GET /api/state": .json(200, stateJSON(more: #""saved": [{"name": "clara", "volume": null}]"#)),
            "POST /api/reader/change": .json(500, #"{"error": "\#(why)", "kind": "failed"}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        store.sendTo(reader: "clara")
        store.settlePanels()
        await store.askForUpdate()
        #expect(store.panels.updateProblem == why)
        #expect(store.panels.updateSaid.isEmpty)
        #expect(store.panels.problem.isEmpty)
    }
}
