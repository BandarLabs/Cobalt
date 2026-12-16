import Foundation
import Testing
@testable import CobaltKit

// The status here is what `kobo stream status --json` printed on a Mac
// with a stream running, so a change to either side shows up here.

@MainActor
@Suite("The Paperterm panel")
struct PapertermTests {
    private static let printed = #"{"address":"192.168.1.40","launcher":"/Users/owner/.local/share/kobo/launcher/kobo","listener":{"name":"kobo","pid":51116,"since":1796836003,"stream":true},"paired":true,"paired_hosts":["192.168.1.40","studio.tail0000.ts.net"],"port":9332,"reaches":true}"#

    private static func status(paired: Bool = true, reaches: Bool = true, listener: String = "null") -> String {
        #"{"address":"192.168.1.40","launcher":"/opt/kobo/launcher/kobo","listener":\#(listener),"paired":\#(paired),"paired_hosts":\#(paired ? #"["192.168.1.40"]"# : "[]"),"port":9332,"reaches":\#(reaches)}"#
    }

    private static let streamRunning = #"{"name":"kobo","pid":51116,"since":1796836003,"stream":true}"#

    /// A window with one saved reader, whose Paperterm status reads as
    /// `board` says, and which records each terminal it would open.
    private func window(_ board: Board) async -> (Companion, StandIn.Stage, () -> [[String]]) {
        board["GET /api/state"] = .json(200, stateJSON(more: #""saved": [{"name": "kobo", "volume": null}]"#))
        let stage = StandIn.stage(board.script)
        let store = companion(stage)
        var opened: [[String]] = []
        store.showTerminal = { launcher, arguments in opened.append([launcher] + arguments) }
        await store.start()
        return (store, stage, { opened })
    }

    private func helpers(_ stage: StandIn.Stage) -> [[String: String]] {
        stage.asked.filter { $0.route == "POST /api/helper" }.compactMap {
            try? JSONSerialization.jsonObject(with: $0.body) as? [String: String]
        }
    }

    @Test("The status reads as kobo stream status prints it, and a stream on the port is told from anything else")
    func statusDecodes() throws {
        let state = try Wire.decode(PapertermState.self, from: Data(Self.printed.utf8))
        #expect(state.paired && state.reaches)
        #expect(state.pairedHosts == ["192.168.1.40", "studio.tail0000.ts.net"])
        #expect(state.launcher == "/Users/owner/.local/share/kobo/launcher/kobo")
        #expect(state.running?.pid == 51116)
        let other = PapertermState(paired: true, reaches: true, listener: PortListener(pid: 7, name: "nginx", stream: false))
        #expect(other.running == nil)
        #expect(Companion.portTaken(other.listener!, port: 9332) == "Port 9332 is in use by nginx.")
        #expect(PanelApp.shown(for: ["syncthing", "paperterm", "birds"]) == [.birds, .paperterm, .syncthing])
        #expect(Companion.helperTitle(.paperterm, "pair") == "Pairing Paperterm")
        #expect(Companion.helperTitle(.paperterm, "stop") == "Stopping the stream")
    }

    @Test("A paired Mac with nothing on the port opens Terminal on the installed launcher at once")
    func opensAtOnce() async {
        let board = Board(["GET /api/reader/read": .json(200, Self.status())])
        let (store, stage, opened) = await window(board)
        defer { stage.close() }
        await store.openPaperterm()
        #expect(opened() == [["/opt/kobo/launcher/kobo", "stream", "terminal"]])
        #expect(helpers(stage).isEmpty)
        #expect(store.panels.problem.isEmpty)
    }

    @Test("A Mac that is not paired pairs the saved reader first and opens Terminal once that has worked")
    func pairsFirst() async {
        let board = Board(["POST /api/helper": .json(200, #"{"job": 31}"#)])
        board.inTurn("GET /api/reader/read", [.json(200, Self.status(paired: false, reaches: false)), .json(200, Self.status())])
        board["GET /api/job"] = .json(200, jobJSON(id: 31, title: "Pairing Paperterm", running: false, ok: "true", text: "Next: run kobo stream terminal, then open Paperterm on the reader.\n", kind: "send", volume: nil))
        let (store, stage, opened) = await window(board)
        defer { stage.close() }
        await store.openPaperterm()
        #expect(helpers(stage) == [["what": "paperterm", "action": "pair", "reader": "kobo"]])
        #expect(opened().isEmpty)
        await store.tick()
        #expect(opened() == [["/opt/kobo/launcher/kobo", "stream", "terminal"]])
        // The job's advice to run the command is not left standing once
        // the window has run it.
        #expect(store.panels.job == nil)
    }

    @Test("A pairing that fails opens nothing and leaves the command's reason on the panel")
    func pairingFails() async {
        let board = Board([
            "GET /api/reader/read": .json(200, Self.status(paired: true, reaches: false)),
            "POST /api/helper": .json(200, #"{"job": 32}"#),
            "GET /api/job": .json(200, jobJSON(id: 32, title: "Pairing Paperterm", running: false, ok: "false", text: "kobo: \"kobo\" is not answering. Wake it (press power), check Wi-Fi in Cobalt Settings, and run this again.\n", kind: "send", volume: nil)),
        ])
        let (store, stage, opened) = await window(board)
        defer { stage.close() }
        await store.openPaperterm()
        await store.tick()
        #expect(opened().isEmpty)
        #expect(store.panels.job?.ok == false)
        #expect(store.panels.job?.whyFailed.contains("is not answering") == true)
        // Asking again later starts from the top, with nothing owed.
        #expect(!store.panels.terminalOwed)
    }

    @Test("A stream already sharing is said rather than doubled, and stopping it opens a fresh one")
    func streamInTheWay() async {
        let board = Board(["POST /api/helper": .json(200, #"{"job": 33}"#)])
        board.inTurn("GET /api/reader/read", [.json(200, Self.status(listener: Self.streamRunning)), .json(200, Self.status())])
        board["GET /api/job"] = .json(200, jobJSON(id: 33, title: "Stopping the stream", running: false, ok: "true", text: "Stopped the stream on port 9332 (pid 51116).\n", kind: "computer", volume: nil))
        let (store, stage, opened) = await window(board)
        defer { stage.close() }
        await store.openPaperterm()
        #expect(store.panels.streamInTheWay)
        #expect(opened().isEmpty)
        #expect(helpers(stage).isEmpty)
        await store.stopStreamAndOpen()
        #expect(!store.panels.streamInTheWay)
        #expect(helpers(stage) == [["what": "paperterm", "action": "stop", "reader": "kobo"]])
        await store.tick()
        #expect(opened() == [["/opt/kobo/launcher/kobo", "stream", "terminal"]])
    }

    @Test("Stopping a stream for a Mac whose pairing has gone stale pairs again before Terminal opens")
    func stopThenPair() async {
        let board = Board()
        board.inTurn("POST /api/helper", [.json(200, #"{"job": 33}"#), .json(200, #"{"job": 34}"#)])
        board.inTurn("GET /api/reader/read", [
            .json(200, Self.status(listener: Self.streamRunning)),
            .json(200, Self.status(paired: true, reaches: false)),
            .json(200, Self.status()),
        ])
        board.inTurn("GET /api/job", [
            .json(200, jobJSON(id: 33, title: "Stopping the stream", running: false, ok: "true", text: "Stopped the stream on port 9332 (pid 51116).\n", kind: "computer", volume: nil)),
            .json(200, jobJSON(id: 34, title: "Pairing Paperterm", running: false, ok: "true", text: "Next: run kobo stream terminal, then open Paperterm on the reader.\n", kind: "send", volume: nil)),
        ])
        let (store, stage, opened) = await window(board)
        defer { stage.close() }
        await store.openPaperterm()
        #expect(store.panels.streamInTheWay)
        await store.stopStreamAndOpen()
        await store.tick()
        // The stream is gone, but the reader still could not dial in, so
        // the window pairs rather than opening a terminal nobody reaches.
        #expect(opened().isEmpty)
        #expect(helpers(stage) == [
            ["what": "paperterm", "action": "stop", "reader": "kobo"],
            ["what": "paperterm", "action": "pair", "reader": "kobo"],
        ])
        #expect(store.panels.job?.title == "Pairing Paperterm")
        await store.tick()
        #expect(opened() == [["/opt/kobo/launcher/kobo", "stream", "terminal"]])
        #expect(store.panels.job == nil)
        #expect(!store.panels.terminalOwed)
    }

    @Test("The next step towards a terminal is the same after a stop as on first asking, and a pairing that just worked is not made twice")
    func nextStep() {
        let stream = PortListener(pid: 1, name: "kobo", stream: true)
        let other = PortListener(pid: 7, name: "nginx", stream: false)
        #expect(Companion.papertermStep(PapertermState(paired: true, reaches: true), justPaired: false) == .open)
        #expect(Companion.papertermStep(PapertermState(paired: true, reaches: false), justPaired: false) == .pair)
        #expect(Companion.papertermStep(PapertermState(paired: false, reaches: false), justPaired: false) == .pair)
        #expect(Companion.papertermStep(PapertermState(paired: true, reaches: false), justPaired: true) == .open)
        #expect(Companion.papertermStep(PapertermState(paired: true, reaches: true, listener: stream), justPaired: true) == .streamInTheWay)
        #expect(Companion.papertermStep(PapertermState(paired: true, reaches: false, listener: other), justPaired: false) == .portTaken("Port 9332 is in use by nginx."))
    }

    @Test("Keeping the stream that was in the way opens nothing and stops nothing")
    func keepStream() async {
        let board = Board(["GET /api/reader/read": .json(200, Self.status(listener: Self.streamRunning))])
        let (store, stage, opened) = await window(board)
        defer { stage.close() }
        await store.openPaperterm()
        store.keepStream()
        #expect(!store.panels.streamInTheWay)
        #expect(opened().isEmpty)
        #expect(helpers(stage).isEmpty)
    }

    @Test("A port held by something other than a stream is said and left alone")
    func portHeldByAnother() async {
        let board = Board(["GET /api/reader/read": .json(200, Self.status(listener: #"{"name":"nginx","pid":7,"since":null,"stream":false}"#))])
        let (store, stage, opened) = await window(board)
        defer { stage.close() }
        await store.openPaperterm()
        #expect(store.panels.problem == "Port 9332 is in use by nginx.")
        #expect(!store.panels.streamInTheWay)
        #expect(opened().isEmpty)
        #expect(helpers(stage).isEmpty)
    }

    @Test("The script Terminal runs is the one command, quoted for the shell")
    func script() {
        #expect(TerminalWindow.script(launcher: "/Users/o'neil/kobo", arguments: ["stream", "terminal"])
            == "#!/bin/sh\nexec '/Users/o'\\''neil/kobo' 'stream' 'terminal'\n")
    }
}
