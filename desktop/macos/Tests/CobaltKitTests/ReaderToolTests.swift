import Foundation
import Testing
@testable import CobaltKit

@Suite("Reader tools")
struct ReaderToolTests {
    @Test("A stalled tool times out and explicit cancellation prevents launch")
    func stopChild() async throws {
        let command = ToolCommand(["30"])
        do {
            _ = try await command.run(at: URL(fileURLWithPath: "/bin/sleep"), timeout: .milliseconds(150))
            Issue.record("The child should time out")
        } catch let error as ToolError {
            #expect(error.localizedDescription.contains("timed out"))
        }
        let lifetime = CommandLifetime()
        lifetime.cancel()
        #expect(throws: CancellationError.self) { try lifetime.start(Process()) }
    }

    @Test("Every catalogue setup command has a Mac destination")
    func catalogue() throws {
        struct Manifest: Decodable {
            struct Setup: Decodable {
                struct Step: Decodable { let command: String? }
                let steps: [Step]?
            }
            let id: String
            let setup: Setup?
        }
        let accounts = ["calibre-web", "homepanel", "kitchencard", "linkwarden", "post", "readeck", "rss-miniflux", "zotero-reader"]
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<5 { root.deleteLastPathComponent() }
        var seen = Set<String>()
        for group in ["apps", "examples"] {
            let folders = try FileManager.default.contentsOfDirectory(at: root.appendingPathComponent(group), includingPropertiesForKeys: nil)
            for folder in folders {
                let file = folder.appendingPathComponent("cobalt-app.json")
                guard FileManager.default.fileExists(atPath: file.path) else { continue }
                let app = try JSONDecoder().decode(Manifest.self, from: Data(contentsOf: file))
                seen.insert(app.id)
                for step in app.setup?.steps ?? [] {
                    guard let command = step.command, command.hasPrefix("kobo ") else { continue }
                    if command == "kobo setup" || command.hasPrefix("kobo pair ") { continue }
                    if command == "kobo connect \(app.id)", accounts.contains(app.id) { continue }
                    // Send offers a file to the apps that take it.
                    if command.hasPrefix("kobo send "), command.hasSuffix(" --to \(app.id)"), PanelApp(rawValue: app.id) == nil { continue }
                    let tool = try #require(PanelApp.setupTool(command), "No Reader Tool for \(app.id) — \(command)")
                    #expect(tool == .access || tool.rawValue == app.id || (["deck", "mirror"].contains(app.id) && tool == .sidekick))
                }
            }
        }
        #expect(Set(PanelApp.allCases.filter { $0 != .access && $0 != .receive }.map(\.rawValue)).isSubset(of: seen))
        #expect(PanelApp.setupTool("echo kobo deck") == nil)
        #expect(PanelApp.setupTool("kobo unknown") == nil)
        #expect(PanelApp.setupTool("kobo send ~/Music/song.cho --to musicstand") == .musicstand)
        #expect(PanelApp.setupTool("kobo send ~/Downloads/game.sgf --to go") == nil)
    }

    @Test("Only the selected Kobo contributes tools and the shared tools appear once")
    @MainActor func selection() {
        let store = Companion { .failure(Lost(.stopped)) }
        #expect(store.readerTools.isEmpty)
        store.sendTo(reader: "Test Reader One")
        store.settlePanels()
        store.panels.installed.value = ["sidekick", "rss", "deck", "deck", "unknown", "access"]
        #expect(store.readerTools == [.receive, .feeds, .sidekick, .deck, .access])
        store.sendTo(reader: "Test Reader Two")
        store.settlePanels()
        store.panels.installed.value = ["parser", "frame"]
        #expect(store.readerTools == [.receive, .frame, .parser, .access])
        #expect(PanelApp.exportSources(installed: ["draft", "fieldbook", "deck", "inkling", "stash"]) == ["books", "draft", "inkling"])
    }

    @Test("Draft sync stays with its reader and passes the folder as one argument")
    @MainActor func draftSync() async {
        let session = ToolSession()
        let folder = URL(fileURLWithPath: "/tmp/My writing")
        session.chooseDraftFolder(folder, reader: "Clara")
        await session.syncDrafts(reader: "Clara", executable: URL(fileURLWithPath: "/bin/echo"))
        #expect(session.draftStatus["Clara"] == "draft sync --out /tmp/My writing --reader Clara")
        #expect(session.automaticDrafts.isEmpty)
        #expect(session.draftFolders["Libra"] == nil)
        session.setAutomaticDrafts(true, reader: "Libra")
        #expect(session.automaticDrafts.isEmpty)
        session.setAutomaticDrafts(true, reader: "Clara")
        #expect(session.automaticDrafts == ["Clara"])
        session.chooseDraftFolder(URL(fileURLWithPath: "/tmp/Other"), reader: "Clara")
        #expect(session.automaticDrafts.isEmpty)
        #expect(session.draftStatus["Clara"] == nil)
    }

    @Test("A new pad asks for confirmation and keeps a command in one argument")
    func pad() throws {
        var pad = PadDraft(page: "Desk", number: 1, key: nil)
        #expect(!pad.valid)
        pad.label = "Edit"
        pad.value = "Text Edit"
        #expect(pad.valid)
        #expect(pad.icon == "default")
        pad.icon = "note"
        #expect(pad.arguments.contains("--icon") && pad.arguments.contains("note"))
        #expect(pad.arguments.contains("--detail"))
        #expect(pad.arguments.contains(""))
        #expect(pad.arguments.suffix(3) == ["--launch", "Text Edit", "--confirm"])
        pad.kind = "url"
        pad.value = "https://"
        #expect(!pad.valid)
        pad.kind = "run"
        pad.value = "echo 'one two' && echo three"
        #expect(pad.arguments.suffix(3) == ["--run", pad.value, "--confirm"])
        pad.label = String(repeating: "a", count: 17)
        #expect(!pad.valid)
        let data = Data(#"{"version":1,"command":"deck show","data":{"pages":[{"name":"Desk","keys":[{"label":"Read","detail":"","run":"open -a 'My App'","confirm":true},{"label":"Custom","detail":"","run":"open -a Safari && echo hi","confirm":false}]}]}}"#.utf8)
        let layout: DeckLayout = try ToolCommand.decode(data, for: "deck show")
        let keys = layout.pages[0].keys
        #expect(PadDraft(page: "Desk", number: 1, key: keys[0]).kind == "launch")
        #expect(PadDraft(page: "Desk", number: 2, key: keys[1]).kind == "run")
        #expect(throws: ToolError.self) { let _: DeckLayout = try ToolCommand.decode(data, for: "other") }
    }

    @Test("Unknown reader status is distinct from a stopped helper")
    func status() throws {
        let data = Data(#"{"version":1,"command":"sidekick status","data":{"running":true,"managed":false,"watching":null}}"#.utf8)
        let status: SidekickStatus = try ToolCommand.decode(data, for: "sidekick status")
        #expect(status.running && !status.managed && status.watching == nil)
        #expect(status.browse == nil)
    }

    @Test("Browse rendering names only what this Mac is missing, and nothing once it is off")
    func browseNeeds() throws {
        func needs(_ browse: String) throws -> String? {
            let json = #"{"version":1,"command":"sidekick status","data":{"running":false,"managed":false,"watching":null,"browse":\#(browse)}}"#
            let status: SidekickStatus = try ToolCommand.decode(Data(json.utf8), for: "sidekick status")
            return try #require(status.browse).needs
        }
        #expect(try needs(#"{"on":true,"node":"/opt/homebrew/bin/node","chromium":"/Applications/Google Chrome.app"}"#) == nil)
        #expect(try needs(#"{"on":true,"node":null,"chromium":"/Applications/Google Chrome.app"}"#) == "Needs Node.js")
        #expect(try needs(#"{"on":true,"node":"/usr/local/bin/node","chromium":null}"#) == "Needs Google Chrome")
        #expect(try needs(#"{"on":true,"node":null,"chromium":null}"#) == "Needs Node.js and Google Chrome")
        #expect(try needs(#"{"on":false,"node":null,"chromium":null}"#) == nil)
    }

    @Test("Only Allow and Deny confirm that the reader answered the test")
    func sidekickReply() throws {
        func answer(_ decision: String) throws -> String {
            let json = #"{"version":1,"command":"sidekick test","data":{"decision":"\#(decision)"}}"#
            let reply: SidekickReply = try ToolCommand.decode(Data(json.utf8), for: "sidekick test")
            return try reply.message
        }
        #expect(try answer("allow") == "Your Kobo answered Allow.")
        #expect(try answer("deny") == "Your Kobo answered Deny.")
        #expect(throws: ToolError.self) { try answer("pass") }
        #expect(throws: ToolError.self) { try answer("unexpected") }
    }

    @Test("Private input travels on stdin and never appears in failure messages")
    func input() async throws {
        let bytes = Data("private-test-data".utf8)
        let request = ToolCommand(["secret", "set", "exa", "--stdin"], reader: "Reader One", input: bytes)
        #expect(request.arguments == ["secret", "set", "exa", "--stdin", "--reader", "Reader One"])
        let copied = try await ToolCommand([], input: bytes).run(at: URL(fileURLWithPath: "/bin/cat"))
        #expect(copied == bytes)
        do {
            _ = try await ToolCommand(["-c", "cat >&2; exit 1"], input: bytes).run(at: URL(fileURLWithPath: "/bin/sh"))
            Issue.record("An unsuccessful command appeared to succeed.")
        } catch {
            #expect(!error.localizedDescription.contains("private-test-data"))
        }
    }

    @Test("A running job cannot be replaced or move to another reader")
    @MainActor func retainedResult() async throws {
        let jobs = ToolSession()
        let a = ToolTarget(app: .feeds, reader: "One")
        let b = ToolTarget(app: .feeds, reader: "Two")
        jobs.perform(a, "Checking") { ("Ready", nil) }
        jobs.perform(b, "Wrong job") { ("Wrong reader", nil) }
        #expect(jobs.active == a && jobs.quitQuestion != nil)
        for _ in 0..<100 where jobs.active != nil { try await Task.sleep(for: .milliseconds(5)) }
        #expect(jobs.results[a]?.message == "Ready")
        #expect(jobs.results[b] == nil && jobs.quitQuestion == nil)
        jobs.clear(a)
        #expect(jobs.results.isEmpty)
    }
}

extension ReaderToolTests {
    @Test("The Mac can read the CLI’s helper status, edit a local layout and preview a real image",
          .enabled(if: ProcessInfo.processInfo.environment["COBALT_TEST_CLI"] != nil))
    func companionRoundTrip() async throws {
        let env = ProcessInfo.processInfo.environment
        let cli = URL(fileURLWithPath: try #require(env["COBALT_TEST_CLI"]))
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: folder) }
        let home = ["--home", folder.path]
        let status = try await ToolCommand(["sidekick", "status", "--json"]).run(at: cli)
        let _: SidekickStatus = try ToolCommand.decode(status, for: "sidekick status")

        var pad = PadDraft(page: "Music", number: 1, key: nil)
        pad.label = "Listen"
        pad.value = "Music"
        pad.icon = "music"
        _ = try await ToolCommand(pad.arguments + home).run(at: cli)
        let editor = try await ToolCommand(["deck", "show", "--editor"] + home).run(at: cli)
        let layout: DeckLayout = try ToolCommand.decode(editor, for: "deck show")
        let saved = try #require(layout.pages.first?.keys.first)
        #expect(saved.icon == "music")
        #expect(saved.run == "open -a Music" && saved.confirm)
        let snapshot = folder.appendingPathComponent("snapshot.json")
        _ = try await ToolCommand(["deck", "push", "--out", snapshot.path] + home).run(at: cli)
        let sent = try String(contentsOf: snapshot, encoding: .utf8)
        #expect(sent.contains("Listen") && !sent.contains(saved.run))

        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<5 { root.deleteLastPathComponent() }
        let photo = root.appendingPathComponent("apps/frame/sample-photo.jpg")
        let output = folder.appendingPathComponent("preview")
        let preview = try await ToolCommand(["nonograms", "preview", photo.path, "--out", output.path, "--json"]).run(at: cli)
        let puzzle: PuzzleSizes = try ToolCommand.decode(preview, for: "nonograms preview")
        #expect(!puzzle.sizes.isEmpty && puzzle.sizes.count == puzzle.grids.count)
        for (side, cells) in zip(puzzle.sizes, puzzle.grids) { #expect(side * side == cells.count) }

        if let reader = env["COBALT_TEST_READER"] {
            let installed = try await ToolCommand(["apps", "installed", "--json"], reader: reader).run(at: cli)
            let apps: AppsOverWifi = try ToolCommand.decode(installed, for: "apps installed")
            #expect(!apps.apps.isEmpty)
            #expect(PanelApp.shown(for: apps.apps).allSatisfy { apps.apps.contains($0.rawValue) })
        }
    }
}

extension ReaderToolTests {
    @Test("Stash keeps the selected reader and folder for preview, sync and send")
    func stashCommands() {
        let folder = URL(fileURLWithPath: "/Notes/Web Clipper")
        let reader = "Clara BW"
        let suffix = ["--reader", reader]
        #expect(PanelApp.setupTool("kobo stash sync DIR --dry-run") == .stash)
        #expect(PanelApp.shown(for: ["stash"]) == [.stash])
        #expect(PanelApp.exportSources(installed: ["stash"]) == ["books"])
        #expect(StashAction.preview.command(folder: folder, reader: reader).arguments ==
                ["stash", "sync", folder.path, "--dry-run"] + suffix)
        #expect(StashAction.sync.command(folder: folder, reader: reader).arguments ==
                ["stash", "sync", folder.path] + suffix)
        #expect(StashAction.push.command(folder: folder, reader: reader).arguments ==
                ["stash", "push", folder.path] + suffix)
    }
}
