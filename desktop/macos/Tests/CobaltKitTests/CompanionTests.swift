import Combine
import Foundation
import Testing
@testable import CobaltKit

/// What a stand-in server says, changeable while a test runs, so a test can
/// unplug a reader or let a job finish between one request and the next.
final class Board: @unchecked Sendable {
    private let lock = NSLock()
    private var replies: [String: [StandIn.Reply]]

    init(_ replies: [String: StandIn.Reply] = [:]) {
        self.replies = replies.mapValues { [$0] }
    }

    /// One reply for a route from now on.
    subscript(route: String) -> StandIn.Reply? {
        get { lock.withLock { replies[route]?.first } }
        set { lock.withLock { replies[route] = newValue.map { [$0] } } }
    }

    /// Replies given in turn, the last one repeating.
    func inTurn(_ route: String, _ sequence: [StandIn.Reply]) {
        lock.withLock { replies[route] = sequence }
    }

    var script: StandIn.Script {
        { asked in
            self.lock.withLock {
                guard var waiting = self.replies[asked.route], let next = waiting.first else {
                    return .json(404, #"{"error": "There is nothing at that address.", "kind": "not_found"}"#)
                }
                if waiting.count > 1 {
                    waiting.removeFirst()
                    self.replies[asked.route] = waiting
                }
                return next
            }
        }
    }
}

/// A clock a test moves by hand.
final class Clock: @unchecked Sendable {
    private let lock = NSLock()
    private var time = Date(timeIntervalSince1970: 1_800_000_000)

    var now: Date { lock.withLock { time } }
    func pass(_ seconds: TimeInterval) { lock.withLock { time += seconds } }
}

func stateJSON(readers: String = "", jobs: String = "", api: String = "1", kobo: String = "0.3.37", release: String = #""0.3.37""#, more: String = "") -> String {
    """
    {"api": \(api), "computer": {"kobo": "\(kobo)", "os": "macos", "release": \(release), "release_problem": \(release == "null" ? #""This copy of the kobo command has nothing to put on a reader.""# : "null"), "ejects": true, "upload_limit": 536870912},
     "blocked": [], "readers": [\(readers)], "jobs": [\(jobs)]\(more.isEmpty ? "" : ", " + more)}
    """
}

func readerJSON(volume: String = "/Volumes/KOBOeReader", model: String = "Kobo Clara BW", standing: String = "absent", cobalt: String? = nil, more: String = "") -> String {
    let on = cobalt.map { #"{"cobalt_version": "\#($0)", "channel": "stable"}"# } ?? "null"
    return #"{"volume": "\#(volume)", "model": "\#(model)", "firmware": "4.45.23697", "supported": true, "standing": "\#(standing)", "cobalt": \#(on), "free_bytes": 5200000000, "writable": true\#(more.isEmpty ? "" : ", " + more)}"#
}

func jobJSON(id: Int = 3, title: String = "Installing Cobalt", running: Bool, ok: String = "null", text: String = "", next: Int = 0, kind: String = "reader", volume: String? = "/Volumes/KOBOeReader") -> String {
    let said = String(decoding: try! JSONSerialization.data(withJSONObject: [text]), as: UTF8.self).dropFirst().dropLast()
    return #"{"id": \#(id), "kind": "\#(kind)", "title": "\#(title)", "running": \#(running), "ok": \#(ok), "code": \#(ok == "false" ? "1" : "null"), "text": \#(said), "next": \#(next), "volume": \#(volume.map { "\"\($0)\"" } ?? "null")}"#
}

@MainActor
func companion(_ stage: StandIn.Stage, appVersion: String? = "0.3.37", origin: Origin = .finder, clock: Clock = Clock(), place: Place = .reader) -> Companion {
    Companion(place: place, appVersion: appVersion, origin: origin, now: { clock.now }) {
        .success(stage.client(patience: Patience(everything: 2)))
    }
}

@MainActor
@Suite("Keeping track of the server")
struct ConnectionTests {
    @Test("A window that finds its server reads the state and shows the reader")
    func connects() async {
        let stage = StandIn.stage(StandIn.routes(["GET /api/state": .json(200, oneReaderState)]))
        defer { stage.close() }
        let store = companion(stage)
        #expect(store.link == .starting)
        await store.start()
        #expect(store.link == .connected)
        #expect(store.chosen.reader?.model == "Kobo Clara BW")
        #expect(store.versionTrouble == nil)
    }

    @Test("A window that cannot start its server says which way it failed and offers to start again")
    func cannotStart() async {
        let reasons: [Lost.Reason] = [.missing(path: "/Applications/kobo"), .exited(said: "kobo: the port could not be opened"), .silent(seconds: 10), .garbled]
        for reason in reasons {
            let store = Companion { .failure(Lost(reason)) }
            await store.start()
            #expect(store.link == .lost(Lost(reason)))
        }
        // The owner is sent to the installer, not shown a path they cannot act on.
        #expect(Lost(.missing(path: "/Applications/kobo")).detail == "Install Cobalt again from https://bandarlabs.github.io/Cobalt/.")
        #expect(Lost(.exited(said: "kobo: the port could not be opened")).detail == "The port could not be opened.")
        #expect(Lost(.exited(said: "")).detail == "Try opening Cobalt again.")
        // Where the headline and the button say everything, nothing is added.
        #expect(Lost(.stopped).detail == "")
        #expect(Lost(.refused).detail == "")
        #expect(Lost(.silent(seconds: 10)).detail == "")
        #expect(Lost(.silent(seconds: 10)).headline == "Cobalt’s helper timed out after 10 seconds.")
    }

    @Test("Starting again after the server has gone connects to the new one")
    func startsAgain() async {
        let stage = StandIn.stage(StandIn.routes(["GET /api/state": .json(200, oneReaderState)]))
        defer { stage.close() }
        var attempts = 0
        let store = Companion {
            attempts += 1
            return attempts == 1 ? .failure(Lost(.silent(seconds: 10))) : .success(stage.client())
        }
        await store.start()
        #expect(store.link == .lost(Lost(.silent(seconds: 10))))
        await store.start()
        #expect(store.link == .connected)
        #expect(store.state != nil)
    }

    @Test("One missed answer is a busy moment and three in a row is a server that has gone")
    func threeMisses() async {
        let board = Board(["GET /api/state": .json(200, oneReaderState)])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        board["GET /api/state"] = .fail(.cannotConnectToHost)
        await store.refresh()
        await store.refresh()
        #expect(store.link == .connected)
        // An answer in between starts the count again.
        board["GET /api/state"] = .json(200, oneReaderState)
        await store.refresh()
        board["GET /api/state"] = .fail(.cannotConnectToHost)
        await store.refresh()
        await store.refresh()
        #expect(store.link == .connected)
        await store.refresh()
        #expect(store.link == .lost(Lost(.stopped)))
        // What was known is kept, so the window can still say what it was showing.
        #expect(store.state != nil)
    }

    @Test("A server that is slow three times running is treated as gone too, and one that talks nonsense is called that")
    func slowAndGarbled() async {
        let board = Board(["GET /api/state": .json(200, oneReaderState)])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = Companion { .success(stage.client(patience: Patience(everything: 0.2))) }
        await store.start()
        board["GET /api/state"] = .silence
        for _ in 0..<3 { await store.refresh() }
        #expect(store.link == .lost(Lost(.stopped)))

        let nonsense = StandIn.stage { _ in .json(200, "<html>") }
        defer { nonsense.close() }
        let other = companion(nonsense)
        await other.start()
        await other.refresh()
        await other.refresh()
        #expect(other.link == .lost(Lost(.garbled)))
    }

    @Test("A session the server refuses ends the window's usefulness at once, whatever was being asked")
    func refusedSession() async {
        let board = Board(["GET /api/state": .json(200, oneReaderState)])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        board["GET /api/state"] = .json(401, refusal("session", "This session is not accepted."))
        await store.refresh()
        #expect(store.link == .lost(Lost(.refused)))

        let again = companion(stage)
        board["GET /api/state"] = .json(200, oneReaderState)
        await again.start()
        board["GET /api/browsers"] = .json(403, refusal("session", "This session is not accepted."))
        await again.loadBrowsers()
        #expect(again.link == .lost(Lost(.refused)))
    }

    @Test("The kobo command exiting is noticed without waiting for three missed answers")
    func serverExit() async {
        let stage = StandIn.stage(StandIn.routes(["GET /api/state": .json(200, oneReaderState)]))
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        store.serverStopped(said: "")
        #expect(store.link == .lost(Lost(.stopped)))
    }

    @Test("A server that speaks another contract is not worked with, and one of another release is worked with and remarked on")
    func versions() async {
        let other = StandIn.stage(StandIn.routes(["GET /api/state": .json(200, stateJSON(api: "2", kobo: "0.4.0"))]))
        defer { other.close() }
        let store = companion(other)
        await store.start()
        #expect(store.versionTrouble == .contract(app: "0.3.37", kobo: "0.4.0"))
        #expect(store.versionTrouble?.blocks == true)

        // A server from before the contract had a number is another contract.
        let unnumbered = StandIn.stage(StandIn.routes(["GET /api/state": .json(200, #"{"computer": {"kobo": "0.3.30"}, "readers": []}"#)]))
        defer { unnumbered.close() }
        let old = companion(unnumbered)
        await old.start()
        #expect(old.versionTrouble?.blocks == true)

        let behind = StandIn.stage(StandIn.routes(["GET /api/state": .json(200, stateJSON(kobo: "0.3.36"))]))
        defer { behind.close() }
        let mixed = companion(behind)
        await mixed.start()
        #expect(mixed.versionTrouble == .release(app: "0.3.37", kobo: "0.3.36"))
        #expect(mixed.versionTrouble?.blocks == false)
        #expect(mixed.versionTrouble?.detail == "Cobalt 0.3.37 · kobo 0.3.36. Run kobo update in Terminal, then reopen Cobalt.")

        // A build run outside its bundle has no version of its own to compare.
        let bare = companion(behind, appVersion: nil)
        await bare.start()
        #expect(bare.versionTrouble == nil)
    }
}

@MainActor
@Suite("The Reader place")
struct ReaderPlaceTests {
    let two = stateJSON(readers: readerJSON() + ", " + readerJSON(volume: "/Volumes/KOBOeReader 1", model: "Kobo Libra 2"))

    @Test("With two readers nothing is chosen until the owner chooses, and unplugging the chosen one asks again")
    func twoReaders() async {
        let board = Board(["GET /api/state": .json(200, two)])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        #expect(store.chosen.reader == nil)
        store.choose(volume: "/Volumes/KOBOeReader 1")
        #expect(store.chosen.reader?.model == "Kobo Libra 2")
        board["GET /api/state"] = .json(200, stateJSON(readers: readerJSON()))
        await store.refresh()
        // One reader left needs no choosing.
        #expect(store.chosen.reader?.model == "Kobo Clara BW")
        #expect(store.chosenVolume == nil)
    }

    @Test("Automatic review is read-only, permits untested models and skips blocked, ambiguous and read-only devices")
    func reviewNewKobo() async {
        let board = Board(["GET /api/plan": .json(200, #"{"undo":false,"lines":[],"release":"0.3.73","untested":"untested model"}"#)])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        board["GET /api/state"] = .json(200, two)
        await store.start()
        await store.prepareFirstInstall()
        for device in [readerJSON().replacingOccurrences(of: "\"supported\": true", with: "\"supported\": false"),
                       readerJSON().replacingOccurrences(of: "\"writable\": true", with: "\"writable\": false"),
                       readerJSON(standing: "current", cobalt: "0.3.73")] {
            board["GET /api/state"] = .json(200, stateJSON(readers: device))
            await store.refresh()
            await store.prepareFirstInstall()
        }
        #expect(!stage.asked.contains { $0.route == "GET /api/plan" })
        board["GET /api/state"] = .json(200, stateJSON(readers: readerJSON(more: #""untested":"untested model""#)))
        await store.refresh()
        await store.prepareFirstInstall()
        #expect(store.reader.plan?.plan.untested == "untested model")
        store.closePlan()
        await store.refresh()
        await store.prepareFirstInstall()
        #expect(store.reader.plan == nil)
        await store.openPlan(undo: false)
        #expect(store.reader.plan != nil)
        #expect(!stage.asked.contains { $0.method == "POST" })
    }

    @Test("Reading stats are asked of the reader once and the picture is drawn from that answer")
    func readingStats() async throws {
        func answer(_ received: Int, kept: Bool) -> StandIn.Reply {
            .json(200, #"{"articles_read":86,"articles_unread":14,"bookmarks":9,"books":212,"days_in_a_row":7,"days_read":289,"file":null,"finished":12,"highlights":48,"kept":\#(kept),"notes":7,"opened":31,"pages":4310,"received":\#(received),"words":214903,"year":2026}"#)
        }
        let board = Board([
            "GET /api/state": .json(200, stateJSON(more: #""saved":[{"name":"Clara","volume":null}]"#)),
            "GET /api/reader/read": answer(1_798_700_000, kept: false),
            "GET /api/reader/stats.png": .bytes(200, Data("a picture".utf8), type: "image/png"),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        #expect(store.readerTools.contains(.stats))
        await store.loadStats()
        let stats = try #require(store.panels.stats.value)
        #expect(stats.summary == "289 days read in 2026. 7 days in a row. 12 of 212 books finished. 4,310 pages. 86 articles read. 214,903 words.")
        #expect(store.panels.statsPicture == Data("a picture".utf8))
        let asked = stage.asked.filter { $0.path.hasPrefix("/api/reader/") }
        #expect(asked.map(\.path) == ["/api/reader/read", "/api/reader/stats.png"])
        #expect(asked.allSatisfy { $0.query["reader"] == "Clara" })

        let original = store.panels.statsPictureID
        board["GET /api/reader/stats.png"] = .bytes(200, Data("another picture".utf8), type: "image/png")
        await store.loadStats()
        #expect(store.panels.statsPictureID != original)
        #expect(store.panels.statsPicture == Data("another picture".utf8))
        board["GET /api/reader/read"] = answer(1_798_700_001, kept: false)
        board["GET /api/reader/stats.png"] = .json(500, #"{"error":"Unavailable","kind":"failed"}"#)
        await store.loadStats()
        #expect(store.panels.statsPicture == nil)
        board["GET /api/reader/stats.png"] = .bytes(200, Data("kept".utf8), type: "image/png")

        // Away: the last numbers, said to be so.
        board["GET /api/reader/read"] = answer(1_798_600_000, kept: true)
        await store.loadStats()
        #expect(store.panels.stats.value?.kept == true)

        // Nothing to show at all leaves the reason, and what was there.
        board["GET /api/reader/read"] = .json(500, #"{"error":"There are no reading stats on the reader yet.","kind":"failed"}"#)
        await store.loadStats()
        #expect(store.panels.stats.problem.contains("no reading stats"))
        #expect(store.panels.statsPicture != nil)
    }

    @Test("Reader settings use the device answer, including external changes and unconfirmed writes")
    func readerSettingsSync() async {
        let stable = #"{"cobalt":true,"apps":false,"channel":"stable"}"#
        let beta = #"{"cobalt":true,"apps":false,"channel":"beta"}"#
        let board = Board([
            "GET /api/state": .json(200, stateJSON(more: #""saved":[{"name":"Clara","volume":null}]"#)),
            "GET /api/reader/read": .json(200, stable),
            "POST /api/reader/change": .json(200, #"{"said":"updated","now":\#(beta)}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        await store.loadUpdates()
        #expect(store.panels.updates.value?.channel == "stable")
        #expect(stage.asked.last?.query["reader"] == "Clara")
        await store.changeReader("updates.channel", to: "beta")
        #expect(store.panels.updates.value?.channel == "beta")
        #expect(store.panels.updates.value?.apps == false)
        await store.changeReader("updates.channel", to: "stable")
        #expect(store.panels.updates.value?.channel == "beta")
        #expect(!store.panels.updates.problem.isEmpty)
        await store.loadUpdates()
        #expect(store.panels.updates.problem.isEmpty)
        #expect(store.panels.updates.value?.channel == "stable")
        let sleep = #"{"appearance":"dark","after_choices":[5,15,30,60],"after_minutes":15,"stay":false,"wallpaper":{"border":false,"chosen":"cobalt","logo":"bottom","pictures":[]}}"#
        board["POST /api/reader/change"] = .json(200, #"{"said":"saved","now":\#(sleep)}"#)
        await store.changeReader("sleep.appearance", to: "dark")
        #expect(store.panels.sleep.value?.appearance == "dark")
        #expect(store.panels.problem.isEmpty)
    }

    @Test("The plan is shown before anything is written and agreeing to it starts the job it described")
    func planThenInstall() async {
        let board = Board([
            "GET /api/state": .json(200, stateJSON(readers: readerJSON())),
            "GET /api/plan": .json(200, #"{"undo": false, "lines": ["would install Cobalt into /Volumes/KOBOeReader/.adds/cobalt", "would eject the reader"], "release": "0.3.37", "untested": null}"#),
            "POST /api/reader/install": .json(200, #"{"job": 3}"#),
        ])
        board.inTurn("GET /api/job", [
            .json(200, jobJSON(running: true, text: "found Kobo Clara BW\n", next: 20)),
            .json(200, jobJSON(running: true, text: "\nNext, on the reader:\n\n  1. Unplug it.\n", next: 60)),
            .json(200, jobJSON(running: false, ok: "true", text: "The reader is back on Wi-Fi.\n", next: 90)),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        await store.openPlan(undo: false)
        #expect(store.reader.plan?.plan.lines.count == 2)
        #expect(!stage.asked.contains { $0.method == "POST" })

        await store.agreeToPlan()
        #expect(store.reader.plan == nil)
        #expect(store.reader.job?.id == 3)
        #expect(store.reader.job?.text == "found Kobo Clara BW\n")
        #expect(store.reader.job?.again == .install(volume: "/Volumes/KOBOeReader"))
        await store.tick()
        #expect(stage.asked.last?.query == ["id": "3", "from": "20"])
        await store.tick()
        #expect(store.reader.job?.running == false)
        #expect(store.reader.job?.text == "found Kobo Clara BW\n\nNext, on the reader:\n\n  1. Unplug it.\nThe reader is back on Wi-Fi.\n")
        let scene = JobScene.scene(for: store.reader.job!, state: store.state, now: Date())
        #expect(scene.phase == .done)
        #expect(scene.heading == "Cobalt is installed.")
        #expect(scene.next.first == .heading("Next, on the reader"))
        #expect(scene.report == [.paragraph("found Kobo Clara BW")])
        // A finished job is not asked about again.
        let asked = stage.asked.count
        await store.tick()
        #expect(stage.asked.count == asked)
    }

    @Test("What repair finds is shown with the reader, and its plan comes before the job that changes anything")
    func repairPlanThenRepair() async {
        let found = #""repair": [{"text": "The Cobalt entry in NickelMenu's folder is missing.", "fixable": true}], "backup": {"folder": "/Users/owner/.local/share/kobo/backups/N4181/20261203T091507Z", "taken": "2026-12-03T09:15:07Z", "bytes": 245300000}"#
        let board = Board([
            "GET /api/state": .json(200, stateJSON(readers: readerJSON(standing: "current", cobalt: "0.3.53", more: found))),
            "GET /api/repair": .json(200, #"{"found": ["The Cobalt entry in NickelMenu's folder is missing."], "lines": ["would copy your Cobalt data to this computer first, into /Users/owner/.local/share/kobo/backups/N4181/20261203T101500Z", "would write the Cobalt menu entry to .adds/nm/cobalt"]}"#),
            "POST /api/reader/repair": .json(200, #"{"job": 5}"#),
            "GET /api/job": .json(200, jobJSON(id: 5, title: "Repairing Cobalt", running: false, ok: "true", text: "Repaired.\n", next: 10)),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        #expect(store.chosen.reader?.repair == [RepairFinding(text: "The Cobalt entry in NickelMenu's folder is missing.", fixable: true)])
        #expect(store.chosen.reader?.backup?.bytes == 245_300_000)
        await store.openRepairPlan()
        #expect(store.reader.repair?.plan.lines.count == 2)
        let first = Said.planStep(store.reader.repair?.plan.lines.first)
        #expect(first.hasPrefix("Copy your Cobalt data to this computer first"))
        #expect(!stage.asked.contains { $0.method == "POST" })

        await store.agreeToRepair()
        #expect(store.reader.repair == nil)
        #expect(store.reader.job?.again == .repair(volume: "/Volumes/KOBOeReader"))
        await store.tick()
        let scene = JobScene.scene(for: store.reader.job!, state: store.state, now: Date())
        #expect(scene.heading == "Cobalt is repaired.")
        #expect(scene.backedUp == nil)
    }

    @Test("A backup needs no plan, ends on where it went, and asks for no eject because it wrote nothing")
    func backUpNow() async {
        let board = Board([
            "GET /api/state": .json(200, stateJSON(readers: readerJSON(standing: "current", cobalt: "0.3.53"))),
            "POST /api/reader/backup": .json(200, #"{"job": 6}"#),
            "GET /api/job": .json(200, jobJSON(id: 6, title: "Backing up the reader", running: false, ok: "true", text: "Copying 1840 files from the reader\nBacked up 245.3 MB (1840 files) to /Users/owner/.local/share/kobo/backups/N4181/20261203T091507Z\n", next: 120)),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        #expect(store.chosen.reader?.backup == nil)
        #expect(store.chosen.reader?.repair == [])
        await store.backUpReader()
        #expect(store.reader.job?.again == .backup(volume: "/Volumes/KOBOeReader"))
        #expect(stage.asked.contains { $0.method == "POST" && $0.path == "/api/reader/backup" })
        await store.tick()
        let scene = JobScene.scene(for: store.reader.job!, state: store.state, now: Date())
        #expect(scene.phase == .done)
        #expect(scene.heading.hasPrefix("Backed up 245.3 MB (1840 files) to "))
        #expect(scene.heading.hasSuffix("20261203T091507Z."))
        #expect(scene.backedUp == "/Users/owner/.local/share/kobo/backups/N4181/20261203T091507Z")
        #expect(scene.connected == nil)
    }

    @Test("A plan the server refuses is not shown, and its reason is")
    func refusedPlan() async {
        let reasons: [(String, Int, String)] = [
            ("refused", 409, "firmware 5.2.190625 cannot start Cobalt: NickelMenu does not hook the 5.x firmware"),
            ("gone", 404, "That reader is no longer connected."),
            ("read_only", 409, "The reader's storage is mounted read-only."),
        ]
        for (kind, status, sentence) in reasons {
            let stage = StandIn.stage(StandIn.routes([
                "GET /api/state": .json(200, stateJSON(readers: readerJSON())),
                "GET /api/plan": .json(status, refusal(kind, sentence)),
            ]))
            defer { stage.close() }
            let store = companion(stage)
            await store.start()
            await store.openPlan(undo: false)
            #expect(store.reader.plan == nil)
            #expect(store.reader.error == sentence)
            #expect(store.link == .connected)
        }
    }

    @Test("An install refused because another job is running keeps the plan open and says which job")
    func busy() async {
        let stage = StandIn.stage(StandIn.routes([
            "GET /api/state": .json(200, stateJSON(readers: readerJSON())),
            "GET /api/plan": .json(200, #"{"undo": false, "lines": ["would install Cobalt"], "release": "0.3.37"}"#),
            "POST /api/reader/install": .json(409, refusal("busy", "Installing apps is still running. Wait for it to finish.")),
        ]))
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        await store.openPlan(undo: false)
        await store.agreeToPlan()
        #expect(store.reader.job == nil)
        #expect(store.reader.plan != nil)
        #expect(store.reader.error == "Installing apps is still running. Wait for it to finish.")
    }

    @Test("An install that fails part way shows the command's own reason and what the reader has now")
    func failedInstall() async {
        let board = Board([
            "GET /api/state": .json(200, stateJSON(readers: readerJSON(standing: "behind", cobalt: "0.3.30"))),
            "GET /api/plan": .json(200, #"{"undo": false, "lines": ["would install Cobalt"], "release": "0.3.37"}"#),
            "POST /api/reader/install": .json(200, #"{"job": 4}"#),
            "GET /api/job": .json(200, jobJSON(id: 4, title: "Updating Cobalt", running: false, ok: "false", text: "found Kobo Clara BW\nkobo: cobalt-0.3.37-KoboRoot.tgz is truncated: manifest says 27699108 bytes, found 9000000\n", next: 110)),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        await store.openPlan(undo: false)
        await store.agreeToPlan()
        let scene = JobScene.scene(for: store.reader.job!, state: store.state, now: Date())
        #expect(scene.phase == .failed)
        #expect(scene.heading == "Cobalt update failed")
        #expect(scene.reason == "Cobalt-0.3.37-KoboRoot.tgz is truncated: manifest says 27699108 bytes, found 9000000.")
        #expect(scene.aftermath == "Cobalt 0.3.30 is on your Kobo.")

        // Trying again runs the same thing without going back through the plan.
        board["GET /api/job"] = .json(200, jobJSON(id: 5, title: "Updating Cobalt", running: true, next: 0))
        board["POST /api/reader/install"] = .json(200, #"{"job": 5}"#)
        await store.tryReaderJobAgain()
        #expect(store.reader.job?.id == 5)
        #expect(store.reader.job?.running == true)
    }

    @Test("A command that stopped without a word is said to have, and a job the server has forgotten is not followed for ever")
    func silentAndForgotten() async {
        let board = Board([
            "GET /api/state": .json(200, stateJSON(readers: readerJSON(), jobs: #"{"id": 9, "kind": "reader", "title": "Removing Cobalt", "running": true, "ok": null, "volume": "/Volumes/KOBOeReader"}"#)),
            "GET /api/job": .json(404, refusal("not_found", "There is no job 9.")),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        // The job was running when the window opened, so it is picked up.
        #expect(store.reader.job?.id == 9)
        await store.tick()
        #expect(store.reader.job?.running == false)
        let scene = JobScene.scene(for: store.reader.job!, state: store.state, now: Date())
        #expect(scene.phase == .failed)
        #expect(scene.reason == "This job is no longer remembered.")

        var wordless = FollowedJob(id: 1, kind: .reader, title: "Removing Cobalt", volume: nil, began: Date())
        wordless.running = false
        wordless.ok = false
        #expect(JobScene.scene(for: wordless, state: nil, now: Date()).reason == "The operation stopped unexpectedly.")
    }

    @Test("With several readers saved a send always names one, and with one or none it names nobody")
    func sendDestination() {
        #expect(Companion.destination(chosen: "", among: []) == "")
        #expect(Companion.destination(chosen: "", among: ["kobo"]) == "")
        #expect(Companion.destination(chosen: "kobo", among: ["kobo"]) == "")
        #expect(Companion.destination(chosen: "", among: ["kobo", "study"]) == "kobo")
        #expect(Companion.destination(chosen: "study", among: ["kobo", "study"]) == "study")
        // A reader that was forgotten while it was the one chosen.
        #expect(Companion.destination(chosen: "attic", among: ["kobo", "study"]) == "kobo")
    }

    @Test("A failure the server has words for is told in them, and the command's sentence is kept for the rest")
    func serversReason() throws {
        let told = "The copy of Cobalt kept on this computer is damaged, so nothing was put on the reader."
        var job = FollowedJob(id: 1, kind: .reader, title: "Installing Cobalt", volume: nil, began: Date())
        job.running = false
        job.ok = false
        job.text = "found Kobo Clara BW\nkobo: /Users/owner/kept/cobalt.tgz is truncated: manifest says 2 bytes, found 1\n"
        #expect(job.whyFailed == "/Users/owner/kept/cobalt.tgz is truncated: manifest says 2 bytes, found 1.")
        job.reason = told
        #expect(job.whyFailed == told)
        #expect(JobScene.scene(for: job, state: nil, now: Date()).reason == told)
        // What the command said is still there to be read.
        #expect(JobScene.scene(for: job, state: nil, now: Date()).next.contains(.error("/Users/owner/kept/cobalt.tgz is truncated: manifest says 2 bytes, found 1")))
        // A server that sends only spaces has said nothing.
        job.reason = "  "
        #expect(job.whyFailed.hasPrefix("/Users/owner"))

        let sent = #"{"id": 1, "kind": "reader", "title": "Installing Cobalt", "running": false, "ok": false, "code": 1, "text": "", "next": 0, "reason": "It is damaged."}"#
        #expect(try JSONDecoder().decode(JobReport.self, from: Data(sent.utf8)).reason == "It is damaged.")
        // A server from before reasons sends none, and that is not an error.
        let older = #"{"id": 1, "kind": "reader", "title": "Installing Cobalt", "running": false, "ok": false, "code": 1, "text": "", "next": 0}"#
        #expect(try JSONDecoder().decode(JobReport.self, from: Data(older.utf8)).reason == nil)
    }

    @Test("A reader pulled out under a running job is remarked on, and one the install ejected itself is not")
    func pulledMidway() async {
        let board = Board([
            "GET /api/state": .json(200, stateJSON(readers: readerJSON())),
            "GET /api/plan": .json(200, #"{"undo": false, "lines": ["would install Cobalt"], "release": "0.3.37"}"#),
            "POST /api/reader/install": .json(200, #"{"job": 3}"#),
        ])
        board.inTurn("GET /api/job", [
            .json(200, jobJSON(running: true, text: "found Kobo Clara BW\n", next: 20)),
            .json(200, jobJSON(running: true, text: "\nSet up /Volumes/KOBOeReader:\n  · volume ejected\n\nNext, on the reader:\n\n  1. Unplug it.\n", next: 90)),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let clock = Clock()
        let store = companion(stage, clock: clock)
        await store.start()
        await store.openPlan(undo: false)
        await store.agreeToPlan()
        #expect(JobScene.scene(for: store.reader.job!, state: store.state, now: clock.now).pulled == "")

        board["GET /api/state"] = .json(200, stateJSON())
        await store.refresh()
        let pulled = JobScene.scene(for: store.reader.job!, state: store.state, now: clock.now)
        #expect(pulled.phase == .running)
        #expect(pulled.pulled.hasPrefix("Your Kobo disconnected."))
        #expect(pulled.waiting.isEmpty)
        #expect(pulled.quiet.isEmpty)

        await store.tick()
        let ejected = JobScene.scene(for: store.reader.job!, state: store.state, now: clock.now)
        #expect(ejected.pulled == "")
        #expect(ejected.waiting == "")
        #expect(ejected.next.first == .heading("Next, on the reader"))
        #expect(ejected.turned)
    }

    @Test("A job that has printed nothing for two minutes says so, and after ten says what can be done")
    func quietJobs() async {
        let board = Board([
            "GET /api/state": .json(200, stateJSON(readers: readerJSON(), jobs: #"{"id": 3, "kind": "reader", "title": "Installing Cobalt", "running": true, "ok": null, "volume": "/Volumes/KOBOeReader"}"#)),
            "GET /api/job": .json(200, jobJSON(running: true, text: "", next: 0)),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let clock = Clock()
        let store = companion(stage, clock: clock)
        await store.start()
        clock.pass(45)
        await store.tick()
        var scene = JobScene.scene(for: store.reader.job!, state: store.state, now: clock.now)
        #expect(scene.quiet == "")
        #expect(scene.elapsed == "45 s")
        #expect(scene.waiting == "Leave the reader plugged in.")
        clock.pass(80)
        scene = JobScene.scene(for: store.reader.job!, state: store.state, now: clock.now)
        #expect(scene.quiet == "Still working. Last update 2 min 5 s ago.")
        clock.pass(600)
        scene = JobScene.scene(for: store.reader.job!, state: store.state, now: clock.now)
        #expect(scene.quiet.contains("No progress for 12 min 5 s"))
        #expect(scene.quiet.contains("Closing Cobalt won’t stop this operation"))
    }

    @Test("Ejecting says the reader can be unplugged, and a reader that will not eject says why")
    func ejecting() async {
        let board = Board([
            "GET /api/state": .json(200, stateJSON(readers: readerJSON())),
            "POST /api/reader/eject": .json(500, refusal("failed", "The reader could not be ejected: a file on it is open in Preview.")),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        await store.eject(volume: "/Volumes/KOBOeReader")
        #expect(store.reader.error == "The reader could not be ejected: a file on it is open in Preview.")
        #expect(store.reader.notice == "")

        board["POST /api/reader/eject"] = .json(200, #"{"ejected": true}"#)
        board["GET /api/state"] = .json(200, stateJSON())
        await store.eject(volume: "/Volumes/KOBOeReader")
        #expect(store.reader.notice == "The Kobo Clara BW is ejected and can be unplugged.")
        #expect(store.reader.error == "")
        #expect(store.chosen == .none)
    }

    @Test("Closing the window on a running job asks first and says truthfully what carries on")
    func quitting() async {
        let board = Board([
            "GET /api/state": .json(200, stateJSON(readers: readerJSON(), jobs: #"{"id": 3, "kind": "reader", "title": "Installing Cobalt", "running": true, "ok": null, "volume": "/Volumes/KOBOeReader"}"#)),
            "GET /api/job": .json(200, jobJSON(running: true, next: 0)),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let alone = companion(stage, origin: .finder)
        #expect(alone.quitQuestion == nil)
        await alone.start()
        #expect(alone.quitQuestion?.title == "Installing Cobalt is still running.")
        #expect(alone.quitQuestion?.detail == "The operation continues if you quit. Keep your Kobo plugged in until it finishes. Keep Cobalt open to see the next steps.")

        let fromTerminal = companion(stage, origin: .terminal)
        await fromTerminal.start()
        #expect(fromTerminal.quitQuestion?.detail.hasSuffix("remaining steps in the terminal that opened Cobalt.") == true)

        // A removal has no steps afterwards to miss.
        board["GET /api/state"] = .json(200, stateJSON(readers: readerJSON(), jobs: #"{"id": 4, "kind": "reader", "title": "Removing Cobalt", "running": true, "ok": null}"#))
        let removing = companion(stage)
        await removing.start()
        #expect(removing.quitQuestion?.detail == "The operation continues if you quit. Keep your Kobo plugged in until it finishes.")
    }

    @Test("Keeping Wi-Fi on is read from the reader, changed with what it then says, and a reader that stops answering offers no change")
    func keepingWifiOn() async throws {
        let board = Board([
            "GET /api/state": .json(200, stateJSON(readers: readerJSON(standing: "current", cobalt: "0.3.37", more: #""saved_as": "kobo""#))),
            "GET /api/reader/wifi": .json(200, #"{"on": false, "supported": true, "pending_restart": null}"#),
            "POST /api/reader/wifi/set": .json(200, #"{"on": true, "supported": true, "pending_restart": true}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()

        await store.readWifi(of: "kobo")
        #expect(store.reader.wifi["kobo"] == .read(ReaderWifi(on: false, supported: true, pendingRestart: nil)))
        #expect(stage.asked.last?.query == ["reader": "kobo"])

        await store.setWifi(true, of: "kobo")
        #expect(store.reader.wifi["kobo"] == .read(ReaderWifi(on: true, supported: true, pendingRestart: true)))
        #expect(!store.reader.wifiChanging)
        #expect(store.reader.error == "")
        let body = try JSONSerialization.jsonObject(with: try #require(stage.asked.last).body) as? [String: AnyHashable]
        #expect(body == ["on": true, "reader": "kobo"])

        let silent = "Couldn’t reach your Kobo. Wake it and check that both devices are on the same Wi-Fi network."
        board["POST /api/reader/wifi/set"] = .json(502, refusal("unreachable", silent))
        await store.setWifi(false, of: "kobo")
        #expect(store.reader.error == silent)
        #expect(store.reader.wifi["kobo"] == .unread(silent))
    }

    @Test("A reader that does not answer when asked leaves the switch unread and the place without an error")
    func wifiUnanswered() async {
        let silent = "Couldn’t reach your Kobo. Wake it and check that both devices are on the same Wi-Fi network."
        let board = Board([
            "GET /api/state": .json(200, stateJSON(readers: readerJSON(standing: "current", cobalt: "0.3.37", more: #""saved_as": "kobo""#))),
            "GET /api/reader/wifi": .json(502, refusal("unreachable", silent)),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        await store.readWifi(of: "kobo")
        #expect(store.reader.wifi["kobo"] == .unread(silent))
        #expect(store.reader.error == "")
    }
}

@MainActor
@Suite("The Apps place")
struct AppsPlaceTests {
    let withCobalt = stateJSON(readers: readerJSON(standing: "current", cobalt: "0.3.37"))
    let installed = #"{"apps": [{"id": "rss", "title": "Feeds", "summary": "Reads feeds.", "version": "1.0.0", "installed_version": "1.0.0"}]}"#
    let catalog = #"{"apps": [{"id": "rss", "title": "Feeds", "summary": "Reads feeds.", "version": "1.1.0", "installed_version": "1.0.0", "update_available": true, "runs_on_this_reader": true}, {"id": "almanac", "title": "Almanac", "summary": "Sun and moon.", "version": "1.0.0", "runs_on_this_reader": true, "bytes": 1900412, "fits": true}]}"#

    @Test("The reader's own apps are listed as soon as they are read, and the catalog is added when it arrives")
    func loads() async {
        let stage = StandIn.stage(StandIn.routes([
            "GET /api/state": .json(200, withCobalt),
            "GET /api/apps": .json(200, installed),
            "POST /api/apps/catalog": .json(200, catalog),
        ]))
        defer { stage.close() }
        let store = companion(stage, place: .apps)
        await store.start()
        #expect(store.apps.installed == nil)
        await store.loadApps()
        #expect(store.shelf.installed.map(\.id) == ["rss"])
        #expect(store.shelf.available.map(\.id) == ["almanac"])
        #expect(store.shelf.updates == ["rss"])
        #expect(store.apps.loading == false)
    }

    @Test("A catalog that cannot be reached, or fails its signature, leaves the reader's apps listed and says which it was")
    func catalogTroubles() async {
        let troubles: [(StandIn.Reply, Failure)] = [
            (.json(502, refusal("unreachable", "The app catalog could not be reached: no route to host.")), .refused(kind: .unreachable, sentence: "The app catalog could not be reached: no route to host.", status: 502)),
            (.json(502, refusal("integrity", "The app catalog's signature does not match. Nothing was changed.")), .refused(kind: .integrity, sentence: "The app catalog's signature does not match. Nothing was changed.", status: 502)),
            (.silence, .timedOut),
        ]
        for (reply, failure) in troubles {
            let stage = StandIn.stage(StandIn.routes([
                "GET /api/state": .json(200, withCobalt),
                "GET /api/apps": .json(200, installed),
                "POST /api/apps/catalog": reply,
            ]))
            defer { stage.close() }
            let store = Companion(place: .apps) { .success(stage.client(patience: Patience(everything: 0.3))) }
            await store.start()
            await store.loadApps()
            #expect(store.apps.problem == failure)
            #expect(store.shelf.installed.map(\.id) == ["rss"])
            #expect(store.shelf.updates.isEmpty)
            #expect(store.apps.catalog == nil)
            #expect(store.apps.loading == false)
        }
    }

    @Test("With nothing plugged in, a saved reader found on Wi-Fi has its apps read, installed and removed by name, and nothing asks to be ejected")
    func overWifi() async throws {
        let saved = #""saved": [{"name": "clara", "volume": null}]"#
        let stage = StandIn.stage(StandIn.routes([
            "GET /api/state": .json(200, stateJSON(more: saved)),
            "POST /api/readers/find": .json(200, #"{"found": [{"name": "clara", "address": "192.168.1.23", "moved_from": null}], "saved": [{"name": "clara", "volume": null}]}"#),
            "GET /api/apps": .json(200, installed),
            "POST /api/apps/catalog": .json(200, catalog),
            "POST /api/apps/install": .json(200, #"{"job": 12}"#),
            "GET /api/job": .json(200, jobJSON(id: 12, title: "Installing an app", running: false, ok: "true", text: "Installed Almanac 1.0.0.\n", next: 24, volume: nil)),
            "POST /api/apps/remove": .json(200, #"{"apps": [], "removed": {"id": "rss", "title": "Feeds"}}"#),
        ]))
        defer { stage.close() }
        let store = companion(stage, place: .apps)
        await store.start()
        // Before it has been found, there is nowhere to install, and the
        // page says what would do.
        #expect(store.appsTarget == nil)
        await store.lookForSavedReaders()
        #expect(store.appsTarget == .wifi("clara"))

        await store.loadApps()
        #expect(store.shelf.updates == ["rss"])
        let read = try #require(stage.asked.first { $0.path == "/api/apps" })
        #expect(read.query == ["reader": "clara"])
        let fetched = try #require(stage.asked.first { $0.path == "/api/apps/catalog" })
        #expect(try JSONSerialization.jsonObject(with: fetched.body) as? [String: String] == ["reader": "clara"])

        await store.installApps(["almanac"])
        let asked = try #require(stage.asked.first { $0.path == "/api/apps/install" })
        let body = try #require(try JSONSerialization.jsonObject(with: asked.body) as? [String: Any])
        #expect(body["reader"] as? String == "clara")
        #expect(body["volume"] == nil)
        #expect(body["ids"] as? [String] == ["almanac"])
        #expect(store.apps.changed == false)

        await store.removeApp(id: "rss", title: "Feeds", on: try #require(store.appsPin))
        #expect(store.apps.said == "Feeds is removed. Its data is kept.")
        #expect(store.apps.changed == false)
    }

    @Test("A job installing over Wi-Fi asks to keep the reader awake, not plugged in, before the window closes")
    func wifiQuitQuestion() async {
        let stage = StandIn.stage(StandIn.routes([
            "GET /api/state": .json(200, stateJSON(jobs: jobJSON(id: 12, title: "Installing an app", running: true, volume: nil))),
            "GET /api/job": .json(200, jobJSON(id: 12, title: "Installing an app", running: true, volume: nil)),
        ]))
        defer { stage.close() }
        let store = companion(stage, place: .apps)
        await store.start()
        #expect(store.quitQuestion?.detail == "The operation continues if you quit. Keep your Kobo awake and connected to Wi-Fi with Cobalt open.")
    }

    @Test("A reader without Cobalt has no apps to list and none are asked for")
    func noCobalt() async {
        let stage = StandIn.stage(StandIn.routes(["GET /api/state": .json(200, stateJSON(readers: readerJSON()))]))
        defer { stage.close() }
        let store = companion(stage, place: .apps)
        await store.start()
        await store.loadApps()
        #expect(store.appsReader == nil)
        #expect(stage.asked.map(\.path) == ["/api/state"])
    }

    @Test("An install that is refused for want of room, or because the card is read-only, says so and starts nothing")
    func refusedInstalls() async {
        let refusals = [
            ("no_room", "Almanac needs 1.9 MB and the reader has 1.2 MB free."),
            ("read_only", "The reader's storage is mounted read-only, so nothing can be installed."),
            ("busy", "Installing Cobalt is still running."),
            ("no_cobalt", "This reader has no Cobalt to install apps into."),
        ]
        for (kind, sentence) in refusals {
            let stage = StandIn.stage(StandIn.routes([
                "GET /api/state": .json(200, withCobalt),
                "GET /api/apps": .json(200, installed),
                "POST /api/apps/catalog": .json(200, catalog),
                "POST /api/apps/install": .json(409, refusal(kind, sentence)),
            ]))
            defer { stage.close() }
            let store = companion(stage, place: .apps)
            await store.start()
            await store.loadApps()
            await store.installApps(["almanac"])
            #expect(store.apps.job == nil)
            #expect(store.apps.refusal?.sentence == sentence)
            #expect(store.apps.refusal?.kind == RefusalKind(rawValue: kind))
        }
    }

    @Test("An install is followed to its end, the lists are read again, and the reader is marked as wanting an eject")
    func installs() async {
        let board = Board([
            "GET /api/state": .json(200, withCobalt),
            "GET /api/apps": .json(200, installed),
            "POST /api/apps/catalog": .json(200, catalog),
            "POST /api/apps/install": .json(200, #"{"job": 5}"#),
        ])
        board.inTurn("GET /api/job", [
            .json(200, jobJSON(id: 5, title: "Installing an app", running: true, text: "Almanac: fetching\n", next: 18)),
            .json(200, jobJSON(id: 5, title: "Installing an app", running: false, ok: "true", text: "Almanac 1.0.0 installed.\n", next: 43)),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage, place: .apps)
        await store.start()
        await store.loadApps()
        await store.installApps(["almanac"])
        #expect(store.apps.job?.running == true)
        #expect(store.apps.changed == false)
        let before = stage.asked.filter { $0.path == "/api/apps" }.count
        await store.tick()
        #expect(store.apps.job?.ok == true)
        #expect(store.apps.changed)
        #expect(stage.asked.filter { $0.path == "/api/apps" }.count == before + 1)
    }

    @Test("Removing an app says its data is kept, and removing one that is no longer there says that")
    func removes() async throws {
        let board = Board([
            "GET /api/state": .json(200, withCobalt),
            "GET /api/apps": .json(200, installed),
            "POST /api/apps/catalog": .json(200, catalog),
            "POST /api/apps/remove": .json(200, #"{"apps": [], "removed": {"id": "rss", "title": "Feeds"}}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage, place: .apps)
        await store.start()
        await store.loadApps()
        let feeds = store.shelf.installed[0].app
        let pin = try #require(store.appsPin)
        board["GET /api/apps"] = .json(200, #"{"apps": []}"#)
        await store.removeApp(id: feeds.id, title: feeds.title, on: pin)
        #expect(store.apps.said == "Feeds is removed. Its data is kept.")
        #expect(store.apps.changed)
        #expect(store.shelf.installed.isEmpty)
        #expect(store.apps.removing == nil)

        board["POST /api/apps/remove"] = .json(404, refusal("not_found", "Feeds is not installed on this reader."))
        await store.removeApp(id: feeds.id, title: feeds.title, on: pin)
        #expect(store.apps.refusal?.kind == .notFound)
        #expect(store.apps.refusal?.sentence == "Feeds is not installed on this reader.")
    }

    @Test("A removal asked about a reader on Wi-Fi is not sent to a reader plugged in while the question was open")
    func removalStaysWithItsReader() async throws {
        let saved = #""saved": [{"name": "clara", "volume": null}]"#
        let board = Board([
            "GET /api/state": .json(200, stateJSON(more: saved)),
            "POST /api/readers/find": .json(200, #"{"found": [{"name": "clara", "address": "192.168.1.23", "moved_from": null}], "saved": [{"name": "clara", "volume": null}]}"#),
            "GET /api/apps": .json(200, installed),
            "POST /api/apps/catalog": .json(200, catalog),
            "POST /api/apps/remove": .json(200, #"{"apps": [], "removed": {"id": "rss", "title": "Feeds"}}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage, place: .apps)
        await store.start()
        await store.lookForSavedReaders()
        await store.loadApps()
        // The question opens about the reader on Wi-Fi.
        let pin = try #require(store.appsPin)
        #expect(pin.reader == .wifi("clara"))
        // Another reader is plugged in before the owner answers.
        board["GET /api/state"] = .json(200, stateJSON(readers: readerJSON(volume: "/Volumes/ReaderB", standing: "current", cobalt: "0.3.37"), more: saved))
        await store.refresh()
        #expect(store.appsTarget?.plugged?.volume == "/Volumes/ReaderB")
        await store.removeApp(id: "rss", title: "Feeds", on: pin)
        #expect(!stage.asked.contains { $0.path == "/api/apps/remove" })
        #expect(store.apps.refusal?.sentence == "Nothing was removed: the reader changed while the question was open.")
        #expect(store.apps.removing == nil)
        #expect(store.apps.said.isEmpty)
    }

    @Test("A removal asked about one reader on the cable is not carried out on another that took its volume")
    func removalRefusesAnotherReaderOnTheSameVolume() async throws {
        let board = Board([
            "GET /api/state": .json(200, withCobalt),
            "GET /api/apps": .json(200, installed),
            "POST /api/apps/catalog": .json(200, catalog),
            "POST /api/apps/remove": .json(200, #"{"apps": [], "removed": {"id": "rss", "title": "Feeds"}}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage, place: .apps)
        await store.start()
        await store.loadApps()
        let pin = try #require(store.appsPin)
        // The first reader is unplugged and a different model mounts under
        // the same name, as every Kobo does by default.
        board["GET /api/state"] = .json(200, stateJSON(readers: readerJSON(model: "Kobo Libra 2", standing: "current", cobalt: "0.3.37")))
        await store.refresh()
        #expect(store.appsTarget?.plugged?.volume == "/Volumes/KOBOeReader")
        await store.removeApp(id: "rss", title: "Feeds", on: pin)
        #expect(!stage.asked.contains { $0.path == "/api/apps/remove" })
        #expect(store.apps.refusal?.kind == .gone)

        // The first reader plugged back in is the one the question was
        // about, and the removal goes to it.
        board["GET /api/state"] = .json(200, withCobalt)
        await store.refresh()
        await store.removeApp(id: "rss", title: "Feeds", on: pin)
        let asked = try #require(stage.asked.first { $0.path == "/api/apps/remove" })
        #expect(try JSONSerialization.jsonObject(with: asked.body) as? [String: String] == ["volume": "/Volumes/KOBOeReader", "id": "rss"])
    }

    @Test("The lists belong to one reader and one Cobalt, and are dropped when either changes")
    func listsFollowTheReader() async {
        let board = Board([
            "GET /api/state": .json(200, withCobalt),
            "GET /api/apps": .json(200, installed),
            "POST /api/apps/catalog": .json(200, catalog),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage, place: .apps)
        await store.start()
        store.search("feed")
        await store.loadApps()
        #expect(store.apps.installed != nil)
        board["GET /api/state"] = .json(200, stateJSON())
        await store.refresh()
        #expect(store.apps.installed == nil)
        #expect(store.apps.catalog == nil)
        #expect(store.apps.key == "")
        // What was typed in the search field is the owner's and is kept.
        #expect(store.apps.query == "feed")
    }

    @Test("Going to a place from a menu or a shortcut puts away the app panel that was open over it")
    func placePutsThePanelAway() async {
        let stage = StandIn.stage(StandIn.routes(["GET /api/state": .json(200, withCobalt)]))
        defer { stage.close() }
        let store = companion(stage, place: .apps)
        await store.start()
        store.panel = .frame
        store.place = .send
        #expect(store.panel == nil)
        // Going to the place already behind the panel puts it away too,
        // since that place is the one the command is about to change.
        store.panel = .frame
        store.place = .send
        #expect(store.panel == nil)
        store.panel = .frame
        store.open(errand: .update)
        #expect(store.panel == nil)
        #expect(store.place == .reader)
    }

    @Test("Installing and removing an app over Wi-Fi keeps the sidebar's panels in step with the reader")
    func panelsFollowAppChanges() async throws {
        await PanelMemoryLease.take()
        defer { PanelMemoryLease.end() }
        // A reader name no other test uses: the memory is one global store,
        // and other Apps tests running alongside record their own reader's apps.
        let saved = #""saved": [{"name": "clara-panels", "volume": null}]"#
        let frame = #"{"apps": [{"id": "frame", "title": "Frame", "summary": "Shows photos.", "version": "1.0.0", "installed_version": "1.0.0"}]}"#
        let board = Board([
            "GET /api/state": .json(200, stateJSON(more: saved)),
            "POST /api/readers/find": .json(200, #"{"found": [{"name": "clara-panels", "address": "192.168.1.23", "moved_from": null}], "saved": [{"name": "clara-panels", "volume": null}]}"#),
            "GET /api/apps": .json(200, frame),
            "POST /api/apps/catalog": .json(200, catalog),
            "POST /api/apps/remove": .json(200, #"{"apps": [], "removed": {"id": "frame", "title": "Frame"}}"#),
            "POST /api/apps/install": .json(200, #"{"job": 12}"#),
            "GET /api/job": .json(200, jobJSON(id: 12, title: "Installing an app", running: false, ok: "true", text: "Installed Frame 1.0.0.\n", next: 24, volume: nil)),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage, place: .apps)
        await store.start()
        await store.lookForSavedReaders()
        await store.loadApps()
        #expect(store.panels.reader == "clara-panels")
        #expect(store.panelApps == [.frame])
        store.panel = .frame
        #expect(store.shownPanel == .frame)

        board["GET /api/apps"] = .json(200, #"{"apps": []}"#)
        await store.removeApp(id: "frame", title: "Frame", on: try #require(store.appsPin))
        #expect(store.panelApps.isEmpty)
        #expect(store.shownPanel == nil)
        // What the sidebar shows for a reader asleep later is the list as
        // it stands after the removal.
        #expect(PanelMemory.apps(of: "clara-panels")?.apps == [])

        board["GET /api/apps"] = .json(200, frame)
        await store.installApps(["frame"])
        #expect(store.panelApps == [.frame])
        #expect(PanelMemory.apps(of: "clara-panels")?.apps == ["frame"])
    }
}

@MainActor
@Suite("Send to Kobo, and the browsers it is set up in")
struct SendPlaceTests {
    let base: [String: StandIn.Reply] = [
        "GET /api/state": .json(200, oneReaderState),
        "GET /api/send": .json(200, #"{"readers": [{"name": "kobo", "paired": true}], "waiting": [{"title": "Tides", "site": "example.org"}]}"#),
    ]

    func file(_ name: String, bytes: Int) throws -> URL {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("cobalt-test-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let url = folder.appendingPathComponent(name)
        try Data(repeating: 0x41, count: bytes).write(to: url)
        return url
    }

    @Test("What is asked for before the kobo command answers comes back empty and blames nothing, and is answered when asked again on each connection")
    func askedBeforeConnecting() async {
        let board = Board(base)
        board["GET /api/browsers"] = .json(200, #"{"browsers": [{"id": "chrome", "title": "Chrome", "set_up": false, "step": ""}]}"#)
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)

        // Settings can be open before there is a server behind the window.
        // Its loads then have nobody to ask. They record no problem, so
        // nothing but asking again will ever fill the pane.
        await store.loadSend()
        await store.loadBrowsers()
        #expect(store.send.info == nil)
        #expect(store.send.infoProblem == nil)
        #expect(store.browser.list == nil)
        #expect(store.browser.problem == nil)
        #expect(stage.asked.isEmpty)

        // What a pane does: ask again whenever the link becomes connected.
        var asks: [Task<Void, Never>] = []
        let watching = store.$link.sink { link in
            guard link == .connected else { return }
            asks.append(Task { @MainActor in
                await store.loadSend()
                await store.loadBrowsers()
            })
        }
        defer { watching.cancel() }
        await store.start()
        for ask in asks { await ask.value }
        #expect(asks.count == 1)
        #expect(store.send.info?.waiting.map(\.title) == ["Tides"])
        #expect(store.browser.list?.map(\.id) == ["chrome"])

        // The command stops and is started again. What the panes hold is
        // from before, and the same asking brings them up to date.
        store.serverStopped(said: "")
        #expect(store.link != .connected)
        board["GET /api/send"] = .json(200, #"{"readers": [{"name": "kobo", "paired": true}], "waiting": []}"#)
        board["GET /api/browsers"] = .json(200, #"{"browsers": [{"id": "chrome", "title": "Chrome", "set_up": true, "step": ""}]}"#)
        await store.start()
        for ask in asks { await ask.value }
        #expect(asks.count == 2)
        #expect(store.send.info?.waiting.isEmpty == true)
        #expect(store.browser.list?.first?.setUp == true)
    }

    @Test("What was done to keep Sync on the reader answered is said once, and said again only when something new is done")
    func helperSaidOnce() async {
        let board = Board(base)
        board["GET /api/send"] = .json(200, #"{"readers": [{"name": "kobo", "paired": true}], "waiting": [], "helper": {"id": 1, "said": "Updated the reader's pairing: this Mac is now at 192.168.1.40.", "trouble": false}}"#)
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        await store.loadSend()
        #expect(store.send.helperSaid?.said == "Updated the reader's pairing: this Mac is now at 192.168.1.40.")
        #expect(store.send.helperSaid?.trouble == false)

        // The place that said it is left, and opened again: the same thing
        // is not said twice.
        store.helperSaidShown()
        await store.loadSend()
        #expect(store.send.helperSaid == nil)

        board["GET /api/send"] = .json(200, #"{"readers": [{"name": "kobo", "paired": true}], "waiting": [], "helper": {"id": 2, "said": "The Sync helper did not start: no helper.", "trouble": true}}"#)
        await store.loadSend()
        #expect(store.send.helperSaid?.trouble == true)

        // A server from before the keeper says nothing about it.
        board["GET /api/send"] = .json(200, #"{"readers": [{"name": "kobo", "paired": true}], "waiting": []}"#)
        store.helperSaidShown()
        await store.loadSend()
        #expect(store.send.helperSaid == nil)
        #expect(store.send.info?.helper == nil)
    }

    @Test("Browsers are listed with what each still needs, and removing one says what is left to do by hand")
    func browsers() async {
        let board = Board([
            "GET /api/state": .json(200, oneReaderState),
            "GET /api/browsers": .json(200, #"{"browsers": [{"id": "chrome", "title": "Chrome", "set_up": false, "step": ""}]}"#),
            "POST /api/browsers/setup": .json(200, #"{"browsers": [{"id": "chrome", "title": "Chrome", "set_up": true, "step": "Chrome: open chrome://extensions and pick\n  /Users/me/.config/kobo/clip/extension"}], "said": "Registered."}"#),
            "POST /api/browsers/remove": .json(200, #"{"browsers": [{"id": "chrome", "title": "Chrome", "set_up": false, "step": ""}], "said": "Removed."}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage, place: .send)
        await store.start()
        await store.loadBrowsers()
        let chrome = store.browser.list![0]
        await store.change(browser: chrome, setUp: true)
        #expect(store.browser.list?[0].setUp == true)
        #expect(store.browser.busy == nil)
        // What was just asked for is said once, to the owner who asked.
        #expect(store.browser.said["chrome"] == "Send to Kobo adds Send page, Send link and Send selection to the right-click menu.")
        await store.change(browser: chrome, setUp: false)
        #expect(store.browser.said["chrome"] == "Remove the extension on Chrome’s own extensions page too.")

        board["POST /api/browsers/setup"] = .json(500, refusal("failed", "Chrome's folder could not be written to."))
        await store.change(browser: chrome, setUp: true)
        #expect(store.browser.refusal?.sentence == "Chrome's folder could not be written to.")
        // Reading the list again leaves the reason where the owner can read it.
        await store.loadBrowsers()
        #expect(store.browser.refusal?.sentence == "Chrome's folder could not be written to.")
        #expect(store.browser.problem == nil)
    }

    @Test("A file too large or empty is turned away before any of it is sent")
    func refusedLocally() async throws {
        let small = #"{"api": 1, "computer": {"kobo": "0.3.37", "upload_limit": 10}, "readers": []}"#
        let stage = StandIn.stage(StandIn.routes(["GET /api/state": .json(200, small)]))
        defer { stage.close() }
        let store = companion(stage, place: .send)
        await store.start()
        await store.offer(file: try file("Everything.cbz", bytes: 11))
        #expect(store.send.file == .idle(problem: "Everything.cbz is too large to send here. Use kobo send in Terminal for files over 10 bytes."))
        await store.offer(file: try file("empty.md", bytes: 0))
        #expect(store.send.file == .idle(problem: "empty.md is empty. Choose a different file."))
        await store.offer(file: FileManager.default.temporaryDirectory)
        if case .idle(let problem) = store.send.file { #expect(problem.hasSuffix("is a folder. Send the files in it one at a time.")) } else { Issue.record("a folder is turned away") }
        await store.offer(file: URL(fileURLWithPath: "/nonexistent/cobalt-test/Gone.pdf"))
        #expect(store.send.file == .idle(problem: "Gone.pdf could not be read. Check that it is still where it was."))
        #expect(stage.asked.map(\.path) == ["/api/state"])
    }

    @Test("A file the reader has no app for, or the server finds too large, is refused in the server's words")
    func refusedByServer() async throws {
        for (kind, status, sentence) in [("unsupported_file", 422, "No app on the reader takes .xyz files."), ("too_large", 413, "That file is larger than this window sends.")] {
            var routes = base
            routes["POST /api/send/file"] = .json(status, refusal(kind, sentence))
            let stage = StandIn.stage(StandIn.routes(routes))
            defer { stage.close() }
            let store = companion(stage, place: .send)
            await store.start()
            await store.offer(file: try file("Thing.xyz", bytes: 5))
            #expect(store.send.file == .idle(problem: sentence))
            #expect(store.send.job == nil)
        }
    }

    @Test("A file one app takes is sent without a question, and what the command says is shown")
    func plainFile() async throws {
        var routes = base
        routes["POST /api/send/file"] = .json(200, #"{"upload": 7, "name": "Winter.cbz", "bytes": 5, "app": {"name": "panels", "title": "Panels", "purpose": "comics", "replaces": null}}"#)
        routes["POST /api/send/start"] = .json(200, #"{"job": 8}"#)
        routes["GET /api/job"] = .json(200, jobJSON(id: 8, title: "Sending Winter.cbz", running: false, ok: "true", text: "preparing Winter.cbz for Panels\nSent Winter.cbz to Panels on kobo.\n", next: 66, kind: "send", volume: nil))
        let stage = StandIn.stage(StandIn.routes(routes))
        defer { stage.close() }
        let store = companion(stage, place: .send)
        await store.start()
        await store.offer(file: try file("Winter.cbz", bytes: 5))
        #expect(store.send.jobFor == .file)
        #expect(store.send.job?.ok == true)
        #expect(store.send.file == .idle(problem: ""))
        let start = stage.asked.first { $0.path == "/api/send/start" }!
        #expect(try JSONSerialization.jsonObject(with: start.body) as? [String: Int] == ["upload": 7])
        // The queue is read again once a send has finished.
        #expect(stage.asked.last?.path == "/api/send")
        // The picker remains available. An invalid second file replaces the receipt.
        await store.offer(file: try file("empty.md", bytes: 0))
        #expect(store.send.job == nil)
        #expect(store.send.jobFor == nil)
        #expect(store.send.file == .idle(problem: "empty.md is empty. Choose a different file."))
    }

    @Test("A file more than one app could take waits for the owner to choose, and one that replaces something waits to be told it may")
    func questions() async throws {
        var routes = base
        routes["POST /api/send/file"] = .json(200, #"{"upload": 7, "name": "Sonata.pdf", "bytes": 5, "choices": [{"name": "musicstand", "title": "Music Stand", "purpose": "scores", "replaces": null}, {"name": "frame", "title": "Frame", "purpose": "a photo", "replaces": "photo"}]}"#)
        routes["POST /api/send/start"] = .json(200, #"{"job": 8}"#)
        routes["GET /api/job"] = .json(200, jobJSON(id: 8, title: "Sending Sonata.pdf", running: true, kind: "send", volume: nil))
        let stage = StandIn.stage(StandIn.routes(routes))
        defer { stage.close() }
        let store = companion(stage, place: .send)
        await store.start()
        let score = try file("Sonata.pdf", bytes: 5)
        await store.offer(file: score)
        #expect(store.send.file == .pdf(score))
        store.cancelFile()
        #expect(store.send.file == .idle(problem: ""))
        await store.offer(file: score, original: true)
        guard case .asking(let upload, let to) = store.send.file else { Issue.record("the owner is asked"); return }
        #expect(upload.choices?.count == 2)
        #expect(to == nil)
        // Nothing is sent until something is chosen.
        await store.confirmFile()
        #expect(!stage.asked.contains { $0.path == "/api/send/start" })
        store.choose(app: "frame")
        await store.confirmFile()
        let start = stage.asked.first { $0.path == "/api/send/start" }!
        let body = try JSONSerialization.jsonObject(with: start.body) as? [String: AnyHashable]
        #expect(body == ["upload": 7, "to": "frame", "replace": true])
        #expect(store.send.job?.running == true)

        // While that is going, another file is turned away and the first is left alone.
        await store.offer(file: try file("Other.pdf", bytes: 5))
        #expect(store.send.file == .idle(problem: "Something is still being sent. Other.pdf can go when it has finished."))
        #expect(store.send.job?.id == 8)
    }

    @Test("What was typed is checked before it is sent as a web address")
    func addresses() async {
        var routes = base
        routes["POST /api/send/address"] = .json(200, #"{"job": 9}"#)
        routes["GET /api/job"] = .json(200, jobJSON(id: 9, title: "Sending an article", running: false, ok: "true", text: "Waiting for your Kobo: Tides. Your Kobo did not answer. It may be asleep or away from Wi-Fi. It goes over when the reader is next on Wi-Fi, if background sending is on or Cobalt is open, and at once with kobo queue send.\n", next: 200, kind: "send", volume: nil))
        let stage = StandIn.stage(StandIn.routes(routes))
        defer { stage.close() }
        let store = companion(stage, place: .send)
        await store.start()
        #expect(await store.send(address: "example.org") == false)
        #expect(store.send.addressProblem == "Enter a web address that starts with http:// or https://.")
        #expect(!stage.asked.contains { $0.method == "POST" })
        #expect(await store.send(address: " https://example.org/tides "))
        #expect(store.send.addressProblem == "")
        #expect(store.send.jobFor == .address)
        // A reader that is asleep is not a failure: the article waits.
        #expect(store.send.job?.ok == true)
        #expect(store.send.job?.text.hasPrefix("Waiting for your Kobo: Tides.") == true)
    }

    @Test("Sending what is waiting with no reader saved fails with the command's reason under the queue")
    func queue() async {
        var routes = base
        routes["POST /api/send/queue"] = .json(200, #"{"job": 10}"#)
        routes["GET /api/job"] = .json(200, jobJSON(id: 10, title: "Sending what is waiting", running: false, ok: "false", text: "kobo: Still waiting for your Kobo: 1 article. Your Kobo did not answer. It may be asleep or away from Wi-Fi.\n", next: 99, kind: "send", volume: nil))
        let stage = StandIn.stage(StandIn.routes(routes))
        defer { stage.close() }
        let store = companion(stage, place: .send)
        await store.start()
        await store.loadSend()
        #expect(store.send.info?.waiting.map(\.title) == ["Tides"])
        await store.sendQueue()
        #expect(store.send.jobFor == .queue)
        #expect(store.send.job?.failed == true)
        #expect(Said.failure(store.send.job!.text).hasPrefix("Still waiting for your Kobo: 1 article."))
    }

    /// What the server lists when a book and an article are waiting.
    static let twoWaiting = #"""
    {"readers": [{"name": "kobo", "paired": true}],
     "waiting": [{"number": 1, "id": "a1", "title": "Tides", "file": "Tides.epub", "kind": "article", "bytes": 412000, "site": "example.org", "reader": null, "since": 1795165200},
                 {"number": 2, "id": "b1", "title": "Middlemarch", "file": "Middlemarch.epub", "kind": "book", "bytes": 1240000, "site": null, "reader": "kobo", "since": 1795082400}],
     "background": {"supported": true, "on": false, "why": null},
     "reached": {"reader": "kobo", "at": 1795003200}}
    """#

    @Test("A waiting book is taken out of the queue by the name the server gave it, and the list is the server's answer")
    func removing() async throws {
        var routes = base
        routes["GET /api/send"] = .json(200, Self.twoWaiting)
        routes["POST /api/send/forget"] = .json(200, #"{"readers": [{"name": "kobo", "paired": true}], "waiting": [{"id": "a1", "title": "Tides", "kind": "article"}], "background": {"supported": true, "on": false}}"#)
        let stage = StandIn.stage(StandIn.routes(routes))
        defer { stage.close() }
        let store = companion(stage, place: .send)
        await store.start()
        await store.loadSend()
        let book = try #require(store.send.info?.waiting.last)
        #expect(book.kind == .book)
        #expect(book.reader == "kobo")
        await store.forget(waiting: book)
        let asked = try #require(stage.asked.first { $0.path == "/api/send/forget" })
        #expect(try JSONSerialization.jsonObject(with: asked.body) as? [String: String] == ["id": "b1"])
        #expect(store.send.info?.waiting.map(\.id) == ["a1"])
        #expect(store.send.removing == nil)
        #expect(store.send.queueProblem == "")
    }

    @Test("A thing half way to the reader is not removed, and the server's reason is said under the list")
    func removingMidDelivery() async throws {
        var routes = base
        routes["GET /api/send"] = .json(200, Self.twoWaiting)
        routes["POST /api/send/forget"] = .json(409, #"{"error": "A delivery to your Kobo is under way. Remove it when that has finished.", "kind": "busy"}"#)
        let stage = StandIn.stage(StandIn.routes(routes))
        defer { stage.close() }
        let store = companion(stage, place: .send)
        await store.start()
        await store.loadSend()
        await store.forget(waiting: try #require(store.send.info?.waiting.last))
        #expect(store.send.info?.waiting.count == 2)
        #expect(store.send.queueProblem == "A delivery to your Kobo is under way. Remove it when that has finished.")
    }

    @Test("A list from a kobo command that cannot remove things offers no removing")
    func olderCommand() async throws {
        let stage = StandIn.stage(StandIn.routes(base))
        defer { stage.close() }
        let store = companion(stage, place: .send)
        await store.start()
        await store.loadSend()
        let article = try #require(store.send.info?.waiting.first)
        #expect(!article.removable)
        #expect(article.kind == .article)
        #expect(store.send.info?.background == nil)
        await store.forget(waiting: article)
        #expect(!stage.asked.contains { $0.method == "POST" })
    }

    @Test("Background sending is turned on by asking, shows what the server then says, and a refusal leaves it as it was")
    func background() async throws {
        var routes = base
        routes["GET /api/send"] = .json(200, Self.twoWaiting)
        routes["POST /api/send/background"] = .json(200, #"{"readers": [{"name": "kobo"}], "waiting": [], "background": {"supported": true, "on": true}}"#)
        let stage = StandIn.stage(StandIn.routes(routes))
        defer { stage.close() }
        let store = companion(stage, place: .send)
        await store.start()
        await store.loadSend()
        #expect(store.send.info?.background?.on == false)
        await store.setBackgroundSending(true)
        let asked = try #require(stage.asked.first { $0.path == "/api/send/background" })
        #expect(try JSONSerialization.jsonObject(with: asked.body) as? [String: Bool] == ["on": true])
        #expect(store.send.info?.background?.on == true)
        #expect(store.send.backgroundProblem == "")

        routes["POST /api/send/background"] = .json(500, #"{"error": "The system would not start background sending (launchctl bootstrap failed).", "kind": "failed"}"#)
        let refusing = StandIn.stage(StandIn.routes(routes))
        defer { refusing.close() }
        let second = companion(refusing, place: .send)
        await second.start()
        await second.loadSend()
        await second.setBackgroundSending(true)
        #expect(second.send.info?.background?.on == false)
        #expect(second.send.backgroundProblem.hasPrefix("The system would not start background sending"))
        #expect(!second.send.settingBackground)
    }

    @Test("A window opened while things are being sent picks each up in the part of the place it belongs to")
    func resumes() async {
        let titles: [(String, SendPart)] = [("Sending Winter.cbz", .file), ("Sending an article", .address), ("Sending what is waiting", .queue), ("Sending waiting articles", .queue)]
        for (title, part) in titles {
            let stage = StandIn.stage(StandIn.routes([
                "GET /api/state": .json(200, stateJSON(jobs: #"{"id": 2, "kind": "send", "title": "\#(title)", "running": true, "ok": null}, {"id": 3, "kind": "reader", "title": "Installing apps", "running": true, "ok": null, "volume": "/Volumes/KOBOeReader"}"#)),
            ]))
            defer { stage.close() }
            let store = companion(stage)
            await store.start()
            #expect(store.send.jobFor == part)
            #expect(store.send.job?.id == 2)
            // An app install shares the reader's queue and is shown in Apps.
            #expect(store.apps.job?.id == 3)
            #expect(store.reader.job == nil)
        }
    }

    @Test("A file part way up is the one thing quitting really loses, and the question says so")
    func quittingMidUpload() async throws {
        var routes = base
        routes["POST /api/send/file"] = .silence
        let stage = StandIn.stage(StandIn.routes(routes))
        defer { stage.close() }
        let store = Companion(place: .send) { .success(stage.client(patience: Patience(everything: 1))) }
        await store.start()
        let url = try file("Winter.cbz", bytes: 5)
        let sending = Task { await store.offer(file: url) }
        for _ in 0..<50 where store.quitQuestion == nil { try await Task.sleep(nanoseconds: 10_000_000) }
        #expect(store.quitQuestion?.title == "Winter.cbz is still uploading.")
        #expect(store.quitQuestion?.detail == "Quitting cancels the upload. The file won’t be sent.")
        await sending.value
        // The upload timed out, which is said where the file was offered.
        #expect(store.send.file == .idle(problem: "Cobalt’s helper took too long to respond. Try again."))
        #expect(store.quitQuestion == nil)
    }

    @Test("macOS keeping the reader or the network away is put into words that name the right switch")
    func privacy() {
        let own = Privacy.blocked(volume: "/Volumes/KOBOeReader", origin: .finder)
        #expect(own.headline == "macOS blocked USB access for Cobalt.")
        #expect(own.detail == "In System Settings → Privacy & Security → Files and Folders, allow Cobalt to access removable volumes.")
        let terminal = Privacy.blocked(volume: "/Volumes/KOBOeReader", origin: .terminal)
        #expect(terminal.detail.contains("allow that terminal to access removable volumes"))
        #expect(Privacy.looksKeptOffNetwork("kobo: could not reach 192.168.1.20: No route to host (os error 65)"))
        #expect(!Privacy.looksKeptOffNetwork("kobo: No reader is saved yet."))
        #expect(Privacy.localNetwork(origin: .finder).detail.contains("Local Network"))
    }
}

@Suite("Where an install has got to")
struct InstallStageTests {
    func job(_ title: String, said: String) -> FollowedJob {
        var job = FollowedJob(id: 3, kind: .reader, title: title, volume: "/Volumes/KOBOeReader", began: Date())
        job.text = said
        return job
    }

    func states(_ said: String, title: String = "Installing Cobalt") -> [JobScene.Stage.State] {
        JobScene.scene(for: job(title, said: said), state: nil, now: Date()).stages.map(\.state)
    }

    @Test("An install is four things that happen in order, and the list shows which one is happening")
    func advances() {
        #expect(states("") == [.current, .waiting, .waiting, .waiting])
        let ready = String(setupSaid[..<setupSaid.range(of: "Set up /Volumes")!.lowerBound])
        #expect(states(ready) == [.done, .current, .waiting, .waiting])
        let written = String(setupSaid[..<setupSaid.range(of: "  · volume ejected")!.lowerBound])
        #expect(states(written) == [.done, .done, .current, .waiting])
        let ejected = String(setupSaid[..<setupSaid.range(of: "The reader is back")!.lowerBound])
        #expect(states(ejected) == [.done, .done, .done, .current])
        #expect(states(setupSaid) == [.done, .done, .done, .done])
        #expect(JobScene.scene(for: job("Updating Cobalt", said: ""), state: nil, now: Date()).stages.map(\.title) == [
            "Checking your Kobo", "Copying Cobalt to your Kobo", "Ejecting your Kobo", "Finding your Kobo on Wi-Fi",
        ])
    }

    @Test("A job that is not an install has no such list, and everything any job said is kept to be opened")
    func onlyInstalls() {
        #expect(states("anything", title: "Removing Cobalt").isEmpty)
        #expect(states("anything", title: "Installing apps").isEmpty)
        let scene = JobScene.scene(for: job("Installing Cobalt", said: setupSaid), state: nil, now: Date())
        #expect(scene.said == Said.reflow(setupSaid))
        #expect(scene.turned)
        #expect(JobScene.scene(for: job("Installing Cobalt", said: "found Kobo Clara BW\n"), state: nil, now: Date()).turned == false)
    }
}

@MainActor
@Suite("A first install, from plugging in to saved")
struct FirstRunTests {
    func setup(_ stage: String, waited: Int = 0, more: String = "") -> String {
        #"{"stage": "\#(stage)", "waited": \#(waited), "limit": 300\#(more.isEmpty ? "" : ", " + more)}"#
    }

    func running(_ stage: String) -> String {
        #"{"id": 3, "kind": "reader", "title": "Installing Cobalt", "running": true, "ok": null, "volume": "/Volumes/KOBOeReader", "setup": \#(setup(stage))}"#
    }

    func report(_ stage: String, running: Bool, ok: String = "null", waited: Int = 0, more: String = "") -> String {
        #"{"id": 3, "kind": "reader", "title": "Installing Cobalt", "running": \#(running), "ok": \#(ok), "text": "", "next": 0, "volume": "/Volumes/KOBOeReader", "setup": \#(setup(stage, waited: waited, more: more))}"#
    }

    @Test("What the server adds for a first install is read, and a server that does not send it is still understood")
    func decodes() {
        let state: ServerState = decoded(stateJSON(readers: readerJSON(more: #""saved_as": "kobo", "menu_corner": "top left""#), jobs: running("finding"), more: #""saved": [{"name": "kobo", "volume": "/Volumes/KOBOeReader"}, {"name": "study", "volume": null}], "awaiting": true"#))
        #expect(state.saved?.map(\.name) == ["kobo", "study"])
        #expect(state.saved?[1].volume == nil)
        #expect(state.awaiting)
        #expect(state.readers[0].savedAs == "kobo")
        #expect(state.readers[0].menuCorner == "top left")
        #expect(state.jobs[0].setup?.stage == .finding)
        #expect(state.jobs[0].setup?.limit == 300)
        let older: ServerState = decoded(stateJSON(readers: readerJSON()))
        #expect(older.saved == nil)
        #expect(older.awaiting == false)
        #expect(older.readers[0].savedAs == nil)
        // A stage this build has not heard of is kept as that, not refused.
        let odd: JobReport = decoded(report("polishing", running: true))
        #expect(odd.setup?.stage == .unknown)
    }

    @Test("The steps tick off as the server says each is behind it, and a window opened part way starts at the right one")
    func stagesFollowTheServer() async {
        let board = Board(["GET /api/state": .json(200, stateJSON(jobs: running("writing"), more: #""saved": []"#)), "GET /api/job": .json(200, report("writing", running: true))])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        // Found running when the window opened, with how far it had got.
        #expect(store.reader.job?.setup?.stage == .writing)
        func states() -> [JobScene.Stage.State] { JobScene.scene(for: store.reader.job!, state: store.state, now: Date()).stages.map(\.state) }
        #expect(states() == [.current, .waiting, .waiting, .waiting])
        for (said, expected): (String, [JobScene.Stage.State]) in [
            ("eject", [.done, .current, .waiting, .waiting]),
            ("finding", [.done, .done, .current, .waiting]),
            ("securing", [.done, .done, .done, .current]),
        ] {
            board["GET /api/job"] = .json(200, report(said, running: true, waited: 40))
            await store.tick()
            #expect(states() == expected, "\(said)")
        }
        board["GET /api/job"] = .json(200, report("ready", running: false, ok: "true", more: #""saved_as": "kobo", "secured": true"#))
        await store.tick()
        #expect(states() == [.done, .done, .done, .done])
        #expect(store.reader.job?.setup?.savedAs == "kobo")
        #expect(JobScene.scene(for: store.reader.job!, state: store.state, now: Date()).stages.map(\.title) == ["Copying Cobalt to your Kobo", "Ejecting your Kobo", "Finding your Kobo on Wi-Fi", "Pairing with this Mac"])
    }

    @Test("Finishing setup selects the newly paired Kobo and its Wi-Fi app list")
    func finishSetupWithSecondReader() async {
        let saved = #"[{"name":"old"},{"name":"new"}]"#
        let board = Board([
            "GET /api/state": .json(200, stateJSON(jobs: running("finding"), more: #""saved": [{"name":"old"}]"#)),
            "GET /api/job": .json(200, report("ready", running: false, ok: "true", more: #""saved_as": "new", "secured": true"#)),
            "GET /api/send": .json(200, #"{"readers": \#(saved)}"#),
            "POST /api/readers/find": .json(200, #"{"saved":[{"name":"old"}],"found":[{"name":"old","address":"192.168.1.2"}]}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        await store.lookForSavedReaders()
        #expect(store.wifiAppsReader == "old")
        board["GET /api/state"] = .json(200, stateJSON(more: #""saved": \#(saved)"#))
        board["POST /api/readers/find"] = .json(200, #"{"saved":\#(saved),"found":[{"name":"old","address":"192.168.1.2"},{"name":"new","address":"192.168.1.3"}]}"#)
        await store.tick()
        await store.lookForSavedReaders()
        await store.dismissReaderJob()
        #expect(store.send.reader == "new")
        #expect(store.panelReader == "new")
        #expect(store.appsTarget == .wifi("new"))
        #expect(store.apps.key == store.appsTarget?.key)
    }

    @Test("A reader that is not found is looked for again when asked, and a look that cannot start says why")
    func lookingAgain() async {
        let board = Board([
            "GET /api/state": .json(200, stateJSON(more: #""saved": [], "awaiting": true"#)),
            "POST /api/reader/find": .json(200, #"{"job": 3}"#),
            "GET /api/job": .json(200, report("finding", running: true, waited: 5)),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        // Nothing is running and a reader is owed: the place says so and offers to look.
        #expect(store.awaitingReader)
        await store.lookAgain()
        #expect(store.reader.job?.setup?.stage == .finding)
        #expect(store.awaitingReader == false)
        #expect(String(decoding: stage.asked.last { $0.path == "/api/reader/find" }!.body, as: UTF8.self) == "{}")

        await store.dismissReaderJob()
        board["POST /api/reader/find"] = .json(409, refusal("refused", "No reader is waiting to be found."))
        await store.lookAgain()
        #expect(store.reader.job == nil)
        #expect(store.reader.error == "No reader is waiting to be found.")
    }

    @Test("A Kobo plugged in for twenty seconds without connecting is given the two real causes, and not before")
    func stuckOnConnect() async {
        let board = Board(["GET /api/state": .json(200, stateJSON(more: #""attached": 1"#))])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let clock = Clock()
        let store = companion(stage, clock: clock)
        await store.start()
        #expect(store.connectStuck == false)
        clock.pass(19)
        await store.refresh()
        #expect(store.connectStuck == false)
        clock.pass(2)
        #expect(store.connectStuck)
        // Connected: the count is over, and starts afresh for the next one.
        board["GET /api/state"] = .json(200, stateJSON(readers: readerJSON()))
        await store.refresh()
        #expect(store.connectStuck == false)
        #expect(FirstRun.connectCauses.count == 2)
    }

    @Test("A reader with Cobalt that this computer was never linked to is offered linking, only by a server that keeps the list")
    func linking() async {
        let unlinked = readerJSON(standing: "current", cobalt: "0.3.37")
        let knows = StandIn.stage(StandIn.routes(["GET /api/state": .json(200, stateJSON(readers: unlinked, more: #""saved": []"#))]))
        defer { knows.close() }
        let store = companion(knows)
        await store.start()
        #expect(store.needsLinking(store.chosen.reader!))

        let silent = StandIn.stage(StandIn.routes(["GET /api/state": .json(200, stateJSON(readers: unlinked))]))
        defer { silent.close() }
        let older = companion(silent)
        await older.start()
        #expect(older.needsLinking(older.chosen.reader!) == false)

        let linked = StandIn.stage(StandIn.routes(["GET /api/state": .json(200, stateJSON(readers: readerJSON(standing: "current", cobalt: "0.3.37", more: #""saved_as": "kobo""#), more: #""saved": [{"name": "kobo", "volume": "/Volumes/KOBOeReader"}]"#))]))
        defer { linked.close() }
        let done = companion(linked)
        await done.start()
        #expect(done.needsLinking(done.chosen.reader!) == false)
        #expect(done.saved.map(\.name) == ["kobo"])
    }

    @Test("A saved reader is renamed and forgotten by name, and a name that is taken is refused in the server's words")
    func savedReaders() async throws {
        let board = Board([
            "GET /api/state": .json(200, stateJSON(more: #""saved": [{"name": "kobo", "volume": null}, {"name": "study", "volume": null}]"#)),
            "POST /api/readers/rename": .json(200, #"{"saved": [{"name": "bedside", "volume": null}, {"name": "study", "volume": null}]}"#),
            "POST /api/readers/forget": .json(200, #"{"saved": [{"name": "bedside", "volume": null}]}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        await store.rename(saved: "kobo", to: "  bedside ")
        #expect(store.saved.map(\.name) == ["bedside", "study"])
        let renamed = try JSONSerialization.jsonObject(with: stage.asked.last!.body) as? [String: String]
        #expect(renamed == ["name": "kobo", "to": "bedside"])
        await store.forget(saved: "study")
        #expect(store.saved.map(\.name) == ["bedside"])

        // A name that is empty or too long is turned away before anything is sent.
        let sent = stage.asked.count
        await store.rename(saved: "bedside", to: "   ")
        #expect(store.reader.error == "Give the reader a name.")
        await store.rename(saved: "bedside", to: String(repeating: "x", count: 41))
        #expect(store.reader.error == "Use a name of 40 characters or fewer.")
        #expect(stage.asked.count == sent)

        board["POST /api/readers/rename"] = .json(409, refusal("refused", "Another reader is already saved as “study”."))
        await store.rename(saved: "bedside", to: "study")
        #expect(store.reader.error == "Another reader is already saved as “study”.")
        #expect(store.saved.map(\.name) == ["bedside"])
    }

    @Test("Saved readers are looked for on Wi-Fi: each row says where it answered or that it did not, at most once a minute unless asked again")
    func savedReadersOnWifi() async throws {
        let board = Board([
            "GET /api/state": .json(200, stateJSON(more: #""saved": [{"name": "clara", "volume": null}, {"name": "study", "volume": null}]"#)),
            "POST /api/readers/find": .json(200, #"{"found": [{"name": "clara", "address": "192.168.1.23", "moved_from": "192.168.1.11"}, {"name": "study", "address": null, "moved_from": null}], "saved": [{"name": "clara", "volume": null}, {"name": "study", "volume": null}]}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        await store.lookForSavedReaders()
        #expect(store.reader.onWifi["clara"] == .at("192.168.1.23"))
        #expect(store.reader.onWifi["study"] == .missing)

        // Opening the place again a moment later does not search again.
        let asked = stage.asked.count
        await store.lookForSavedReaders()
        #expect(stage.asked.count == asked)
        // Scan for Devices does.
        await store.lookForSavedReaders(again: true)
        #expect(stage.asked.count == asked + 1)
    }

    @Test("A cancelled Wi-Fi scan can be retried immediately, and a successful retry clears a scan error")
    func retryScan() async throws {
        let board = Board([
            "GET /api/state": .json(200, stateJSON(more: #""saved": [{"name": "clara", "volume": null}]"#)),
            "POST /api/readers/find": .silence,
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        let scan = Task { await store.lookForSavedReaders() }
        for _ in 0..<100 where store.reader.onWifi["clara"] != .looking {
            try await Task.sleep(for: .milliseconds(5))
        }
        #expect(store.reader.onWifi["clara"] == .looking)
        scan.cancel()
        await scan.value
        #expect(store.reader.scanError.isEmpty)
        #expect(store.reader.lookedAt == nil)
        board["POST /api/readers/find"] = .fail(.timedOut)
        await store.lookForSavedReaders()
        #expect(store.reader.scanError == Failure.timedOut.sentence)
        board["POST /api/readers/find"] = .json(200, #"{"found": [{"name": "clara", "address": "192.168.1.23"}], "saved": [{"name": "clara", "volume": null}]}"#)
        await store.lookForSavedReaders(again: true)
        #expect(store.reader.scanError.isEmpty)
        #expect(store.wifiAppsReader == "clara")
    }

    @Test("A reader found on Wi-Fi is still there under its new name after it is renamed, with no second look")
    func renamedReaderStaysOnWifi() async throws {
        let battery = Battery(percent: 64, charging: false)
        let board = Board([
            "GET /api/state": .json(200, stateJSON(more: #""saved": [{"name": "clara", "volume": null}, {"name": "study", "volume": null}]"#)),
            "POST /api/readers/find": .json(200, #"{"found": [{"name": "clara", "address": "192.168.1.23", "moved_from": null, "battery": {"percent": 64, "charging": false}}, {"name": "study", "address": null, "moved_from": null}], "saved": [{"name": "clara", "volume": null}, {"name": "study", "volume": null}]}"#),
            "POST /api/readers/rename": .json(200, #"{"saved": [{"name": "bedside", "volume": null}, {"name": "study", "volume": null}]}"#),
            "GET /api/reader/wifi": .json(200, #"{"on": true, "supported": true, "pending_restart": null}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        await store.lookForSavedReaders()
        await store.readWifi(of: "clara")

        let asked = stage.asked.count
        await store.rename(saved: "clara", to: "bedside")
        #expect(store.reader.onWifi["bedside"] == .at("192.168.1.23", battery: battery))
        #expect(store.reader.onWifi["clara"] == nil)
        #expect(store.reader.onWifi["study"] == .missing)
        #expect(store.reader.wifi["bedside"] == .read(ReaderWifi(on: true, supported: true, pendingRestart: nil)))
        #expect(store.reader.wifi["clara"] == nil)
        #expect(stage.asked.count == asked + 1)
    }

    @Test("A reader found on Wi-Fi keeps the battery its look read, and looking again clears it with the address")
    func batteryFromTheLook() async throws {
        let saved = #""saved": [{"name": "clara", "volume": null}, {"name": "study", "volume": null}, {"name": "attic", "volume": null}]"#
        let board = Board([
            "GET /api/state": .json(200, stateJSON(more: saved)),
            "POST /api/readers/find": .json(200, #"{"found": [{"name": "clara", "address": "192.168.1.23", "moved_from": null, "battery": {"percent": 64, "charging": true}}, {"name": "study", "address": "192.168.1.40", "moved_from": null, "battery": null}, {"name": "attic", "address": "192.168.1.41", "moved_from": null}], "saved": [{"name": "clara", "volume": null}, {"name": "study", "volume": null}, {"name": "attic", "volume": null}]}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        await store.lookForSavedReaders()
        #expect(store.reader.onWifi["clara"] == .at("192.168.1.23", battery: Battery(percent: 64, charging: true)))
        // A reader that reports none, and a kobo command too old to ask.
        #expect(store.reader.onWifi["study"] == .at("192.168.1.40"))
        #expect(store.reader.onWifi["attic"] == .at("192.168.1.41"))

        // The next look finds it asleep: the reading goes with the address.
        board["POST /api/readers/find"] = .json(200, #"{"found": [{"name": "clara", "address": null, "moved_from": null, "battery": null}], "saved": [{"name": "clara", "volume": null}]}"#)
        await store.lookForSavedReaders(again: true)
        #expect(store.reader.onWifi["clara"] == .missing)
    }

    @Test("A saved reader that was asleep is found again without anyone asking, and its row never says it is being looked for")
    func sleepingReaderIsFoundAgain() async throws {
        let saved = #""saved": [{"name": "clara", "volume": null}]"#
        let asleep = #"{"found": [{"name": "clara", "address": null, "moved_from": null}], "saved": [{"name": "clara", "volume": null}]}"#
        let awake = #"{"found": [{"name": "clara", "address": "192.168.1.23", "moved_from": null}], "saved": [{"name": "clara", "volume": null}]}"#
        let board = Board(["GET /api/state": .json(200, stateJSON(more: saved)), "POST /api/readers/find": .json(200, asleep)])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let clock = Clock()
        let store = companion(stage, clock: clock)
        await store.start()

        // Nothing is looked for unasked before the place has looked once.
        clock.pass(120)
        var asked = stage.asked.count
        await store.refreshSavedReadersIfNeeded()
        #expect(stage.asked.count == asked)

        await store.lookForSavedReaders()
        #expect(store.reader.onWifi["clara"] == .missing)

        // The owner wakes the reader. A few seconds is too soon to ask.
        board["POST /api/readers/find"] = .json(200, awake)
        asked = stage.asked.count
        clock.pass(4)
        await store.refreshSavedReadersIfNeeded()
        #expect(stage.asked.count == asked)
        #expect(store.reader.onWifi["clara"] == .missing)

        clock.pass(6)
        await store.refreshSavedReadersIfNeeded()
        #expect(stage.asked.count == asked + 1)
        #expect(store.reader.onWifi["clara"] == .at("192.168.1.23"))
        #expect(store.reader.error.isEmpty)

        // Keep checking an online reader, coalescing an activation at the same time.
        clock.pass(600)
        await store.refreshSavedReadersIfNeeded()
        await store.refreshSavedReadersIfNeeded(atOnce: true)
        #expect(stage.asked.count == asked + 2)
    }

    @Test("A connected reader reports charging, drops offline and returns at a new address")
    func recheckConnectedReader() async {
        let saved = #""saved": [{"name": "clara"}]"#
        func found(_ address: String, percent: Int, charging: Bool) -> StandIn.Reply {
            .json(200, #"{\#(saved), "found":[{"name":"clara","address":"\#(address)","battery":{"percent":\#(percent),"charging":\#(charging)}}]}"#)
        }
        let board = Board([
            "GET /api/state": .json(200, stateJSON(more: saved)),
            "POST /api/readers/find": found("192.168.1.23", percent: 10, charging: false),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let clock = Clock()
        let store = companion(stage, clock: clock)
        await store.start()
        await store.lookForSavedReaders()
        let first = stage.asked.count
        board["POST /api/readers/find"] = found("192.168.1.23", percent: 79, charging: true)
        clock.pass(29)
        await store.refreshSavedReadersIfNeeded()
        #expect(stage.asked.count == first)
        clock.pass(1)
        await store.refreshSavedReadersIfNeeded()
        #expect(store.reader.onWifi["clara"] == .at("192.168.1.23", battery: Battery(percent: 79, charging: true)))
        #expect(store.appsTarget == .wifi("clara"))

        board["POST /api/readers/find"] = .json(200, #"{\#(saved), "found":[{"name":"clara","address":null}]}"#)
        clock.pass(5)
        await store.refreshSavedReadersIfNeeded(atOnce: true)
        #expect(store.reader.onWifi["clara"] == .missing)
        #expect(store.appsTarget == nil)

        board["POST /api/readers/find"] = found("192.168.1.51", percent: 83, charging: true)
        clock.pass(10)
        await store.refreshSavedReadersIfNeeded()
        #expect(store.reader.onWifi["clara"] == .at("192.168.1.51", battery: Battery(percent: 83, charging: true)))
        #expect(store.appsTarget == .wifi("clara"))
        #expect(store.reader.quietLooks == 0)
    }

    @Test("A reboot never redirects app changes to another saved Kobo")
    func preserveNamedReader() async {
        let saved = #""saved":[{"name":"study"},{"name":"clara"}]"#
        let both = #"{\#(saved),"found":[{"name":"study","address":"192.168.1.7"},{"name":"clara","address":"192.168.1.23"}]}"#
        let board = Board([
            "GET /api/state": .json(200, stateJSON(more: saved)),
            "POST /api/readers/find": .json(200, both),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let clock = Clock()
        let store = companion(stage, clock: clock)
        await store.start()
        store.sendTo(reader: "clara")
        await store.lookForSavedReaders()
        #expect(store.appsTarget == .wifi("clara"))
        board["POST /api/readers/find"] = .json(200, #"{\#(saved),"found":[{"name":"study","address":"192.168.1.7"},{"name":"clara","address":null}]}"#)
        clock.pass(30)
        await store.refreshSavedReadersIfNeeded()
        #expect(store.appsTarget == nil)
        #expect(store.panelReader == "clara")
        board["POST /api/readers/find"] = .json(200, both)
        clock.pass(10)
        await store.refreshSavedReadersIfNeeded()
        #expect(store.appsTarget == .wifi("clara"))
    }

    @Test("A look nobody asked for that answers late does not undo what Scan for Devices found after it set out")
    func lateUnaskedLookIsDropped() async throws {
        let saved = #""saved": [{"name": "clara", "volume": null}]"#
        let asleep = #"{"found": [{"name": "clara", "address": null, "moved_from": null}], "saved": [{"name": "clara", "volume": null}]}"#
        let awake = #"{"found": [{"name": "clara", "address": "192.168.1.23", "moved_from": null}], "saved": [{"name": "clara", "volume": null}]}"#
        let board = Board(["GET /api/state": .json(200, stateJSON(more: saved)), "POST /api/readers/find": .json(200, asleep)])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let clock = Clock()
        let store = companion(stage, clock: clock)
        await store.start()
        await store.lookForSavedReaders()
        #expect(store.reader.onWifi["clara"] == .missing)

        // The unasked look sets out while the reader is asleep and its
        // answer is slow. The owner wakes the reader and scans meanwhile.
        board.inTurn("POST /api/readers/find", [.later(0.6, .json(200, asleep)), .json(200, awake)])
        clock.pass(30)
        async let unasked: Void = store.refreshSavedReadersIfNeeded()
        try await Task.sleep(nanoseconds: 100_000_000)
        await store.lookForSavedReaders(again: true)
        #expect(store.reader.onWifi["clara"] == .at("192.168.1.23"))
        let looks = store.reader.quietLooks
        await unasked
        #expect(store.reader.onWifi["clara"] == .at("192.168.1.23"))
        #expect(store.reader.quietLooks == looks)
    }

    @Test("Looks nobody asked for wait longer each time a reader stays missing, up to a minute, and start over when the app comes to the front")
    func unaskedLooksBackOff() async throws {
        let saved = #""saved": [{"name": "clara", "volume": null}]"#
        let asleep = #"{"found": [{"name": "clara", "address": null, "moved_from": null}], "saved": [{"name": "clara", "volume": null}]}"#
        let board = Board(["GET /api/state": .json(200, stateJSON(more: saved)), "POST /api/readers/find": .json(200, asleep)])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let clock = Clock()
        let store = companion(stage, clock: clock)
        await store.start()
        await store.lookForSavedReaders()
        let first = stage.asked.count
        // Whether a look went out after this many more seconds.
        func looks(after seconds: TimeInterval, atOnce: Bool = false) async -> Bool {
            let before = stage.asked.count
            clock.pass(seconds)
            await store.refreshSavedReadersIfNeeded(atOnce: atOnce)
            return stage.asked.count == before + 1
        }
        #expect(await looks(after: 9) == false)
        #expect(await looks(after: 1))
        #expect(await looks(after: 19) == false)
        #expect(await looks(after: 1))
        #expect(await looks(after: 39) == false)
        #expect(await looks(after: 1))
        #expect(await looks(after: 59) == false)
        #expect(await looks(after: 1))
        // A minute is as long as it gets.
        #expect(await looks(after: 59) == false)
        #expect(await looks(after: 1))
        #expect(store.reader.onWifi["clara"] == .missing)

        // Coming to the front looks at once, but not twice in a moment,
        // and the short waits begin again.
        #expect(await looks(after: 2, atOnce: true) == false)
        #expect(await looks(after: 3, atOnce: true))
        #expect(await looks(after: 10))
        #expect(stage.asked.count == first + 7)

        // Scan for Devices starts the waits over too.
        clock.pass(1)
        await store.lookForSavedReaders(again: true)
        #expect(await looks(after: 10))
    }

    @Test("One helper failure keeps the reading, repeated failures expire it and a retry recovers")
    func unaskedLookFailsQuietly() async throws {
        let saved = #""saved": [{"name": "clara", "volume": null}, {"name": "study", "volume": null}]"#
        let board = Board([
            "GET /api/state": .json(200, stateJSON(more: saved)),
            "POST /api/readers/find": .json(200, #"{"found": [{"name": "clara", "address": "192.168.1.23", "moved_from": null}, {"name": "study", "address": null, "moved_from": null}], "saved": [{"name": "clara", "volume": null}, {"name": "study", "volume": null}]}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let clock = Clock()
        let store = companion(stage, clock: clock)
        await store.start()
        await store.lookForSavedReaders()

        board["POST /api/readers/find"] = .json(500, refusal("failed", "The search could not be run."))
        let asked = stage.asked.count
        clock.pass(10)
        await store.refreshSavedReadersIfNeeded()
        #expect(stage.asked.count == asked + 1)
        #expect(store.reader.onWifi["clara"] == .at("192.168.1.23"))
        #expect(store.reader.onWifi["study"] == .missing)
        #expect(store.reader.error.isEmpty)
        #expect(store.reader.lookingQuietly == false)
        clock.pass(20)
        await store.refreshSavedReadersIfNeeded()
        #expect(store.reader.onWifi.isEmpty)
        #expect(store.appsTarget == nil)
        #expect(!store.reader.scanError.isEmpty)
        board["POST /api/readers/find"] = .json(200, #"{\#(saved),"found":[{"name":"clara","address":"192.168.1.23"},{"name":"study","address":null}]}"#)
        clock.pass(5)
        await store.refreshSavedReadersIfNeeded(atOnce: true)
        #expect(store.reader.scanError.isEmpty)
        #expect(store.appsTarget == .wifi("clara"))
    }

    @Test("No look is made unasked while a reader is on the cable")
    func noUnaskedLookWithAReaderPluggedIn() async throws {
        let saved = #""saved": [{"name": "clara", "volume": null}]"#
        let board = Board([
            "GET /api/state": .json(200, stateJSON(more: saved)),
            "POST /api/readers/find": .json(200, #"{"found": [{"name": "clara", "address": null, "moved_from": null}], "saved": [{"name": "clara", "volume": null}]}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let clock = Clock()
        let store = companion(stage, clock: clock)
        await store.start()
        await store.lookForSavedReaders()

        board["GET /api/state"] = .json(200, oneReaderState)
        await store.refresh()
        #expect(store.chosen != .none)
        let asked = stage.asked.count
        clock.pass(120)
        await store.refreshSavedReadersIfNeeded()
        await store.refreshSavedReadersIfNeeded(atOnce: true)
        #expect(stage.asked.count == asked)

    }

    @Test("A saved reader that answered down its cable is there like one on Wi-Fi, and is told apart only by how it answered")
    func foundOnTheCable() async throws {
        let saved = #""saved": [{"name": "clara", "volume": null}, {"name": "study", "volume": null}]"#
        let board = Board([
            "GET /api/state": .json(200, stateJSON(more: saved)),
            "POST /api/readers/find": .json(200, #"{"found": [{"name": "clara", "address": "cable", "via": "cable", "moved_from": null, "battery": {"percent": 71, "charging": true}}, {"name": "study", "address": "192.168.1.40", "via": "wifi", "moved_from": null, "battery": null}], \#(saved)}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        await store.lookForSavedReaders()
        #expect(store.reader.onWifi["clara"]?.route == .cable)
        #expect(store.reader.onWifi["study"]?.route == .wifi)
        #expect(store.reader.onWifi["clara"] == .at("cable", battery: Battery(percent: 71, charging: true), route: .cable))
        #expect(store.reader.onWifi["study"] == .at("192.168.1.40"))
    }

    @Test("A Tailscale reader shows its route and battery and can open Apps")
    func foundOverTailscale() async throws {
        let saved = #""saved": [{"name": "clara", "volume": null}]"#
        let board = Board([
            "GET /api/state": .json(200, stateJSON(more: saved)),
            "POST /api/readers/find": .json(200, #"{"found": [{"name": "clara", "address": "100.65.4.3", "via": "tailscale", "battery": {"percent": 78, "charging": false}}], \#(saved)}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        await store.lookForSavedReaders()
        #expect(store.reader.onWifi["clara"] == .at("100.65.4.3", battery: Battery(percent: 78, charging: false), route: .tailscale))
        #expect(store.wifiAppsReader == "clara")
    }

    @Test("A battery is told in the plain words and the system symbol for its level")
    func batteryWords() {
        #expect(Chrome.battery(Battery(percent: 64, charging: false)) == "64%")
        #expect(Chrome.battery(Battery(percent: 100, charging: true)) == "100%, charging")
        let symbols = [0, 12, 13, 37, 38, 62, 63, 87, 88, 100].map { Chrome.batterySymbol(Battery(percent: $0, charging: false)) }
        #expect(symbols == [
            "battery.0percent", "battery.0percent", "battery.25percent", "battery.25percent", "battery.50percent",
            "battery.50percent", "battery.75percent", "battery.75percent", "battery.100percent", "battery.100percent",
        ])
        #expect(Chrome.batterySymbol(Battery(percent: 20, charging: true)) == "battery.100percent.bolt")
    }

    @Test("Look for Readers Again finishes a setup that is waiting for its reader, and after that looks for the saved readers on Wi-Fi")
    func lookingFromTheMenu() async {
        let found = #"{"found": [{"name": "clara", "address": "192.168.1.23", "moved_from": "192.168.1.11"}], "saved": [{"name": "clara", "volume": null}]}"#
        let board = Board([
            "GET /api/state": .json(200, stateJSON(more: #""saved": [], "awaiting": true"#)),
            "POST /api/reader/find": .json(200, #"{"job": 3}"#),
            "GET /api/job": .json(200, report("finding", running: true, waited: 5)),
            "POST /api/readers/find": .json(200, found),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        func asked(_ path: String) -> Int { stage.asked.filter { $0.path == path }.count }

        // An install has left a reader to be found: that search is the one meant.
        #expect(store.canLookForReaders)
        await store.lookForReaders()
        #expect(store.reader.job?.setup?.stage == .finding)
        #expect(asked("/api/reader/find") == 1)
        #expect(asked("/api/readers/find") == 0)

        // The setup has finished and the reader is saved. The server now
        // refuses the first search, so it is not the one asked for.
        board["GET /api/state"] = .json(200, stateJSON(more: #""saved": [{"name": "clara", "volume": null}], "awaiting": false"#))
        board["POST /api/reader/find"] = .json(409, refusal("refused", "No reader is waiting to be found."))
        await store.dismissReaderJob()
        #expect(store.canLookForReaders)
        await store.lookForReaders()
        #expect(store.reader.error.isEmpty)
        #expect(store.reader.job == nil)
        #expect(store.reader.onWifi["clara"] == .at("192.168.1.23"))
        #expect(asked("/api/reader/find") == 1)
        #expect(asked("/api/readers/find") == 1)

        // Asked for by the owner, so it looks again at once and does not
        // wait out the minute a look made unasked keeps to.
        await store.lookForReaders()
        #expect(asked("/api/readers/find") == 2)

        // With nothing waiting and nothing saved there is no reader to
        // look for, and nothing is asked of the server.
        board["GET /api/state"] = .json(200, stateJSON(more: #""saved": [], "awaiting": false"#))
        await store.refresh()
        #expect(store.canLookForReaders == false)
        let before = stage.asked.count
        await store.lookForReaders()
        #expect(stage.asked.count == before)
        #expect(store.reader.error.isEmpty)
    }

    @Test("The words of a first install are the owner's: no paths, no script names, and never a command to type")
    func ownersWords() {
        let all = FirstRun.plan(undo: false) + FirstRun.plan(undo: true) + FirstRun.connectCauses + FirstRun.onTheReader(menuCorner: "top left")
            + FirstRun.notFoundCauses(.notFound) + FirstRun.notFoundCauses(.several) + FirstRun.notFoundCauses(.noNetwork) + [FirstRun.localNetworkAhead]
        for sentence in all {
            for technical in ["/", ".adds", "SSH", "ssh", "kobo ", "NickelMenu", ".sh", "--"] {
                #expect(!sentence.contains(technical), "\(sentence)")
            }
        }
        #expect(FirstRun.onTheReader(menuCorner: "top left")[2] == "Open the menu at the top left of its screen and choose Cobalt.")
        #expect(FirstRun.onTheReader(menuCorner: nil)[2].contains("bottom right"))
    }
}

@Test("An app install sent over Wi-Fi never says the reader was unplugged, and one over a cable does once its reader is gone")
func wifiInstallIsNeverUnplugged() throws {
    let decode = { (json: String) in try JSONDecoder().decode(ServerState.self, from: Data(json.utf8)) }
    let nothingPlugged = try decode(stateJSON())
    let plugged = try decode(stateJSON(readers: readerJSON()))
    let overWifi = FollowedJob(id: 1, kind: .reader, title: "Installing an app", volume: nil, began: Date())
    let overCable = FollowedJob(id: 2, kind: .reader, title: "Installing an app", volume: "/Volumes/KOBOeReader", began: Date())
    #expect(!overWifi.readerPulled(in: nothingPlugged))
    #expect(!overWifi.readerPulled(in: plugged))
    #expect(!overCable.readerPulled(in: plugged))
    #expect(overCable.readerPulled(in: nothingPlugged))
    #expect(!overCable.readerPulled(in: nil))
}
