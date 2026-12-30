import Foundation
import Testing
@testable import CobaltKit

/// The state of a computer whose Cobalt the installer put there.
private func installed(_ version: String = "0.3.37", running: Bool = true, jobs: String = "") -> String {
    stateJSON(jobs: jobs)
        .replacingOccurrences(of: #""upload_limit": 536870912"#, with: #""upload_limit": 536870912, "update": {"channel": "beta", "installed": "\#(version)", "app": "/hosts/\#(version)/Cobalt.app", "running": \#(running)}"#)
}

private func hostUpdate(_ version: String, running: Bool, app: String? = "/hosts/selected/Cobalt.app") throws -> HostUpdate {
    let app = app.map { "\"\($0)\"" } ?? "null"
    return try JSONDecoder().decode(HostUpdate.self, from: Data(#"{"channel": "beta", "installed": "\#(version)", "app": \#(app), "running": \#(running)}"#.utf8))
}

private func scratch(_ name: String) -> URL {
    let folder = FileManager.default.temporaryDirectory
        .appendingPathComponent("cobalt-self-update-\(name)-\(UUID().uuidString)", isDirectory: true)
    try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    return folder
}

private func writeBundle(_ bundle: URL, version: String) throws {
    let contents = bundle.appendingPathComponent("Contents", isDirectory: true)
    try FileManager.default.createDirectory(at: contents, withIntermediateDirectories: true)
    let list = try PropertyListSerialization.data(fromPropertyList: ["CFBundleShortVersionString": version, "CFBundleIdentifier": "io.github.bandarlabs.cobalt", "CFBundleExecutable": "Cobalt"], format: .xml, options: 0)
    try list.write(to: contents.appendingPathComponent("Info.plist"))
}

private func claim(in config: URL, token: String?, made: Date? = nil) throws {
    let marker = config.appendingPathComponent("clip/queue/.delivering", isDirectory: true)
    try FileManager.default.createDirectory(at: marker, withIntermediateDirectories: true)
    if let token {
        try Data(token.utf8).write(to: marker.appendingPathComponent("owner"))
    }
    if let made {
        try FileManager.default.setAttributes([.modificationDate: made], ofItemAtPath: marker.path)
    }
}

@Suite("When the window asks for an update and when it moves onto one")
struct SelfUpdateRuleTests {
    let opened = Date(timeIntervalSince1970: 1_800_000_000)

    @Test("A development copy can switch only to a complete, separately installed release")
    func installedCopy() throws {
        let home = scratch("installed")
        defer { try? FileManager.default.removeItem(at: home) }
        let root = home.appendingPathComponent("data/kobo")
        let host = root.appendingPathComponent("hosts/0.3.74-beta-arm64")
        let app = host.appendingPathComponent("Cobalt.app", isDirectory: true)
        let dev = home.appendingPathComponent("dev/Cobalt.app")
        func executable(_ file: URL) throws {
            try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data().write(to: file)
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: file.path)
        }
        func selected(from bundle: URL) -> InstalledCommand.InstalledApp? {
            InstalledCommand.installedApp(beside: bundle, environment: [:], home: home)
        }
        let launcher = root.appendingPathComponent("launcher/kobo")
        try executable(launcher)
        try executable(home.appendingPathComponent("dev/kobo"))
        let record = home.appendingPathComponent(InstalledCommand.record)
        try FileManager.default.createDirectory(at: record.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data(launcher.path.utf8).write(to: record)
        let current = root.appendingPathComponent("current")
        try Data("0.3.74-beta-arm64\n".utf8).write(to: current)
        try writeBundle(app, version: "0.3.74")
        try executable(app.appendingPathComponent("Contents/MacOS/Cobalt"))
        #expect(selected(from: dev) == nil)
        try executable(host.appendingPathComponent("kobo"))
        #expect(selected(from: dev) == .init(url: app, version: "0.3.74"))
        #expect(selected(from: app) == nil)
        try Data("../hosts/0.3.74-beta-arm64".utf8).write(to: current)
        #expect(selected(from: dev) == nil)
    }

    @Test("The first question waits until the window has been open a while")
    func the_first_question_waits_until_the_window_has_been_open_a_while() {
        #expect(!SelfUpdate.checkIsDue(opened: opened, lastCheck: nil, now: opened + 60))
        #expect(SelfUpdate.checkIsDue(opened: opened, lastCheck: nil, now: opened + SelfUpdate.firstWait))
    }

    @Test("A question asked by any window puts the next one off for hours whatever its answer was")
    func a_question_asked_by_any_window_puts_the_next_one_off_for_hours_whatever_its_answer_was() {
        let now = opened + SelfUpdate.firstWait
        #expect(!SelfUpdate.checkIsDue(opened: opened, lastCheck: now - 60, now: now))
        #expect(SelfUpdate.checkIsDue(opened: opened, lastCheck: now - SelfUpdate.interval, now: now))
    }

    @Test("A clock put back does not put the next question off by as far as it went")
    func a_clock_put_back_does_not_put_the_next_question_off_by_as_far_as_it_went() {
        let now = opened + SelfUpdate.firstWait
        #expect(SelfUpdate.checkIsDue(opened: opened, lastCheck: now + 30 * 24 * 60 * 60, now: now))
    }

    @Test("The config folder is the one the kobo command uses")
    func the_config_folder_is_the_one_the_kobo_command_uses() {
        let home = URL(fileURLWithPath: "/Users/owner", isDirectory: true)
        #expect(SelfUpdate.configFolder(environment: [:], home: home).path == "/Users/owner/.config/kobo")
        #expect(SelfUpdate.configFolder(environment: ["KOBO_CONFIG_DIR": ""], home: home).path == "/Users/owner/.config/kobo")
        #expect(SelfUpdate.configFolder(environment: ["KOBO_CONFIG_DIR": "/elsewhere"], home: home).path == "/elsewhere")
    }

    @Test("A queue is held while its claim has time left and free once the time is past")
    func a_queue_is_held_while_its_claim_has_time_left_and_free_once_the_time_is_past() throws {
        let now = Date(timeIntervalSince1970: 1_800_000_000)
        let config = scratch("claim")
        defer { try? FileManager.default.removeItem(at: config) }
        #expect(!SelfUpdate.queueIsClaimed(config: config, now: now))
        try claim(in: config, token: "pid=41\nid=a-1\nexpires=1800000600\n")
        #expect(SelfUpdate.queueIsClaimed(config: config, now: now))
        #expect(!SelfUpdate.queueIsClaimed(config: config, now: now + 601))
    }

    @Test("A claim with no time in it is honoured for as long as the kobo command honours one")
    func a_claim_with_no_time_in_it_is_honoured_for_as_long_as_the_kobo_command_honours_one() throws {
        let now = Date()
        let config = scratch("unmarked")
        defer { try? FileManager.default.removeItem(at: config) }
        try claim(in: config, token: nil, made: now - 60)
        #expect(SelfUpdate.queueIsClaimed(config: config, now: now))
        try claim(in: config, token: nil, made: now - SelfUpdate.unmarkedClaim - 60)
        #expect(!SelfUpdate.queueIsClaimed(config: config, now: now))
    }

    @Test("The version of a bundle is read from its files as they are now")
    func the_version_of_a_bundle_is_read_from_its_files_as_they_are_now() throws {
        let folder = scratch("bundle")
        defer { try? FileManager.default.removeItem(at: folder) }
        let bundle = folder.appendingPathComponent("Cobalt.app", isDirectory: true)
        #expect(SelfUpdate.versionOnDisk(of: bundle) == nil)
        try writeBundle(bundle, version: "0.3.66")
        #expect(SelfUpdate.versionOnDisk(of: bundle) == "0.3.66")
        // Replaced the way the installer replaces it: the old folder goes
        // and a new one is moved into its place.
        try FileManager.default.removeItem(at: bundle)
        try writeBundle(bundle, version: "0.3.67")
        #expect(SelfUpdate.versionOnDisk(of: bundle) == "0.3.67")
    }

    @Test("A window running the installed release stays where it is")
    func a_window_running_the_installed_release_stays_where_it_is() throws {
        let bundle = URL(fileURLWithPath: "/Applications/Cobalt.app", isDirectory: true)
        let current = try hostUpdate("0.3.67", running: true)
        #expect(SelfUpdate.relaunchTarget(installed: current, appVersion: "0.3.67", bundle: bundle, onDisk: "0.3.67") == nil)
        #expect(SelfUpdate.relaunchTarget(installed: nil, appVersion: "0.3.67", bundle: bundle, onDisk: "0.3.68") == nil)
        // A build with no version of its own compares nothing.
        #expect(SelfUpdate.relaunchTarget(installed: try hostUpdate("0.3.68", running: false), appVersion: nil, bundle: bundle, onDisk: "0.3.68") == nil)
    }

    @Test("A window an update left behind reopens from the copy it came from once that copy is the new release")
    func a_window_an_update_left_behind_reopens_from_the_copy_it_came_from_once_that_copy_is_the_new_release() throws {
        let bundle = URL(fileURLWithPath: "/Applications/Cobalt.app", isDirectory: true)
        let newer = try hostUpdate("0.3.67", running: false)
        #expect(SelfUpdate.relaunchTarget(installed: newer, appVersion: "0.3.66", bundle: bundle, onDisk: "0.3.67") == bundle)
    }

    @Test("A copy the update could not replace is passed over for the app beside the installed command")
    func a_copy_the_update_could_not_replace_is_passed_over_for_the_app_beside_the_installed_command() throws {
        let bundle = URL(fileURLWithPath: "/Applications/Cobalt.app", isDirectory: true)
        let newer = try hostUpdate("0.3.67", running: false)
        #expect(SelfUpdate.relaunchTarget(installed: newer, appVersion: "0.3.66", bundle: bundle, onDisk: "0.3.66")?.path == "/hosts/selected/Cobalt.app")
        #expect(SelfUpdate.relaunchTarget(installed: try hostUpdate("0.3.67", running: false, app: nil), appVersion: "0.3.66", bundle: bundle, onDisk: "0.3.66") == nil)
    }

    @Test("An app replaced under a window whose command is already current reopens from its own copy")
    func an_app_replaced_under_a_window_whose_command_is_already_current_reopens_from_its_own_copy() throws {
        let bundle = URL(fileURLWithPath: "/Applications/Cobalt.app", isDirectory: true)
        let current = try hostUpdate("0.3.67", running: true)
        #expect(SelfUpdate.relaunchTarget(installed: current, appVersion: "0.3.66", bundle: bundle, onDisk: "0.3.67") == bundle)
        // A copy that is something else again is not the release, and a
        // window is never moved onto it.
        #expect(SelfUpdate.relaunchTarget(installed: current, appVersion: "0.3.66", bundle: bundle, onDisk: "0.3.70") == nil)
    }
}

@MainActor
@Suite("Updating this computer with nothing on screen")
struct BackgroundUpdateTests {
    @Test("Update availability follows the helper, the installation and the active job")
    func availability() async throws {
        let board = Board(["GET /api/state": .json(200, stateJSON())])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        #expect(store.macUpdateState == .connecting)
        await store.start()
        #expect(store.macUpdateState == .unmanaged)
        #expect(!(await store.updateInBackground()))
        board["GET /api/state"] = .json(200, stateJSON(api: "2"))
        await store.refresh()
        #expect(store.macUpdateState == .incompatible)
        board["GET /api/state"] = .json(200, installed("0.3.38", running: false))
        await store.refresh()
        let pending = try #require(store.newerInstalled)
        #expect(store.macUpdateState == .reopen(pending))
        store.serverStopped(said: "")
        #expect(store.macUpdateState == .disconnected(Lost(.stopped)))
        board["GET /api/state"] = .json(200, installed())
        await store.start()
        #expect(store.macUpdateState == .ready)
        #expect(!stage.asked.contains { $0.method == "POST" })

        board["POST /api/reader/check"] = .json(200, #"{"job": 14}"#)
        board["GET /api/job"] = .json(200, jobJSON(id: 14, title: "Checking the reader", running: true, kind: "send", volume: nil))
        store.open(errand: .check)
        await store.startErrand()
        #expect(store.macUpdateState == .busy)
        #expect(!(await store.updateInBackground()))
    }

    @Test("An update the window starts by itself opens no errand and is forgotten when it ends")
    func an_update_the_window_starts_by_itself_opens_no_errand_and_is_forgotten_when_it_ends() async {
        let board = Board([
            "GET /api/state": .json(200, installed()),
            "POST /api/update": .json(200, #"{"job": 12}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage, place: .send)
        await store.start()
        #expect(store.nothingInProgress)
        #expect(await store.updateInBackground())
        #expect(store.macUpdateState == .updating)
        #expect(store.backgroundUpdate == 12)
        #expect(store.errand.open == nil)
        #expect(store.place == .send)
        #expect(store.quitQuestion == nil)
        #expect(!store.nothingInProgress)
        // A second is not started over the first.
        #expect(!(await store.updateInBackground()))
        #expect(stage.asked.filter { $0.method == "POST" }.count == 1)

        board["GET /api/state"] = .json(200, installed(jobs: jobJSON(id: 12, title: "Updating Cobalt on this computer", running: true, kind: "computer", volume: nil)))
        await store.refresh()
        #expect(store.backgroundUpdate == 12)

        board["GET /api/state"] = .json(200, installed("0.3.38", running: false, jobs: jobJSON(id: 12, title: "Updating Cobalt on this computer", running: false, ok: "true", kind: "computer", volume: nil)))
        await store.refresh()
        #expect(store.backgroundUpdate == nil)
        #expect(store.newerInstalled?.installed == "0.3.38")
        #expect(store.nothingInProgress)
    }

    @Test("No update is started while a job is running or once a newer release is installed")
    func no_update_is_started_while_a_job_is_running_or_once_a_newer_release_is_installed() async {
        let board = Board([
            "GET /api/state": .json(200, installed()),
            "POST /api/update": .json(200, #"{"job": 12}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        // A job this window did not start, and is not following, still
        // counts.
        board["GET /api/state"] = .json(200, installed(jobs: jobJSON(id: 4, title: "Starting Sync", running: true, kind: "computer", volume: nil)))
        await store.refresh()
        #expect(store.running.isEmpty)
        #expect(!store.nothingInProgress)
        #expect(!(await store.updateInBackground()))

        board["GET /api/state"] = .json(200, installed("0.3.38", running: false))
        await store.refresh()
        #expect(store.nothingInProgress)
        #expect(!(await store.updateInBackground()))
        #expect(!stage.asked.contains { $0.method == "POST" })
    }

    @Test("A refused update is let go without a word")
    func a_refused_update_is_let_go_without_a_word() async {
        let board = Board([
            "GET /api/state": .json(200, installed()),
            "POST /api/update": .json(409, #"{"error": "Updating Cobalt on this computer has not finished yet. Wait for it, then try again.", "kind": "busy"}"#),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        #expect(!(await store.updateInBackground()))
        #expect(store.backgroundUpdate == nil)
        #expect(store.errand.problem.isEmpty)
        #expect(store.errand.open == nil)
    }

    @Test("Opening the update errand while one runs by itself shows that one and starts no other")
    func opening_the_update_errand_while_one_runs_by_itself_shows_that_one_and_starts_no_other() async {
        let board = Board([
            "GET /api/state": .json(200, installed()),
            "POST /api/update": .json(200, #"{"job": 12}"#),
            "GET /api/job": .json(200, jobJSON(id: 12, title: "Updating Cobalt on this computer", running: true, text: "Update kobo to 0.3.38 (beta)\n", next: 31, kind: "computer", volume: nil)),
        ])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage, place: .apps)
        await store.start()
        await store.updateInBackground()
        store.open(errand: .update)
        #expect(store.place == .reader)
        #expect(store.backgroundUpdate == nil)
        #expect(store.errand.job?.id == 12)
        await store.tick()
        let scene = ErrandScene.scene(for: store.errand, computer: store.computer, now: Date())
        #expect(scene.phase == .running)
        #expect(stage.asked.filter { $0.method == "POST" }.count == 1)
    }

    @Test("An errand on screen counts as something in progress")
    func an_errand_on_screen_counts_as_something_in_progress() async {
        let board = Board(["GET /api/state": .json(200, installed())])
        let stage = StandIn.stage(board.script)
        defer { stage.close() }
        let store = companion(stage)
        await store.start()
        #expect(store.nothingInProgress)
        store.open(errand: .check)
        #expect(!store.nothingInProgress)
        store.closeErrand()
        #expect(store.nothingInProgress)
    }
}
