import AppKit
import CobaltKit
import SwiftUI

/// Every state the app can be in, each with the answers a server would
/// have to give for it to get there.
///
/// A scenario is a script for the stand-in server and, where the state is
/// reached by doing something, the same calls the owner's clicks make. What
/// is drawn has therefore been through the client, the decoding and the
/// record exactly as it would be live. The command output quoted here is
/// what the commands really print.
@MainActor
enum Scenarios {
    @MainActor
    struct Scenario {
        var name: String
        var place: Place = .reader
        var routes: [String: StandIn.Reply] = [:]
        /// Answers to `/api/reader/read`, by the question asked.
        var reads: [String: StandIn.Reply] = [:]
        var appVersion: String? = "0.3.37"
        var origin: Origin = .finder
        var shots: Shots = .all
        /// Set when the window never gets a server, and why.
        var lost: Lost?
        /// The connection is still being made when the state is drawn.
        var starting = false
        /// How long the connection takes, in nanoseconds, for a state that
        /// is about a window that was open before there was a server
        /// behind it. The state is handed over at once, still starting.
        var late: UInt64?
        /// What the owner did to get here.
        var act: (@MainActor (Companion, Desk) async -> Void)?
        /// The same, for a state that needs the server to change its mind
        /// part way: a reader that goes once it has been ejected.
        var actOnStage: (@MainActor (Companion, StandIn.Stage) async -> Void)?
        /// The sheet this state is, when it is a question and not a place.
        var question: (@MainActor (Companion) -> NSAlert?)?
        /// Which of the app's surfaces the state is a state of.
        var surface: Surface = .window

        /// The same state with one route answering otherwise, and the
        /// errand it was opened on started against that answer.
        func refusing(_ route: String, _ reply: StandIn.Reply) -> Scenario {
            var changed = self
            changed.routes[route] = reply
            let before = act
            changed.act = { store, desk in
                await before?(store, desk)
                await store.startErrand()
            }
            return changed
        }

        func stage(rendering: Bool = true) async -> Staged {
            let answers = StandIn.routes(routes)
            let shots = shots
            let reads = reads
            let stage = StandIn.stage { asked in
                if asked.path == "/api/reader/read" {
                    return reads[asked.query["what"] ?? ""] ?? .json(404, #"{"error": "There is no such question.", "kind": "not_found"}"#)
                }
                if asked.path == "/api/reader/stats.png" {
                    return .bytes(200, Scenarios.statsPicture, type: "image/png")
                }
                if asked.path == "/api/reader/picture" {
                    return .bytes(200, Scenarios.sleepPicture(named: asked.query["name"] ?? ""), type: "image/jpeg")
                }
                guard asked.path == "/api/shot" else { return answers(asked) }
                let name = asked.query["name"] ?? ""
                switch shots {
                case .none:
                    return .json(502, #"{"error": "The picture could not be fetched: this computer does not seem to be online.", "kind": "unreachable"}"#)
                case .failing(let names) where names.contains(name):
                    return .json(502, #"{"error": "The picture could not be fetched.", "kind": "unreachable"}"#)
                case .all, .failing:
                    return .bytes(200, Scenarios.picture(named: name), type: "image/png")
                }
            }
            let desk = Desk()
            desk.rendering = rendering
            let lost = lost
            let starting = starting
            let late = late
            // The clock stands still, so a count of seconds reads the same
            // in every image of a state.
            Scenarios.drift = 0
            let store = Companion(place: place, appVersion: appVersion, origin: origin, now: { Scenarios.noon.addingTimeInterval(Scenarios.drift) }) {
                if starting {
                    try? await Task.sleep(nanoseconds: 3_600_000_000_000)
                }
                if let late {
                    try? await Task.sleep(nanoseconds: late)
                }
                if let lost { return .failure(lost) }
                return .success(stage.client(patience: Patience(everything: 3600)))
            }
            store.cacheWallpapers = false
            // A state in which the first answer never comes cannot be
            // waited for, so it is started and left to get as far as it
            // gets.
            var unanswered = starting
            if case .silence = routes["GET /api/state"] { unanswered = true }
            if late != nil {
                Task { await store.start() }
            } else if unanswered {
                Task { await store.start() }
                try? await Task.sleep(nanoseconds: 250_000_000)
            } else {
                await store.start()
            }
            await act?(store, desk)
            await actOnStage?(store, stage)
            return Staged(store: store, desk: desk, stage: stage)
        }
    }

    /// What is drawn for a state. Most are the window. The rest are the
    /// things the window is not: the sheet that connects an app to an
    /// account, and a pane of Settings.
    enum Surface: Equatable {
        case window
        case connectSheet
        case settings(SettingsWindow.Tab)
        /// One Kobo's settings sheet, for the Kobo named.
        case readerSettings(String)
    }

    @MainActor
    struct Staged {
        var store: Companion
        var desk: Desk
        var stage: StandIn.Stage

        func close() { stage.close() }
    }

    nonisolated static let noon = Date(timeIntervalSince1970: 1_795_176_000)
    /// How long after noon it is, for the states that are about time
    /// having passed. One state is staged at a time.
    nonisolated(unsafe) static var drift: TimeInterval = 0

    /// Starts something that will not finish, and gives the record a moment
    /// to reach the state the unfinished thing leaves it in.
    private static func midway(_ work: @escaping @MainActor () async -> Void) async {
        Task { await work() }
        try? await Task.sleep(nanoseconds: 250_000_000)
    }

    // The answers.
    //
    // An answer made by calling one of these functions is worked out each
    // time it is asked for and not kept, and so are the lists of states at
    // the foot of the file. Kept ones read better, but the Swift 6.1 that
    // CI builds with stops with a fault of its own, not an error, on a kept
    // value whose making calls a function that has a default taken from
    // another value here. Nothing is drawn often enough for it to matter.

    private static func json(_ value: Any) -> String {
        guard let data = try? JSONSerialization.data(withJSONObject: value, options: [.sortedKeys]) else { return "{}" }
        return String(decoding: data, as: UTF8.self)
    }

    private static func ok(_ value: Any) -> StandIn.Reply { .json(200, json(value)) }

    private static func refuse(_ status: Int, _ kind: String, _ sentence: String) -> StandIn.Reply {
        .json(status, json(["error": sentence, "kind": kind]))
    }

    // Not held to the main actor: `clara` is what several of the functions
    // below take when no volume is given, and a default held to an actor is
    // the other half of what Swift 6.1 stops on, described above.
    private nonisolated static let clara = "/Volumes/KOBOeReader"
    private nonisolated static let libra = "/Volumes/KOBOeReader 1"
    private static let noRelease = "The Kobo installer is missing. Reinstall Cobalt from https://bandarlabs.github.io/Cobalt/ and reopen the app."

    private static func reader(
        volume: String = clara,
        model: String = "Kobo Clara BW",
        firmware: String = "4.45.23697",
        standing: String = "absent",
        cobalt: String? = nil,
        refusal: String? = nil,
        untested: String? = nil,
        problem: String? = nil,
        free: Int = 5_200_000_000,
        writable: Bool = true,
        savedAs: String? = nil
    ) -> [String: Any] {
        [
            "volume": volume, "model": model, "model_code": "N365", "firmware": firmware,
            "supported": refusal == nil, "refusal": refusal ?? NSNull(), "untested": untested ?? NSNull(),
            "standing": standing,
            "cobalt": cobalt.map { ["cobalt_version": $0, "channel": "stable"] as [String: Any] } ?? NSNull(),
            "cobalt_problem": problem ?? NSNull(), "free_bytes": free, "writable": writable,
            "saved_as": savedAs ?? NSNull(), "menu_corner": "bottom right",
        ]
    }

    private static func state(
        _ readers: [[String: Any]] = [],
        jobs: [[String: Any]] = [],
        attached: Int? = nil,
        blocked: [String] = [],
        release: String? = "0.3.37",
        api: Int = 1,
        kobo: String = "0.3.37",
        saved: [[String: Any]]? = nil,
        awaiting: Bool = false,
        ejects: Bool = true,
        update: [String: Any]? = nil
    ) -> StandIn.Reply {
        var answer: [String: Any] = ["awaiting": awaiting]
        // A server that keeps no list of linked readers sends none, and
        // most states here are drawn as that server would have them.
        if let saved { answer["saved"] = saved }
        return ok(answer.merging([
            "api": api,
            "computer": [
                "kobo": kobo, "os": "macos", "release": release ?? NSNull(),
                "release_problem": release == nil ? noRelease : NSNull(), "ejects": ejects, "upload_limit": 536_870_912, "network": true,
                "update": update ?? NSNull(),
            ] as [String: Any],
            "attached": attached ?? readers.count, "blocked": blocked, "readers": readers, "jobs": jobs,
        ]) { old, _ in old })
    }

    /// How far a first install has got, as the server reports it.
    private static func setup(_ stage: String, waited: Int = 0, savedAs: String? = nil, secured: Bool? = nil, notes: [String] = []) -> [String: Any] {
        ["stage": stage, "waited": waited, "limit": 300, "saved_as": savedAs ?? NSNull(), "secured": secured ?? NSNull(), "notes": notes]
    }

    /// A first install caught at one stage: found running when the window
    /// opened, which is also what resuming after the window was closed is.
    private static func path(_ name: String, _ stage: String, running: Bool, ok succeeded: Bool? = nil, readers: [[String: Any]] = [], waited: Int = 0, savedAs: String? = nil, secured: Bool? = nil, notes: [String] = [], ejects: Bool = true, text: String = setUp, after seconds: TimeInterval = 70) -> Scenario {
        let progress = setup(stage, waited: waited, savedAs: savedAs, secured: secured, notes: notes)
        var summary = Scenarios.running(3, "Installing Cobalt")
        summary["setup"] = progress
        var report: [String: Any] = [
            "id": 3, "kind": "reader", "title": "Installing Cobalt", "running": running, "ok": succeeded ?? NSNull(), "code": NSNull(),
            "text": text, "next": text.utf8.count, "volume": clara, "setup": progress,
        ]
        if !running, succeeded == nil { report["ok"] = true }
        return Scenario(
            name: name,
            routes: ["GET /api/state": state(readers, jobs: [summary], saved: [], ejects: ejects), "GET /api/job": ok(report)],
            act: { store, _ in
                await store.tick()
                drift = seconds
            }
        )
    }

    /// `reason` is the server's own sentence for a failure it knows, quoted
    /// from the server as the commands' output is quoted from the commands.
    private static func job(_ id: Int, _ title: String, running: Bool, ok succeeded: Bool? = nil, text: String = "", kind: String = "reader", volume: String? = clara, reason: String? = nil) -> StandIn.Reply {
        ok([
            "id": id, "kind": kind, "title": title, "running": running, "ok": succeeded ?? NSNull(),
            "code": succeeded == false ? 1 : NSNull(), "text": text, "next": text.utf8.count, "volume": volume ?? NSNull(),
            "reason": reason ?? NSNull(),
        ])
    }

    private static func running(_ id: Int, _ title: String, kind: String = "reader", volume: String? = clara) -> [String: Any] {
        ["id": id, "kind": kind, "title": title, "running": true, "ok": NSNull(), "volume": volume ?? NSNull()]
    }

    private static var installPlan: StandIn.Reply {
        ok([
            "undo": false, "release": "0.3.73", "untested": NSNull(),
            "lines": [
                "would install Cobalt into /Volumes/KOBOeReader/.adds/cobalt",
                "would enable the firmware's root SSH server by renaming .kobo/ssh-disabled",
                "would stage this computer's public key for root, and close password login",
                "would add a Cobalt entry to the reader's own menu",
                "would copy Welcome from Cobalt.txt into the library",
                "would eject, then wait up to 5 minutes for the reader to come back on Wi-Fi",
                "nothing outside the book partition",
            ],
        ])
    }

    private static var removePlan: StandIn.Reply {
        ok([
            "undo": true, "release": NSNull(), "untested": NSNull(),
            "lines": [
                "would remove managed Cobalt trees under /Volumes/KOBOeReader/.adds/cobalt after moving any owner folders into a free .adds/cobalt.recovery.N directory",
                "would remove /Volumes/KOBOeReader/.adds/cobalt-launch.sh and the exact Cobalt line from .adds/nm/cobalt and .adds/nm/menu",
                "would leave any .adds/cobalt.unusable[.N] quarantine for explicit inspection",
                "would disable the firmware's SSH server by renaming .kobo/ssh-enabled back",
                "nothing else on the reader is touched",
            ],
        ])
    }

    private static let found = "found Kobo Clara BW (N365, profile clara-bw-391, device code 391) at /Volumes/KOBOeReader · firmware 4.45.23697\n\nReady to install Cobalt:\n  Model: Kobo Clara BW (device code 391, profile clara-bw-391)\n  Firmware: 4.45.23697\n  Mount: /Volumes/KOBOeReader\n  Release: Cobalt 0.3.37 (stable)\n"

    private static let setUp = found + """

    Set up /Volumes/KOBOeReader:
      · 212 files installed into .adds/cobalt
      · the firmware's SSH server is enabled, and starts at the next
        restart
      · volume ejected

    Next, on the reader:

      1. After the host has safely ejected it, disconnect the USB cable.
      2. It restarts by itself: ejecting leaves the archive where the firmware
         looks, so it shows its Updating screen, takes it, and reboots. The SSH
         server starts with that boot.
      3. Join it to Wi-Fi if it is not already.
      4. Open the bottom-right Kobo menu and choose Cobalt.

    Cobalt itself is started from the Cobalt entry in the reader's own menu, or
    from .adds/cobalt-launch.sh. Starting it stops the reader and takes the
    screen; a restart always returns to the stock reader.

    """

    private static let waitingForWifi = setUp + "\nWaiting up to 5 minutes for the reader to come back on 192.168.1.0/24. Ctrl-C to stop.\n....."

    private static let installed = setUp + "\nWaiting up to 5 minutes for the reader to come back on 192.168.1.0/24. Ctrl-C to stop.\n.....\nThe reader is back on Wi-Fi at 192.168.1.20.\nSaved as kobo.\n"

    private static let removed = """
    found Kobo Clara BW (N365, profile clara-bw-391, device code 391) at /Volumes/KOBOeReader · firmware 4.45.23697

    Undone on /Volumes/KOBOeReader:
      · Cobalt removed
      · SSH disabled again (takes effect at the next restart)
      · no settings to restore
      · volume left mounted

    Owner data was preserved for manual backup or deletion in:
      .adds/cobalt.recovery.0

    A key this tool staged is taken back with the archive it was in. One the
    reader has already extracted stays in authorized_keys under root's home
    directory, which is on the root filesystem, and USB does not reach it.

    """

    private static let truncated = found + "kobo: /Users/owner/.local/share/kobo/release/cobalt-0.3.37-KoboRoot.tgz is truncated: manifest says 27699108 bytes, found 9000000\n"

    private static func entry(_ id: String, _ title: String, _ summary: String, _ version: String, installed: String? = nil, update: Bool = false, runs: Bool = true, minimum: String = "0.3.30", bytes: Int = 1_900_412, fits: Bool = true) -> [String: Any] {
        [
            "id": id, "title": title, "label": title, "summary": summary, "version": version,
            "installed_version": installed ?? NSNull(), "update_available": update, "minimum_cobalt_version": minimum,
            "runs_on_this_reader": runs, "capabilities": [] as [String], "bytes": bytes, "fits": fits,
        ]
    }

    /// One app as the store describes it. The names of the pictures are the
    /// ones the project's site publishes, so a render given that folder
    /// shows the real screens.
    private static func known(_ id: String, _ title: String, _ summary: String, _ version: String = "1.0.0", shots: [(String, String)] = [], description: String? = nil, access: [String] = [], notes: String = "", setup: [[String: Any]] = [], account: [String: Any]? = nil) -> [String: Any] {
        [
            "id": id, "title": title, "summary": summary, "description": description ?? summary,
            "version": version, "release_notes": notes.isEmpty ? NSNull() : notes, "access": access, "setup": setup,
            "account": account ?? NSNull(),
            "shots": shots.map { ["name": $0.0, "caption": $0.1, "width": 1072, "height": 1448] as [String: Any] },
        ]
    }

    private static let summaries: [String: String] = [
        "rss": "Follow sites and read their articles as pages.",
        "panels": "Read comics from CBZ files, a page or a panel at a time.",
        "vault": "Keep Markdown notes on the reader.",
        "backgammon": "Play complete solo or pass-and-play backgammon on one Kobo.",
        "crossword": "Solve a crossword with the on-screen keyboard.",
        "sudoku": "Solve sudoku puzzles with pencil marks.",
        "nonograms": "Solve picture logic puzzles.",
        "lichess": "Play chess against the computer or other people.",
        "morse": "Learn Morse code by ear and by eye.",
        "habits": "Tick off the things you mean to do every day.",
        "todo": "Keep a list of things to do.",
        "atlas": "Carry offline maps of the places you choose.",
        "homepanel": "See and switch the things in your home.",
        "syncthing": "Keep a folder on the reader in step with your computer.",
        "terminal": "Run a shell on the reader.",
        "gallery": "See every interface component on real hardware.",
        "tide-table": "See high and low water for a harbour, a month ahead.",
    ]

    private static let longDescription = """
    Solve a full-size crossword on the reader. The grid fills the top of the screen and the clue for the square you are on sits under it; tap a square to move, tap it again to turn from across to down.

    Letters go in with an on-screen keyboard that takes the bottom third of the screen and leaves the grid where it was, so nothing jumps when you start typing. A wrong letter is not marked until you ask, and asking is a choice in the menu and not a button beside the grid, so it cannot be pressed by accident.

    Puzzles are plain files in the format most free crosswords are published in. Send one from your computer and it appears in the list; the reader keeps your place in each, and a finished puzzle stays finished. Nothing is fetched from the network, and the app works the same on a train as at home.

    A puzzle with a rebus square, a circled square or a shaded one is drawn as its setter meant it. Diagramless puzzles are not supported, and a puzzle larger than twenty-three squares a side is refused with a sentence that says so, because the squares would be too small to tap.
    """

    private static var storeAnswer: StandIn.Reply {
        ok([
            "groups": [
                ["id": "reading", "title": "Reading and listening", "apps": ["rss", "panels", "vault"]],
                ["id": "games", "title": "Games", "apps": ["backgammon", "lichess", "crossword", "morse", "sudoku", "nonograms"]],
                ["id": "everyday", "title": "Everyday tools", "apps": ["habits", "todo", "atlas"]],
                ["id": "home-and-computer", "title": "Home and computer", "apps": ["homepanel", "syncthing"]],
                ["id": "developers", "title": "For developers", "apps": ["terminal", "gallery"]],
            ] as [[String: Any]],
            "apps": [
                "rss": known("rss", "Feeds", summaries["rss"]!, "1.4.0", shots: [("feeds.png", "The list of sites, with how many articles are unread")], access: ["Connects to online services"], notes: "Articles keep their pictures when they are saved for reading offline."),
                "panels": known("panels", "Panels", summaries["panels"]!, "1.0.0", shots: [("panels.png", "A page of a comic, whole"), ("panels/library.png", "The comics on the reader"), ("panels/reader.png", "One panel filling the screen")]),
                "vault": known("vault", "Vault", summaries["vault"]!, "1.1.0", shots: [("vault.png", "A note open for reading")]),
                "backgammon": known("backgammon", "Backgammon", summaries["backgammon"]!, "1.0.1", shots: [("backgammon.png", "Backgammon in the middle of a game against the computer"), ("backgammon/backgammon-opening.png", "A new game against the computer"), ("backgammon/backgammon-match.png", "The score of a match to five points")], description: "Play complete backgammon on one Kobo, solo against the computer or passing the reader between two people. The doubling cube, the Crawford rule and matches to a number of points are all there, and a game left half way is where you left it.", notes: "Against the computer, the cube is now offered when it should be."),
                "crossword": known("crossword", "Crossword", summaries["crossword"]!, "2.1.0", shots: [("crossword.png", "A puzzle part way through"), ("crossword/crossword-play.png", "The keyboard up, with the clue above it"), ("crossword/completed.png", "A finished puzzle")], description: longDescription, notes: "Rebus squares take more than one letter."),
                "lichess": known("lichess", "Chess", summaries["lichess"]!, "1.2.0", shots: [("lichess.png", "A game against the computer, with white to move"), ("lichess/computer-selection.png", "Playing the computer offline, with the legal moves for the selected bishop marked"), ("lichess/computer-large-text.png", "The same game at the largest text size"), ("lichess/challenge.png", "An incoming challenge from another player"), ("lichess/candidate.png", "A rated rapid game found and ready to open")], description: "Play chess on the reader. Against the computer it needs no network. With an account it finds rated games and takes challenges from other people, and a game you leave is where you left it.", access: ["Connects to online services", "Can keep the reader awake while in use"], notes: "The legal moves for a selected piece are marked on the board."),
                "morse": known("morse", "Morse", summaries["morse"]!, shots: [("morse.png", "A letter sounded and shown, with the last ten answers")]),
                "sudoku": known("sudoku", "Sudoku", summaries["sudoku"]!, shots: [("sudoku.png", "A puzzle with pencil marks")]),
                "nonograms": known("nonograms", "Nonograms", summaries["nonograms"]!, shots: [("nonograms.png", "A fifteen by fifteen puzzle")]),
                "habits": known("habits", "Habits", summaries["habits"]!, shots: [("habits.png", "A week of habits")]),
                "todo": known("todo", "To Do", summaries["todo"]!, shots: [("todo.png", "A list with two things done")]),
                "atlas": known("atlas", "Atlas", summaries["atlas"]!, "0.8.0"),
                "homepanel": known("homepanel", "Home Panel", summaries["homepanel"]!, shots: [("homepanel.png", "The lights and the heating in one room")], access: ["Connects to services on your network", "Can keep the reader awake while in use"], setup: [
                    ["text": "Set up the reader once over USB.", "command": "kobo setup", "link": NSNull()],
                    ["text": "Connect Home Panel to your Home Assistant server. You will be asked for its address and a long-lived access token.", "command": "kobo connect homepanel", "link": ["label": "Home Panel README", "url": "https://bandarlabs.github.io/Cobalt/apps/homepanel/"]],
                ], account: [
                    "service": "Home Assistant", "asks_server": true, "server_example": "https://homeassistant.example:8123",
                    "asks_username": false, "hint": "Create a long-lived access token on your Home Assistant profile page.",
                ]),
                "syncthing": known("syncthing", "Syncthing", summaries["syncthing"]!, shots: [("syncthing.png", "A folder in step, and when it last changed")], access: ["Connects to services on your network", "Reads and writes the reader's library"]),
                "terminal": known("terminal", "Terminal", summaries["terminal"]!, shots: [("terminal.png", "A shell on the reader")]),
                "gallery": known("gallery", "Components", summaries["gallery"]!, shots: [("components.png", "Buttons, lists and type at their real size")]),
            ] as [String: Any],
        ])
    }

    private static var onReader: StandIn.Reply {
        ok(["apps": [
            entry("backgammon", "Backgammon", summaries["backgammon"]!, "1.0.0", installed: "1.0.0", bytes: 640_300),
            entry("rss", "Feeds", summaries["rss"]!, "1.3.0", installed: "1.3.0"),
            entry("panels", "Panels", summaries["panels"]!, "0.9.2", installed: "0.9.2"),
            entry("vault", "Vault", summaries["vault"]!, "1.1.0", installed: "1.1.0"),
        ]])
    }

    private static var published: StandIn.Reply {
        ok(["apps": [
            entry("backgammon", "Backgammon", summaries["backgammon"]!, "1.0.1", installed: "1.0.0", update: true, bytes: 640_300),
            entry("rss", "Feeds", summaries["rss"]!, "1.4.0", installed: "1.3.0", update: true),
            entry("panels", "Panels", summaries["panels"]!, "1.0.0", installed: "0.9.2", update: true, runs: false, minimum: "0.4.0"),
            entry("vault", "Vault", summaries["vault"]!, "1.1.0", installed: "1.1.0"),
            entry("crossword", "Crossword", summaries["crossword"]!, "2.1.0", bytes: 2_310_000),
            entry("lichess", "Chess", summaries["lichess"]!, "1.2.0", bytes: 3_100_000),
            entry("morse", "Morse", summaries["morse"]!, "1.0.0", bytes: 540_000),
            entry("sudoku", "Sudoku", summaries["sudoku"]!, "1.0.0", bytes: 880_000),
            entry("nonograms", "Nonograms", summaries["nonograms"]!, "1.0.0", bytes: 910_000),
            entry("habits", "Habits", summaries["habits"]!, "1.0.0", bytes: 720_000),
            entry("todo", "To Do", summaries["todo"]!, "1.0.0", bytes: 700_000),
            entry("atlas", "Atlas", summaries["atlas"]!, "0.8.0", bytes: 412_000_000, fits: false),
            entry("homepanel", "Home Panel", summaries["homepanel"]!, "1.0.0", bytes: 1_400_000),
            entry("syncthing", "Syncthing", summaries["syncthing"]!, "1.0.0", bytes: 9_800_000),
            entry("terminal", "Terminal", summaries["terminal"]!, "1.0.0", bytes: 1_100_000),
            entry("gallery", "Components", summaries["gallery"]!, "1.0.0", bytes: 1_911_388),
            entry("tide-table", "Tide Table", summaries["tide-table"]!, "1.0.0", runs: false, minimum: "0.4.0", bytes: 388_000),
        ]])
    }

    private static var withCobalt: StandIn.Reply { state([reader(standing: "current", cobalt: "0.3.37")]) }
    private static var appsBase: [String: StandIn.Reply] {
        [
            "GET /api/state": state([reader(standing: "current", cobalt: "0.3.37", free: 310_000_000)]),
            "GET /api/store": storeAnswer, "GET /api/apps": onReader, "POST /api/apps/catalog": published,
        ]
    }

    /// A folder of real pictures to answer with, when the render is given
    /// one. Without it each picture is a plain drawing of a screen.
    nonisolated(unsafe) static var pictures: URL?
    nonisolated(unsafe) private static var drawn: [String: Data] = [:]
    private nonisolated static let drawing = NSLock()

    /// The bytes for a picture: the published one when there is a folder of
    /// them and it is there, and otherwise a stand-in drawn here, so the
    /// render needs nothing but itself.
    ///
    /// Called from whichever thread the stand-in server answers on, so the
    /// store of pictures already made is kept under a lock.
    nonisolated static func picture(named name: String) -> Data {
        drawing.lock()
        defer { drawing.unlock() }
        if let found = drawn[name] { return found }
        var data = pictures.flatMap { try? Data(contentsOf: $0.appendingPathComponent(name)) }
        if data == nil {
            let size = NSSize(width: 1072, height: 1448)
            if let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 1072, pixelsHigh: 1448, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0),
               let context = NSGraphicsContext(bitmapImageRep: bitmap) {
                NSGraphicsContext.saveGraphicsState()
                NSGraphicsContext.current = context
                NSColor.white.setFill()
                NSRect(origin: .zero, size: size).fill()
                let title = (name as NSString).lastPathComponent.replacingOccurrences(of: ".png", with: "")
                NSAttributedString(string: title, attributes: [.font: NSFont.systemFont(ofSize: 54, weight: .semibold), .foregroundColor: NSColor.black]).draw(at: NSPoint(x: 72, y: 1300))
                NSColor(white: 0.25, alpha: 1).setFill()
                NSRect(x: 72, y: 1268, width: 928, height: 3).fill()
                NSColor(white: 0.55, alpha: 1).setFill()
                for row in 0..<16 {
                    NSRect(x: 72, y: 1180 - CGFloat(row) * 64, width: row % 4 == 3 ? 520 : 928, height: 14).fill()
                }
                NSGraphicsContext.restoreGraphicsState()
                data = bitmap.representation(using: .png, properties: [:])
            }
        }
        let bytes = data ?? Data()
        drawn[name] = bytes
        return bytes
    }

    /// Which pictures the stand-in server can supply.
    enum Shots {
        case all
        /// The computer is offline and nothing is cached.
        case none
        case failing(Set<String>)
    }

    private static let chromeStep = "Chrome: open chrome://extensions, turn on Developer mode, choose Load unpacked and pick\n  /Users/owner/.config/kobo/clip/extension"
    private static let safariStep = "Safari: right-click a link and choose Services, then Send to Kobo. For the page you are on, select its address and do the same.\n  A full Safari extension needs a signed Mac app, which this is not."

    private static func browser(_ id: String, _ title: String, setUp: Bool, step: String = "") -> [String: Any] {
        ["id": id, "title": title, "set_up": setUp, "step": step]
    }

    /// One thing waiting, as the server lists it. `ago` is how long before
    /// the render's noon it began to wait.
    private static func waiting(_ id: String, _ title: String, kind: String = "article", file: String? = nil, bytes: Int = 412_000, site: String? = nil, reader: String? = nil, ago: TimeInterval) -> [String: Any] {
        var item: [String: Any] = ["id": id, "title": title, "kind": kind, "bytes": bytes, "since": Int(noon.timeIntervalSince1970 - ago)]
        if let file { item["file"] = file }
        if let site { item["site"] = site }
        if let reader { item["reader"] = reader }
        return item
    }

    private static var threeWaiting: [[String: Any]] {
        [
            waiting("a1", "The Tides of the Severn Estuary", site: "example.org", ago: 3 * 3600),
            waiting("b1", "Middlemarch", kind: "book", file: "Middlemarch.epub", bytes: 1_240_000, ago: 26 * 3600),
            waiting("b2", "Field Guide to Estuary Birds", kind: "book", file: "Field Guide to Estuary Birds.pdf", bytes: 38_600_000, ago: 26 * 3600),
        ]
    }

    private static func sendAnswer(readers: [String] = ["kobo"], waiting: [[String: Any]], background: Bool? = false, reached: (String, TimeInterval)? = ("kobo", 2 * 86_400)) -> [String: Any] {
        var answer: [String: Any] = [
            "readers": readers.map { ["name": $0, "paired": true] as [String: Any] },
            "waiting": waiting,
        ]
        if let background { answer["background"] = ["supported": true, "on": background] as [String: Any] }
        if let reached { answer["reached"] = ["reader": reached.0, "at": Int(noon.timeIntervalSince1970 - reached.1)] as [String: Any] }
        return answer
    }

    /// Nothing waiting, and a history of what went and what did not.
    private static var sendHistory: [String: Any] {
        var answer = sendAnswer(waiting: [])
        let now = Int(noon.timeIntervalSince1970)
        answer["history"] = [
            ["id": "h0", "at": now - 120, "title": "https://tides.example.org/tables/2026", "url": "https://tides.example.org/tables/2026", "kind": "article", "outcome": "failed", "note": "The site requires human verification before it shows the article."],
            ["id": "h1", "at": now - 900, "title": "How the Tide Tables Are Made, and Why They Are Sometimes Wrong", "url": "https://tides.example.org/how-the-tables-are-made", "site": "tides.example.org", "kind": "article", "outcome": "sent"],
            ["id": "h2", "at": now - 7_200, "title": "Common kingfisher", "url": "https://en.wikipedia.org/wiki/Common_kingfisher", "site": "en.wikipedia.org", "kind": "article", "outcome": "sent", "note": "It was already on your Kobo."],
            ["id": "h3", "at": now - 90_000, "title": "Middlemarch", "kind": "book", "outcome": "sent"],
        ] as [[String: Any]]
        return answer
    }

    private static var sendReady: StandIn.Reply { ok(sendAnswer(waiting: threeWaiting)) }
    private static var sendIdle: [String: StandIn.Reply] {
        ["GET /api/state": withCobalt, "GET /api/send": ok(sendAnswer(waiting: []))]
    }
    private static var sendBase: [String: StandIn.Reply] { ["GET /api/state": withCobalt, "GET /api/send": sendReady] }

    /// A file of the given size that takes no room on disk, for the states
    /// that are about how large a file is.
    private static func file(_ name: String, bytes: UInt64) -> URL {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("cobalt-render", isDirectory: true)
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let url = folder.appendingPathComponent(name)
        FileManager.default.createFile(atPath: url.path, contents: nil)
        if let handle = try? FileHandle(forWritingTo: url) {
            try? handle.truncate(atOffset: bytes)
            try? handle.close()
        }
        return url
    }

    private static func with(_ base: [String: StandIn.Reply], _ more: [String: StandIn.Reply]) -> [String: StandIn.Reply] {
        base.merging(more) { _, new in new }
    }

    // The states.

    static var all: [Scenario] { reader + work + firstRun + apps + send + errands + settings + panels + window }

    /// A sleep picture as the reader would send it: the shipped one from
    /// the project's assets when the render runs in a checkout, and a drawn
    /// stand-in otherwise.
    nonisolated static func sleepPicture(named name: String) -> Data {
        let file = name.hasPrefix("cobalt.") ? String(name.dropFirst("cobalt.".count)) : name
        let asset = URL(fileURLWithPath: FileManager.default.currentDirectoryPath).appendingPathComponent("assets/wallpapers/\(file)")
        if name.hasPrefix("moons-") {
            return pictures.flatMap { try? Data(contentsOf: $0.appendingPathComponent(name)) } ?? Data()
        }
        return (try? Data(contentsOf: asset)) ?? picture(named: name)
    }

    /// The picture `kobo stats --out` drew, from the folder of pictures the
    /// render was given, and a stand-in without one.
    nonisolated static var statsPicture: Data {
        pictures.flatMap { try? Data(contentsOf: $0.appendingPathComponent("reading-stats.png")) } ?? picture(named: "stats")
    }

    private static func stats(kept: Bool) -> StandIn.Reply {
        ok(["received": 1_798_700_000, "kept": kept, "books": 212, "finished": 12, "pages": 4310, "articles_read": 86, "words": 214_903, "year": 2026, "days_read": 289, "days_in_a_row": 7])
    }

    // The app panels and the Reader settings pane. Every answer is what the
    // kobo command printed with --json against the simulator.

    private static let panelReads: [String: StandIn.Reply] = [
        "apps": ok(["cobalt_version": "0.3.64", "apps": ["birds", "flashcards", "frame", "lichess", "musicstand", "paperterm", "readeck", "syncthing", "vault"]]),
        "frame": ok(["photos": [
            ["id": "f1", "taken": 1723446000, "album": "Goa", "name": "Morning at Palolem"],
            ["id": "f2", "taken": 1723446000, "album": "Goa", "name": "Fort Aguada"],
            ["id": "f3", "taken": 1723532400, "album": "Goa", "name": "Spice farm"],
            ["id": "f4", "taken": 1740900000, "album": "Family", "name": "Grandmother's garden"],
            ["id": "f5", "taken": 1766300000, "album": "Family", "name": "Winter lunch"],
        ]]),
        "musicstand": ok(["scores": [
            ["id": "s1", "title": "Gymnopédie No. 1", "pages": 3],
            ["id": "s2", "title": "Prelude in C major", "pages": 2],
            ["id": "s3", "title": "Scarborough Fair", "pages": 1],
        ], "failures": [] as [Any]]),
        "scoremodels": ok(["solo": true, "band": true, "folder": "/Users/owner/.local/share/kobo/musicstand-models"]),
        "vault": ok(["notes": [
            ["id": "n1", "path": "index.md", "bytes": 420, "synced": false],
            ["id": "n2", "path": "Journal/2026-12-01.md", "bytes": 1200, "synced": false],
            ["id": "n3", "path": "Journal/2026-12-02.md", "bytes": 980, "synced": false],
            ["id": "n4", "path": "Reading/Middlemarch.md", "bytes": 3100, "synced": false],
            ["id": "n5", "path": "Recipes/Dal.md", "bytes": 640, "synced": true],
        ], "failures": [] as [Any]]),
        "vaults": ok(["vaults": [
            ["name": "Notes", "path": "/Users/owner/Documents/Notes", "opened": 1_765_000_000],
            ["name": "Work", "path": "/Users/owner/Library/Mobile Documents/iCloud~md~obsidian/Documents/Work", "opened": NSNull()],
        ]]),
        "birds": ok(["running": false, "state": "stopped", "source": "http://localhost:8080", "delivered_at": NSNull(), "failing_since": NSNull(), "cause": NSNull(), "log": "/Users/owner/.local/state/cobalt/birds/listener.log"]),
        "sync": ok(["set_up": false]),
        "paperterm": ok(["paired": true, "reaches": true, "paired_hosts": ["192.168.1.40", "studio.tail0000.ts.net"], "address": "192.168.1.40", "port": 9332, "listener": NSNull(), "launcher": "/Users/owner/.local/share/kobo/launcher/kobo"]),
        "sleep": ok(["appearance": "auto", "stay": true, "after_minutes": 15, "after_choices": [5, 15, 30, 60], "wallpaper": [
            "chosen": "cobalt.great-wave.jpg", "border": false, "logo": "bottom",
            "pictures": [
                ["name": "cobalt", "title": "Cobalt", "sent": false, "chosen": false],
                ["name": "moons-night", "title": "Moons, night", "sent": false, "chosen": false],
                ["name": "moons-paper", "title": "Moons, paper", "sent": false, "chosen": false],
                ["name": "cobalt.great-wave.jpg", "title": "The Great Wave", "sent": false, "chosen": true],
                ["name": "cobalt.dore-empyrean.jpg", "title": "The Empyrean", "sent": false, "chosen": false],
                ["name": "cobalt.durer-melencolia.jpg", "title": "Melencolia I", "sent": false, "chosen": false],
                ["name": "cobalt.apollo-11-liftoff.jpg", "title": "Apollo 11", "sent": false, "chosen": false],
                ["name": "cobalt.lange-migrant-mother.jpg", "title": "Migrant Mother", "sent": false, "chosen": false],
            ] as [[String: Any]],
        ] as [String: Any]]),
        "updates": ok(["cobalt": true, "apps": true, "channel": "stable"]),
        "lastbackup": ok(["taken": "2026-11-19T08:30:00Z", "bytes": 21_852_384, "folder": "/Users/owner/.local/share/kobo/backups/N000/20261119T083000Z"]),
        "notes": ok([
            "installed": "0.3.37",
            "can_update_now": true,
            "channel": "stable",
            "releases": [
                [
                    "version": "0.3.39", "published": "2026-11-22T10:00:00Z", "url": "https://example.org/releases/v0.3.39",
                    "notes": "Built from the main branch.\n\n- **Wi-Fi on the reader.** Joining a network from Settings no longer drops the saved password.\n- **Light.** Warmth follows the time of day when it is set to.",
                ],
                [
                    "version": "0.3.38", "published": "2026-11-20T10:00:00Z", "url": "https://example.org/releases/v0.3.38",
                    "notes": "- **Sleep wallpaper.** Pictures sent from a computer can be fitted to the screen or fill it.",
                ],
            ] as [[String: Any]],
        ]),
        "timezone": ok(["zone": ["id": "Asia/Kolkata", "city": "Kolkata", "offset_minutes": 330]]),
        "zones": ok(["zones": [
            ["id": "Europe/London", "city": "London", "offset_minutes": 0],
            ["id": "Asia/Kolkata", "city": "Kolkata", "offset_minutes": 330],
            ["id": "America/New_York", "city": "New York", "offset_minutes": -300],
        ]]),
    ]

    private static func tool(_ name: String, _ app: PanelApp) -> Scenario {
        var apps = ["sidekick", "deck", "draft"]
        if ![.receive, .access, .stats].contains(app) && !apps.contains(app.rawValue) { apps.append(app.rawValue) }
        return panel("tool-" + name, app, reads: ["apps": ok(["cobalt_version": "0.3.74", "apps": apps])])
    }

    private static func mirror(
        _ name: String, _ state: MirrorState, never: [String] = [],
        ocr: OcrModel = OcrModel(here: false, percent: 0, megabytes: 658), fetching: Bool = false
    ) -> Scenario {
        var scenario = tool("mirror-" + name, .mirror)
        let before = scenario.act
        scenario.act = { store, desk in
            desk.mirroring.pretend(state, never: never, ocr: ocr, fetching: fetching)
            await before?(store, desk)
        }
        return scenario
    }

    private static var reading: MirrorState {
        var state = MirrorState()
        state.on = true
        state.open = true
        state.title = "Common kingfisher"
        state.source = "en.wikipedia.org"
        return state
    }

    private static var waiting: MirrorState {
        var state = MirrorState()
        state.on = true
        return state
    }

    private static var unpermitted: MirrorState {
        var state = waiting
        state.mayRead = false
        state.mayPicture = false
        return state
    }

    private static func panel(_ name: String, _ app: PanelApp, reads more: [String: StandIn.Reply] = [:], routes extra: [String: StandIn.Reply] = [:], act: (@MainActor (Companion) async -> Void)? = nil) -> Scenario {
        Scenario(
            name: name,
            routes: with(["GET /api/state": withCobalt, "GET /api/send": ok(sendAnswer(readers: ["Clara"], waiting: []))], extra),
            reads: panelReads.merging(more) { _, new in new },
            act: { store, _ in
                await store.loadSend()
                await store.loadPanelApps()
                store.panel = app
                switch app {
                case .frame: await store.loadFrame()
                case .musicstand:
                    Listener.shared.pretend()
                    await store.loadScores()
                    await store.loadScoreModels()
                case .vault:
                    await store.loadVaults()
                    await store.loadNotes()
                case .flashcards: break
                case .birds: await store.loadBirds()
                case .stats: await store.loadStats()
                case .paperterm: await store.loadPaperterm()
                case .syncthing: await store.loadSync()
                default: break
                }
                await act?(store)
            }
        )
    }

    /// A page of a score as `kobo musicstand score` draws one: a title and
    /// systems of two staves with notes on them, in grey on white.
    private static func scorePage(_ number: Int, in folder: URL) -> String {
        let url = folder.appendingPathComponent(String(format: "page-%02d.png", number))
        let width = 1500, height = 2000
        guard let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: width, pixelsHigh: height, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0),
              let context = NSGraphicsContext(bitmapImageRep: bitmap) else { return url.path }
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = context
        NSColor.white.setFill()
        NSRect(x: 0, y: 0, width: width, height: height).fill()
        if number == 1 {
            let title = NSAttributedString(string: "Evening Song", attributes: [.font: NSFont.systemFont(ofSize: 64), .foregroundColor: NSColor.black])
            title.draw(at: NSPoint(x: (CGFloat(width) - title.size().width) / 2, y: 1830))
        }
        NSColor.black.setFill()
        var seed = UInt32(number * 7919)
        func next() -> Int {
            seed = seed &* 1_103_515_245 &+ 12345
            return Int((seed >> 16) % 9)
        }
        for system in 0..<4 {
            for staff in 0..<2 {
                let top = CGFloat(1700 - system * 420 - staff * 150)
                for line in 0..<5 {
                    NSRect(x: 90, y: top - CGFloat(line) * 22, width: 1320, height: 3).fill()
                }
                for bar in 0...4 {
                    NSRect(x: 90 + CGFloat(bar) * 330, y: top - 88, width: 4, height: 91).fill()
                }
                for beat in 0..<16 where staff == 0 || beat % 2 == 0 {
                    let x = 150 + CGFloat(beat) * 80 + (beat >= 4 ? 10 : 0)
                    let y = top - 100 + CGFloat(next()) * 11
                    NSBezierPath(ovalIn: NSRect(x: x, y: y, width: 26, height: 20)).fill()
                    NSRect(x: x + 23, y: y + 10, width: 3, height: 70).fill()
                }
            }
        }
        NSGraphicsContext.restoreGraphicsState()
        try? bitmap.representation(using: .png, properties: [:])?.write(to: url)
        return url.path
    }

    private static var listening: [Scenario] {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("cobalt-render-score-\(UUID().uuidString)", isDirectory: true)
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let clip = file("Recording.wav", bytes: 3_700_000)
        let drop = ok(["drop": "drop-1", "folder": folder.path])
        let pages = [scorePage(1, in: folder), scorePage(2, in: folder)]
        let made: [String: Any] = [
            "title": "Evening Song", "folder": folder.path, "pages": pages, "musicxml": folder.appendingPathComponent("Evening Song.musicxml").path,
            "midi": NSNull(), "bpm": 92, "beats_per_bar": 4, "key": "D major", "bars": 24, "notes": 181, "parts": ["piano", "bass", "voice"],
        ]
        let madeLine = json(["command": "musicstand score", "version": 1, "data": made])
        let making = ["POST /api/drop": drop, "POST /api/musicstand/score": ok(["job": 21])]
        let recorded: @MainActor (Companion) async -> Void = { _ in Listener.shared.pretend(seconds: 42, clip: clip) }
        let noModels = ok(["solo": false, "band": false, "folder": "/Users/owner/.local/share/kobo/musicstand-models"])
        return [
            panel("panel-musicstand-recording", .musicstand) { _ in
                Listener.shared.pretend(recording: true, level: 0.62, seconds: 14, source: Listener.canHearThisMac ? .mac : .microphone)
            },
            panel("panel-musicstand-recorded", .musicstand, act: recorded),
            panel("panel-musicstand-setup", .musicstand, reads: ["scoremodels": noModels], act: recorded),
            panel("panel-musicstand-installing", .musicstand, reads: ["scoremodels": noModels], routes: ["POST /api/helper": ok(["job": 22]), "GET /api/job": job(22, "Installing Music Stand's models", running: true, kind: "computer", volume: nil)]) { store in
                await recorded(store)
                await store.helper(.musicstand, "models")
            },
            panel("panel-musicstand-making", .musicstand, routes: with(making, ["GET /api/job": job(21, "Making the score", running: true, text: "Listening for the notes in Recording.wav…\n", kind: "computer", volume: nil)])) { store in
                await recorded(store)
                await store.makeScore(from: clip, title: "Evening Song", band: true, part: "all")
            },
            panel("panel-musicstand-made", .musicstand, routes: with(making, ["GET /api/job": job(21, "Making the score", running: false, ok: true, text: "Listening for the notes in Recording.wav…\nDrawing the pages…\n" + madeLine + "\n", kind: "computer", volume: nil)])) { store in
                await recorded(store)
                await store.makeScore(from: clip, title: "Evening Song", band: true, part: "all")
                await store.tick()
            },
            panel("panel-musicstand-unheard", .musicstand, routes: with(making, ["GET /api/job": job(21, "Making the score", running: false, ok: false, text: "Listening for the notes in Recording.wav…\nkobo: no notes were heard; try a louder or longer recording\n", kind: "computer", volume: nil)])) { store in
                await recorded(store)
                await store.makeScore(from: clip, title: "Evening Song", band: false, part: "all")
                await store.tick()
            },
        ]
    }

    private static var panels: [Scenario] {
        let unreachable = refuse(502, "unreachable", "Couldn’t reach Clara. Wake your Kobo and open Cobalt on the same Wi-Fi network as this Mac.")
        let syncRunning = ok(["format": "kobo-sync-status", "version": 1, "running": true, "home": "/x", "host_id": "H", "kobo_id": "K", "syncthing": "1.29.2", "folders": [
            ["id": "kobo-vault", "direction": "sendonly", "path": "/Users/owner/Documents/Notes", "state": "idle", "last_change": Int(noon.timeIntervalSince1970) - 600, "errors": 0],
            ["id": "kobo-out", "direction": "receiveonly", "path": "/Users/owner/Kobo", "state": "idle", "last_change": NSNull(), "errors": 0],
        ] as [[String: Any]]])
        let papertermUnpaired = ok(["paired": false, "reaches": false, "paired_hosts": [] as [String], "address": "192.168.1.40", "port": 9332, "listener": NSNull(), "launcher": "/x/kobo"])
        let papertermMoved = ok(["paired": true, "reaches": false, "paired_hosts": ["192.168.1.20"], "address": "192.168.1.40", "port": 9332, "listener": NSNull(), "launcher": "/x/kobo"])
        let papertermRunning = ok(["paired": true, "reaches": true, "paired_hosts": ["192.168.1.40"], "address": "192.168.1.40", "port": 9332, "listener": ["pid": 51116, "name": "kobo", "stream": true, "since": Int(noon.timeIntervalSince1970) - 1_700], "launcher": "/x/kobo"])
        let birdsFailing = ok(["running": true, "state": "failing", "source": "http://localhost:8080", "delivered_at": NSNull(), "failing_since": Int(noon.timeIntervalSince1970) - 300, "cause": "The station at http://localhost:8080 did not answer.", "log": "/x"])
        return [
            panel("panel-frame", .frame),
            panel("panel-frame-empty", .frame, reads: ["frame": ok(["photos": [] as [Any]])]),
            panel("panel-frame-unreachable", .frame, reads: ["frame": unreachable]),
            panel("panel-musicstand", .musicstand),
        ] + listening + [
            panel("panel-vault", .vault),
            panel("panel-flashcards", .flashcards),
            panel("panel-birds-off", .birds),
            panel("panel-birds-failing", .birds, reads: ["birds": birdsFailing]),
            panel("panel-paperterm-unpaired", .paperterm, reads: ["paperterm": papertermUnpaired]),
            panel("panel-paperterm-paired", .paperterm),
            panel("panel-paperterm-moved", .paperterm, reads: ["paperterm": papertermMoved]),
            panel("panel-paperterm-running", .paperterm, reads: ["paperterm": papertermRunning]),
            panel("panel-paperterm-in-the-way", .paperterm, reads: ["paperterm": papertermRunning]) { store in
                store.showTerminal = { _, _ in }
                await store.openPaperterm()
            },
            panel("panel-paperterm-pairing", .paperterm, reads: ["paperterm": papertermUnpaired], routes: ["POST /api/helper": ok(["job": 31]), "GET /api/job": .silence]) { store in
                store.showTerminal = { _, _ in }
                await store.openPaperterm()
            },
            panel("panel-paperterm-unreachable", .paperterm, reads: ["paperterm": papertermUnpaired], routes: ["POST /api/helper": ok(["job": 32]), "GET /api/job": job(32, "Pairing Paperterm", running: false, ok: false, text: "Minting the certificate for this computer at 192.168.1.40.\nkobo: \"Clara\" is not answering. Wake it (press power), check Wi-Fi in Cobalt Settings, and run this again.\n", kind: "send", volume: nil)]) { store in
                store.showTerminal = { _, _ in }
                await store.openPaperterm()
                await store.tick()
            },
            mirror("off", MirrorState()),
            mirror("reading", reading, never: ["com.apple.MobileSMS", "com.apple.mail"]),
            mirror("waiting", waiting),
            mirror("downloading", reading, ocr: OcrModel(here: false, percent: 43, megabytes: 658), fetching: true),
            mirror("ocr", reading, ocr: OcrModel(here: true, percent: 100, megabytes: 658)),
            mirror("permissions", unpermitted),
            tool("sidekick", .sidekick),
            tool("deck", .deck),
            tool("fieldbook", .fieldbook),
            tool("stash", .stash),
            tool("nonograms", .nonograms),
            tool("needles", .needles),
            tool("feeds", .feeds),
            tool("panels", .panels),
            tool("parser", .parser),
            tool("readlater", .readlater),
            tool("access", .access),
            tool("receive", .receive),
            panel("panel-stats", .stats, reads: ["stats": stats(kept: false)]),
            panel("panel-stats-kept", .stats, reads: ["stats": stats(kept: true)]),
            panel("panel-stats-none", .stats, reads: ["stats": refuse(500, "failed", "There are no reading stats on the reader yet. Open Books on it once, then try again. If that does not help, update Cobalt on the reader.")]),
            panel("panel-sync-unset", .syncthing),
            panel("panel-sync-running", .syncthing, reads: ["sync": syncRunning]),
            Scenario(
                name: "settings-updates",
                routes: ["GET /api/state": withCobalt, "GET /api/send": ok(sendAnswer(readers: ["Clara"], waiting: []))],
                reads: panelReads,
                act: { store, desk in
                    desk.settingsTab = .updates
                    await store.loadSend()
                    await store.loadUpdates()
                    await store.loadReleases()
                },
                surface: .readerSettings("Clara")
            ),
            Scenario(
                name: "settings-reader",
                routes: ["GET /api/state": withCobalt, "GET /api/send": ok(sendAnswer(readers: ["Clara"], waiting: []))],
                reads: panelReads,
                act: { store, _ in
                    await store.loadSend()
                    await store.loadPanelApps()
                    await store.loadSleep()
                    await store.loadUpdates()
                    await store.loadReleases()
                    await store.loadLastBackup()
                    await store.loadZones()
                    await store.loadZone()
                    for picture in store.panels.sleep.value?.wallpaper.pictures ?? [] {
                        await store.loadSleepPicture(picture.name)
                    }
                },
                surface: .readerSettings("Clara")
            ),
            // A saved Kobo that answered on Wi-Fi with nothing plugged in:
            // its dictionaries are asked of it and listed with its settings.
            wifiDictionaries("settings-reader-dictionaries", shelved([priberam, webster])),
            wifiDictionaries("settings-reader-dictionaries-none", shelved([])),
            wifiDictionaries("settings-reader-dictionary-installed", shelved([priberam, webster]), more: ["POST /api/dictionaries/file": ok(["upload": 4, "name": "websters-1913.zip", "bytes": 27_400_000]), "POST /api/dictionaries/install": ok(["job": 41]), "GET /api/job": job(41, "Installing a dictionary", running: false, ok: true, text: "Installed Webster's 1913.")]) { store in
                await store.addDictionary(file: file("websters-1913.zip", bytes: 27_400_000), on: store.dictionaryPin)
                await store.tick()
            },
            // The Kobo asked to check for a newer release: what it found,
            // and a Cobalt from before it could be asked.
            updateAsked("settings-reader-update-found", ok(["said": "Cobalt 0.3.39 is available. The reader downloads it once its screen has been untouched for a minute, and runs it the next time Cobalt starts.", "now": ["cobalt": true, "apps": true, "channel": "stable"], "kept": false])),
            updateAsked("settings-reader-update-too-old", refuse(500, "failed", "This version of Cobalt can only check for updates on your Kobo. Open Settings → Software update → Check for updates.")),
            Scenario(
                name: "settings-reader-unreachable",
                routes: ["GET /api/state": withCobalt, "GET /api/send": ok(sendAnswer(readers: ["Clara"], waiting: []))],
                reads: ["sleep": unreachable, "updates": unreachable, "timezone": unreachable, "zones": panelReads["zones"]!],
                act: { store, _ in
                    await store.loadSend()
                    await store.loadSleep()
                    await store.loadUpdates()
                    await store.loadZones()
                    await store.loadZone()
                },
                surface: .readerSettings("Clara")
            ),
        ]
    }

    /// The installation an update would replace, as the server reports it:
    /// selected and running, or selected by an update that has just
    /// finished under a window of the release before.
    private static func installed(_ version: String = "0.3.37", running: Bool = true) -> [String: Any] {
        ["channel": "stable", "installed": version, "app": "/Users/owner/.local/share/kobo/hosts/\(version)-stable-macos-arm64/Cobalt.app", "running": running]
    }

    /// What `kobo update` printed when it found a newer release.
    private static let updated = "\nUpdate kobo to 0.3.38 (stable)\n  Platform: macos-arm64\n  Host command: /Users/owner/.local/bin/kobo\n  Mac app: Cobalt.app, opened with 'kobo ui'\n  Source commit: 5927419b03898dc5fff8a03ba4c3a6bea0bbaee0\nUpdated kobo to 0.3.38 (stable) at /Users/owner/.local/bin/kobo.\n"

    /// What `kobo wait` printed for a reader that answered at once.
    private static let answered = "device 192.168.1.23 reachable after 0s and 1 probe(s)\n"

    private static let asleep = "waiting up to 20s for 192.168.1.23; probing every 5s\nkobo: device 192.168.1.23 did not answer within 20s; wake it and try again\n\nThe device did not answer. In order of how often each one is the cause:\n\n  1. The reader is asleep, so its Wi-Fi is off. Press the power button, wait\n     for the home screen, and try again. Nothing on a Kobo keeps Wi-Fi up\n     through sleep by default.\n  2. Wi-Fi is off while awake. On the reader: the top bar, then the Wi-Fi\n     icon, then join the network.\n"

    private static func errand(_ name: String, _ errand: Errand, state answer: StandIn.Reply, send: [String: Any]? = nil, job report: StandIn.Reply? = nil, after seconds: TimeInterval = 0) -> Scenario {
        var routes: [String: StandIn.Reply] = ["GET /api/state": answer, "GET /api/send": ok(send ?? sendAnswer(waiting: []))]
        if let report {
            routes["POST /api/update"] = ok(["job": 12])
            routes["POST /api/reader/check"] = ok(["job": 12])
            routes["GET /api/job"] = report
        }
        return Scenario(name: name, routes: routes, act: { store, _ in
            await store.loadSend()
            store.open(errand: errand)
            if report != nil { await store.startErrand() }
            drift = seconds
        })
    }

    private static func connecting(_ name: String, job report: StandIn.Reply? = nil, refusal: StandIn.Reply? = nil, send: [String: Any]? = nil, after seconds: TimeInterval = 0) -> Scenario {
        var routes = with(appsBase, ["GET /api/send": ok(send ?? sendAnswer(waiting: []))])
        if let report {
            routes["POST /api/apps/connect"] = ok(["job": 13])
            routes["GET /api/job"] = report
        }
        if let refusal { routes["POST /api/apps/connect"] = refusal }
        return Scenario(name: name, place: .apps, routes: routes, act: page("homepanel") { store in
            await store.loadSend()
            store.openConnect(app: "homepanel")
            if report != nil || refusal != nil {
                await store.connect(server: "https://homeassistant.example:8123", username: "", token: "a long-lived token")
            }
            drift = seconds
        }, surface: .connectSheet)
    }

    private static func shelved(_ dictionaries: [[String: Any]]) -> StandIn.Reply {
        ok([
            "dictionaries": dictionaries,
            "files": dictionaries.reduce(0) { $0 + ($1["files"] as? Int ?? 0) },
            "bytes": dictionaries.reduce(0) { $0 + ($1["bytes"] as? Int ?? 0) },
            "most_files": 32, "most_bytes": 67_108_864,
        ])
    }

    private static let webster: [String: Any] = ["name": "Webster’s 1913", "language": "en", "files": 4, "bytes": 27_400_000, "unloaded": 0]
    private static let priberam: [String: Any] = ["name": "Priberam", "language": "pt-BR", "files": 1, "bytes": 6_120_000, "unloaded": 0]
    private static let oversized: [String: Any] = ["name": "Wiktionary", "language": "en", "files": 9, "bytes": 61_000_000, "unloaded": 5]

    /// The settings of a saved Kobo found on Wi-Fi, with what it said of
    /// its dictionaries.
    private static func wifiDictionaries(_ name: String, _ held: StandIn.Reply, more: [String: StandIn.Reply] = [:], act: (@MainActor (Companion) async -> Void)? = nil) -> Scenario {
        let saved: [[String: Any]] = [["name": "Clara", "volume": NSNull()]]
        return Scenario(
            name: name,
            routes: with([
                "GET /api/state": state(saved: saved),
                "POST /api/readers/find": ok(["found": [onWifi("Clara", at: "192.168.1.23")], "saved": saved]),
                "GET /api/send": ok(sendAnswer(readers: ["Clara"], waiting: [])),
                "GET /api/reader/wifi": ok(["on": true, "supported": true, "pending_restart": false]),
                "GET /api/dictionaries": held,
            ], more),
            reads: panelReads,
            act: { store, desk in
                desk.settingsTab = .general
                await store.lookForSavedReaders()
                await store.loadSend()
                store.sendTo(reader: "Clara")
                store.settlePanels()
                await store.readWifi(of: "Clara")
                await store.loadSleep()
                await store.loadUpdates()
                await store.loadReleases()
                await store.loadZones()
                await store.loadZone()
                await store.loadDictionaries()
                await act?(store)
            },
            surface: .readerSettings("Clara")
        )
    }

    /// A saved Kobo's settings after Update Now, with what came back.
    private static func updateAsked(_ name: String, _ answer: StandIn.Reply) -> Scenario {
        Scenario(
            name: name,
            routes: ["GET /api/state": withCobalt, "GET /api/send": ok(sendAnswer(readers: ["Clara"], waiting: [])), "POST /api/reader/change": answer],
            reads: panelReads,
            act: { store, desk in
                desk.settingsTab = .updates
                await store.loadSend()
                await store.loadSleep()
                await store.loadUpdates()
                await store.loadReleases()
                await store.loadZones()
                await store.loadZone()
                await store.askForUpdate()
            },
            surface: .readerSettings("Clara")
        )
    }

    private static func dictionaries(_ name: String, _ held: StandIn.Reply, more: [String: StandIn.Reply] = [:], act: (@MainActor (Companion) async -> Void)? = nil) -> Scenario {
        Scenario(
            name: name,
            routes: with(["GET /api/state": state([reader(standing: "current", cobalt: "0.3.37", savedAs: "kobo")], saved: [["name": "kobo", "volume": clara]]), "GET /api/dictionaries": held], more),
            act: { store, _ in
                await store.loadDictionaries()
                await act?(store)
            }
        )
    }

    private static var errands: [Scenario] {
        let current = state([reader(standing: "current", cobalt: "0.3.37")], update: installed())
        let superseded = state([reader(standing: "current", cobalt: "0.3.37")], update: installed("0.3.38", running: false))
        return [
            errand("update-ask", .update, state: current),
            errand("update-running", .update, state: current, job: job(12, "Updating Cobalt on this computer", running: true, text: "\nUpdate kobo to 0.3.38 (stable)\n  Platform: macos-arm64\n", kind: "computer", volume: nil), after: 14),
            errand("update-current", .update, state: current, job: job(12, "Updating Cobalt on this computer", running: false, ok: true, text: "kobo 0.3.37 is already current on the stable channel.\n", kind: "computer", volume: nil)),
            errand("update-installed", .update, state: superseded, job: job(12, "Updating Cobalt on this computer", running: false, ok: true, text: updated, kind: "computer", volume: nil)),
            errand("update-failed", .update, state: current, job: job(12, "Updating Cobalt on this computer", running: false, ok: false, text: "curl: (6) Could not resolve host: github.com\nkobo installer: cannot download the release manifest\nkobo: host update exited with exit status: 1\n", kind: "computer", volume: nil, reason: "The update could not be downloaded. Check this computer's internet connection and try again.")),
            errand("update-refused", .update, state: current, job: nil).refusing("POST /api/update", refuse(409, "busy", "Updating Cobalt on this computer has not finished yet. Wait for it, then try again.")),
            Scenario(name: "update-installed-elsewhere", place: .apps, routes: with(appsBase, ["GET /api/state": state([reader(standing: "current", cobalt: "0.3.37", free: 310_000_000)], update: installed("0.3.38", running: false))]), act: loaded()),
            Scenario(name: "reader-ahead-can-update", routes: ["GET /api/state": state([reader(standing: "ahead", cobalt: "0.4.0")], update: installed())]),
            errand("check-ask", .check, state: withCobalt),
            errand("check-ask-two-saved", .check, state: withCobalt, send: sendAnswer(readers: ["kobo", "study"], waiting: [])),
            errand("check-none-saved", .check, state: withCobalt, send: sendAnswer(readers: [], waiting: [], reached: nil)),
            errand("check-running", .check, state: withCobalt, job: job(12, "Checking the reader", running: true, kind: "send", volume: nil), after: 6),
            errand("check-answered", .check, state: withCobalt, job: job(12, "Checking the reader", running: false, ok: true, text: answered, kind: "send", volume: nil)),
            errand("check-asleep", .check, state: withCobalt, job: job(12, "Checking the reader", running: false, ok: false, text: asleep, kind: "send", volume: nil, reason: "Couldn’t reach your Kobo. Wake it and check that both devices are on the same Wi-Fi network.")),
            dictionaries("dictionaries-two", shelved([priberam, webster])),
            dictionaries("dictionaries-none", shelved([])),
            dictionaries("dictionaries-past-the-limits", shelved([priberam, webster, oversized])),
            // A kobo command from before dictionaries could be listed: the
            // place is as it was, with no section and no complaint.
            dictionaries("dictionaries-older-command", refuse(404, "not_found", "Not Found")),
            dictionaries("dictionaries-unreadable", refuse(500, "failed", "The reader’s dictionaries could not be read.")),
            dictionaries("dictionaries-installing", shelved([priberam]), more: ["POST /api/dictionaries/file": ok(["upload": 4, "name": "websters-1913.zip", "bytes": 27_400_000]), "POST /api/dictionaries/install": ok(["job": 15]), "GET /api/job": job(15, "Installing a dictionary", running: true)], act: { store in
                await store.addDictionary(file: file("websters-1913.zip", bytes: 27_400_000), on: store.dictionaryPin)
            }),
            dictionaries("dictionaries-installed", shelved([priberam, webster]), more: ["POST /api/dictionaries/file": ok(["upload": 4, "name": "websters-1913.zip", "bytes": 27_400_000]), "POST /api/dictionaries/install": ok(["job": 15]), "GET /api/job": job(15, "Installing a dictionary", running: false, ok: true, text: "Installed Webster’s 1913 on the reader mounted at /Volumes/KOBOeReader: 109562 entries in 4 files, 27.4 MB.\n")], act: { store in
                await store.addDictionary(file: file("websters-1913.zip", bytes: 27_400_000), on: store.dictionaryPin)
            }),
            dictionaries("dictionaries-no-room", shelved([priberam, oversized]), more: ["POST /api/dictionaries/file": ok(["upload": 4, "name": "websters-1913.zip", "bytes": 27_400_000]), "POST /api/dictionaries/install": ok(["job": 15]), "GET /api/job": job(15, "Installing a dictionary", running: false, ok: false, text: "kobo: Webster’s 1913 is 27.4 MB in 4 files, and the reader mounted at /Volumes/KOBOeReader already holds 67.1 MB in 10 files. The reader loads at most 32 dictionary files and 64.0 MB in all, so it would not load all of both. Remove one first: kobo dict list, then kobo dict remove NAME.\n", reason: "The reader would not load all of it beside the dictionaries it already has. Remove one here, then add it again.")], act: { store in
                await store.addDictionary(file: file("websters-1913.zip", bytes: 27_400_000), on: store.dictionaryPin)
            }),
            dictionaries("dictionaries-not-a-dictionary", shelved([priberam]), more: ["POST /api/dictionaries/file": refuse(422, "unsupported_file", "A StarDict dictionary is several files that belong together. Put its .ifo, .idx and .dict files in one .zip and choose the zip.")], act: { store in
                await store.addDictionary(file: file("websters-1913.ifo", bytes: 420), on: store.dictionaryPin)
            }),
            Scenario(name: "ask-remove-dictionary", routes: ["GET /api/state": withCobalt], question: { _ in Questions.removal(ofDictionary: "Webster’s 1913") }),
            connecting("connect-form"),
            connecting("connect-form-two-saved", send: sendAnswer(readers: ["kobo", "study"], waiting: [])),
            connecting("connect-none-saved", send: sendAnswer(readers: [], waiting: [], reached: nil)),
            connecting("connect-running", job: job(13, "Connecting Home Panel", running: true, kind: "send", volume: nil), after: 4),
            connecting("connect-refused-token", job: job(13, "Connecting Home Panel", running: false, ok: false, text: "kobo: Home Assistant at https://homeassistant.example:8123 did not accept the token. It may be mistyped, expired or revoked. Create a long-lived access token on your Home Assistant profile page. Nothing was installed.\n", kind: "send", volume: nil)),
            connecting("connect-bad-address", refusal: refuse(400, "bad_request", "homeassistant.example?x is not an address Cobalt can use. Use an HTTPS address such as https://homeassistant.example:8123, without a username, password, query or fragment.")),
            connecting("connect-done", job: job(13, "Connecting Home Panel", running: false, ok: true, text: "Connected Home Panel to Home Assistant at https://homeassistant.example:8123 on 192.168.1.23. Open Home Panel on the reader, or tap Check again if it is already open.\n", kind: "send", volume: nil)),
        ]
    }

    private static let linked: [[String: Any]] = [["name": "kobo", "volume": clara], ["name": "study", "volume": NSNull()]]
    private static let twoSaved: [[String: Any]] = [["name": "kobo", "volume": NSNull()], ["name": "study", "volume": NSNull()]]

    /// One saved reader as a look on Wi-Fi reports it: where it answered and
    /// what its battery said, or that it did not answer.
    private static func onWifi(_ name: String, at address: String? = nil, battery: [String: Any]? = nil) -> [String: Any] {
        ["name": name, "address": address ?? NSNull(), "moved_from": NSNull(), "battery": battery ?? NSNull()]
    }

    /// Nothing plugged in, and of the two saved readers "kobo" answers on
    /// Wi-Fi with this battery and "study" does not answer. The reader found
    /// is asked whether it keeps Wi-Fi on, and says it does when `keptOn`.
    private static func wifi(_ name: String, battery: [String: Any]?, keptOn: Bool = false) -> Scenario {
        Scenario(
            name: name,
            routes: [
                "GET /api/state": state(saved: twoSaved),
                "POST /api/readers/find": ok(["found": [onWifi("kobo", at: "192.168.1.23", battery: battery), onWifi("study")], "saved": twoSaved]),
                "GET /api/reader/wifi": ok(["on": keptOn, "supported": true, "pending_restart": false]),
            ],
            act: { store, _ in await store.lookForSavedReaders() }
        )
    }

    private static func savedClara(_ name: String, online: Bool?, route: ReaderRoute = .wifi) -> Scenario {
        let saved: [[String: Any]] = [["name": "Clara BW", "volume": NSNull()]]
        var found = onWifi("Clara BW", at: online == true ? "192.168.1.23" : nil,
                           battery: online == true ? ["percent": 82, "charging": route == .cable] : nil)
        if online == true {
            found["via"] = route.rawValue
            if route == .cable { found["address"] = "cable" }
            if route == .tailscale { found["address"] = "100.88.1.4" }
        }
        return Scenario(name: name, routes: [
            "GET /api/state": state(saved: saved),
            "POST /api/readers/find": online == nil ? .silence : ok(["found": [found], "saved": saved]),
            "GET /api/send": ok(sendAnswer(readers: ["Clara BW"], waiting: online == true ? [] : threeWaiting))
        ], reads: panelReads)
    }

    private static var firstRun: [Scenario] {
        [
            Scenario(name: "path-tap-connect-stuck", routes: ["GET /api/state": state(attached: 1, saved: [])], act: { _, _ in drift = 25 }),
            path("path-writing", "writing", running: true, readers: [reader()], text: found, after: 48),
            path("path-eject", "eject", running: false, readers: [reader(standing: "current", cobalt: "0.3.37")]),
            path("path-eject-by-hand", "eject", running: false, readers: [reader(standing: "current", cobalt: "0.3.37")], ejects: false),
            path("path-finding", "finding", running: true, waited: 40),
            path("path-finding-long", "finding", running: true, waited: 215),
            path("path-securing", "securing", running: true, waited: 96),
            path("path-ready", "ready", running: false, savedAs: "kobo", secured: true),
            path("path-ready-with-notes", "ready", running: false, savedAs: "kobo", secured: false, notes: ["The welcome note could not be added to the library."]),
            path("path-not-found", "not_found", running: false, ok: false, waited: 300),
            path("path-several", "several", running: false, ok: false),
            path("path-no-network", "no_network", running: false, ok: false),
            Scenario(name: "path-awaiting", routes: ["GET /api/state": state(saved: [], awaiting: true)]),
            Scenario(name: "path-look-again-refused", routes: ["GET /api/state": state(saved: [], awaiting: true), "POST /api/reader/find": refuse(409, "busy", "Installing apps is still running. Wait for it to finish, then look again.")], act: { store, _ in await store.lookAgain() }),
            Scenario(name: "path-link", routes: ["GET /api/state": state([reader(standing: "current", cobalt: "0.3.37")], saved: [])]),
            Scenario(name: "path-link-plan", routes: ["GET /api/state": state([reader(standing: "current", cobalt: "0.3.37")], saved: []), "GET /api/plan": installPlan], act: { store, _ in await store.openPlan(undo: false) }),
            savedClara("reader-clara-online", online: true),
            savedClara("reader-clara-usb", online: true, route: .cable),
            savedClara("reader-clara-tailscale", online: true, route: .tailscale),
            savedClara("reader-clara-offline", online: false),
            savedClara("reader-clara-scanning", online: nil),
            Scenario(name: "reader-none-with-saved", routes: ["GET /api/state": state(saved: twoSaved), "POST /api/readers/find": ok(["found": [onWifi("kobo"), onWifi("study")], "saved": twoSaved])], act: { store, _ in await store.lookForSavedReaders() }),
            // A saved reader found on Wi-Fi, with what its battery said.
            wifi("reader-wifi-battery", battery: ["percent": 64, "charging": false]),
            wifi("reader-wifi-charging", battery: ["percent": 81, "charging": true]),
            wifi("reader-wifi-battery-low", battery: ["percent": 7, "charging": false]),
            wifi("reader-wifi-no-battery", battery: nil),
            Scenario(name: "reader-current-with-saved", routes: ["GET /api/state": state([reader(standing: "current", cobalt: "0.3.37", savedAs: "kobo")], saved: linked), "GET /api/reader/wifi": ok(["on": false, "supported": true, "pending_restart": NSNull()])]),
            // Turned on, and the Kobo reader has not started since. The page
            // reads the setting again as it appears, so the reading is what
            // the reader says after the change.
            wifi("reader-none-saved-on-wifi", battery: ["percent": 64, "charging": false], keptOn: true),
            Scenario(name: "reader-wifi-kept-on", routes: ["GET /api/state": state([reader(standing: "current", cobalt: "0.3.37", savedAs: "kobo")], saved: linked), "GET /api/reader/wifi": ok(["on": true, "supported": true, "pending_restart": true])]),
            Scenario(name: "reader-wifi-unanswered", routes: ["GET /api/state": state([reader(standing: "current", cobalt: "0.3.37", savedAs: "kobo")], saved: linked), "GET /api/reader/wifi": refuse(502, "unreachable", "Couldn’t reach your Kobo. Wake it and check that both devices are on the same Wi-Fi network.")]),
            Scenario(name: "reader-rename-refused", routes: ["GET /api/state": state([reader(standing: "current", cobalt: "0.3.37", savedAs: "kobo")], saved: linked), "POST /api/readers/rename": refuse(409, "refused", "Another reader is already saved as “study”.")], act: { store, _ in await store.rename(saved: "kobo", to: "study") }),
            Scenario(name: "path-add-another", routes: ["GET /api/state": state([reader(standing: "current", cobalt: "0.3.37", savedAs: "kobo")], saved: linked)], act: { store, desk in desk.startAdding(store) }),
            Scenario(name: "reader-rename-too-long", routes: ["GET /api/state": state([reader(standing: "current", cobalt: "0.3.37", savedAs: "kobo")], saved: linked)], act: { store, _ in await store.rename(saved: "kobo", to: String(repeating: "the reader in the study ", count: 3)) }),
            Scenario(name: "ask-rename", routes: ["GET /api/state": withCobalt], question: { _ in Questions.renaming("kobo").0 }),
            Scenario(name: "ask-forget", routes: ["GET /api/state": withCobalt], question: { _ in Questions.forgetting("kobo") }),
        ]
    }

    private static var reader: [Scenario] {
        [
            Scenario(name: "reader-looking", routes: ["GET /api/state": .silence]),
            Scenario(name: "reader-none", routes: ["GET /api/state": state()]),
            Scenario(name: "reader-not-connected", routes: ["GET /api/state": state(attached: 1)]),
            Scenario(name: "reader-blocked", routes: ["GET /api/state": state(attached: 1, blocked: [clara])]),
            Scenario(name: "reader-blocked-from-terminal", routes: ["GET /api/state": state(attached: 1, blocked: [clara])], origin: .terminal),
            Scenario(name: "reader-two", routes: ["GET /api/state": state([reader(standing: "current", cobalt: "0.3.37"), reader(volume: libra, model: "Kobo Libra 2", firmware: "4.38.23171")])]),
            Scenario(name: "reader-chosen-of-two", routes: ["GET /api/state": state([reader(standing: "current", cobalt: "0.3.37"), reader(volume: libra, model: "Kobo Libra 2", firmware: "4.38.23171")])], act: { store, _ in store.choose(volume: libra) }),
            Scenario(name: "reader-refused", routes: ["GET /api/state": state([reader(model: "Kobo Clara Colour", firmware: "5.2.190625", refusal: "firmware 5.2.190625 cannot start Cobalt: NickelMenu is the only way in from the reader's own menus and it does not hook the 5.x firmware, so an installation here could never be launched")])]),
            Scenario(name: "reader-untested", routes: ["GET /api/state": state([reader(model: "Kobo Elipsa 2E", untested: "untested model. The display or touch controls may not work as expected. To calibrate touch, tap each dot as it appears. Your Kobo asks for confirmation before opening Cobalt for the first time. Restart your Kobo to return to the Kobo menu.")])]),
            Scenario(name: "reader-fresh", routes: ["GET /api/state": state([reader()])]),
            Scenario(name: "reader-behind", routes: ["GET /api/state": state([reader(standing: "behind", cobalt: "0.3.30")])]),
            Scenario(name: "reader-current", routes: ["GET /api/state": withCobalt]),
            Scenario(name: "reader-ahead", routes: ["GET /api/state": state([reader(standing: "ahead", cobalt: "0.4.0")])]),
            Scenario(name: "reader-no-release", routes: ["GET /api/state": state([reader()], release: nil)]),
            Scenario(name: "reader-no-release-with-cobalt", routes: ["GET /api/state": state([reader(standing: "unknown", cobalt: "0.3.30")], release: nil)]),
            Scenario(name: "reader-damaged", routes: ["GET /api/state": state([reader(standing: "unknown", problem: "The Cobalt on this reader does not say which release it is. Installing it again puts that right, and apps and their data are kept.")])]),
            Scenario(name: "reader-read-only", routes: ["GET /api/state": state([reader(standing: "behind", cobalt: "0.3.30", writable: false)])]),
            Scenario(name: "reader-second-not-connected", routes: ["GET /api/state": state([reader(standing: "current", cobalt: "0.3.37")], attached: 2)]),
            Scenario(name: "reader-ejected", routes: ["GET /api/state": withCobalt], actOnStage: { store, stage in
                stage.say(StandIn.routes(["GET /api/state": state(), "POST /api/reader/eject": ok(["ejected": true])]))
                await store.eject(volume: clara)
            }),
            Scenario(name: "reader-eject-failed", routes: ["GET /api/state": withCobalt, "POST /api/reader/eject": refuse(500, "failed", "Preview is using your Kobo. Close any Kobo files in Preview, then eject again.")], act: { store, _ in await store.eject(volume: clara) }),
            Scenario(name: "reader-plan-untested", routes: ["GET /api/state": state([reader(model: "Kobo Elipsa 2E", untested: "untested model. The display or touch controls may not work as expected. To calibrate touch, tap each dot as it appears. Your Kobo asks for confirmation before opening Cobalt for the first time. Restart your Kobo to return to the Kobo menu.")]), "GET /api/plan": installPlan], act: { store, _ in await store.prepareFirstInstall() }),
            Scenario(name: "reader-plan-install", routes: ["GET /api/state": state([reader()]), "GET /api/plan": installPlan], act: { store, _ in await store.openPlan(undo: false) }),
            Scenario(name: "reader-plan-remove", routes: ["GET /api/state": withCobalt, "GET /api/plan": removePlan], act: { store, _ in await store.openPlan(undo: true) }),
            Scenario(name: "reader-plan-busy", routes: ["GET /api/state": state([reader()]), "GET /api/plan": installPlan, "POST /api/reader/install": refuse(409, "busy", "Installing apps is still running on this reader. Wait for it to finish, then try again.")], act: { store, _ in
                await store.openPlan(undo: false)
                await store.agreeToPlan()
            }),
            Scenario(name: "reader-plan-refused", routes: ["GET /api/state": state([reader()]), "GET /api/plan": refuse(409, "refused", "Couldn’t verify the Cobalt installer. Download a fresh copy and try again. (The manifest signature doesn’t match.)")], act: { store, _ in await store.openPlan(undo: false) }),
        ]
    }

    private static func installing(_ name: String, text: String, after seconds: TimeInterval = 0, ok succeeded: Bool? = nil, title: String = "Installing Cobalt", plan: StandIn.Reply = installPlan, undo: Bool = false, reason: String? = nil) -> Scenario {
        Scenario(
            name: name,
            routes: [
                "GET /api/state": state([reader()]),
                "GET /api/plan": plan,
                "POST /api/reader/install": ok(["job": 3]),
                "POST /api/reader/remove": ok(["job": 3]),
                "GET /api/job": job(3, title, running: succeeded == nil, ok: succeeded, text: text, reason: reason),
            ],
            act: { store, _ in
                await store.openPlan(undo: undo)
                await store.agreeToPlan()
                drift = seconds
            }
        )
    }

    private static var work: [Scenario] {
        [
            installing("reader-installing", text: found, after: 48),
            installing("reader-installing-steps", text: waitingForWifi, after: 95),
            installing("reader-installed", text: installed, ok: true),
            installing("reader-removed", text: removed, ok: true, title: "Removing Cobalt", plan: removePlan, undo: true),
            installing("reader-failed", text: truncated, ok: false, reason: "The copy of Cobalt kept on this computer is damaged, so nothing was put on the reader."),
            Scenario(
                name: "reader-installing-quiet",
                routes: ["GET /api/state": state([reader()], jobs: [running(3, "Installing Cobalt")]), "GET /api/job": job(3, "Installing Cobalt", running: true, text: found)],
                act: { store, _ in
                    // The job has printed nothing since the window found it.
                    await store.tick()
                    drift = 195
                }
            ),
            Scenario(
                name: "reader-pulled",
                routes: ["GET /api/state": state([], jobs: [running(3, "Installing Cobalt")]), "GET /api/job": job(3, "Installing Cobalt", running: true, text: found)],
                act: { store, _ in
                    await store.tick()
                    drift = 62
                }
            ),
            Scenario(
                name: "reader-failed-gone",
                routes: [
                    "GET /api/state": state([], jobs: [running(3, "Updating Cobalt")]),
                    "GET /api/job": job(3, "Updating Cobalt", running: false, ok: false, text: found + "kobo: could not write /Volumes/KOBOeReader/.adds/cobalt.staging/bin/kobod: No such file or directory (os error 2)\n", reason: "Your Kobo disconnected."),
                ],
                act: { store, _ in await store.tick() }
            ),
        ]
    }

    private static func loaded(_ more: (@MainActor (Companion) async -> Void)? = nil) -> @MainActor (Companion, Desk) async -> Void {
        { store, _ in
            await store.loadStore()
            await store.loadApps()
            // The pictures the grid opens on, fetched before it is drawn so
            // the image is of the place as it settles and not mid-arrival.
            for app in store.store.store?.apps.values.sorted(by: { $0.id < $1.id }) ?? [] {
                if let first = app.shots.first { await store.loadShot(first.name) }
            }
            await more?(store)
        }
    }

    /// The store with one of the toolbar's three choices made.
    private static func scoped(_ scope: StoreScope) -> @MainActor (Companion, Desk) async -> Void {
        { store, desk in
            await loaded()(store, desk)
            desk.scope = scope
        }
    }

    private static func page(_ id: String, _ more: (@MainActor (Companion) async -> Void)? = nil) -> @MainActor (Companion, Desk) async -> Void {
        loaded { store in
            for shot in store.store.store?.apps[id]?.shots ?? [] { await store.loadShot(shot.name) }
            store.open(app: id)
            await more?(store)
        }
    }

    private static var apps: [Scenario] {
        [
            Scenario(name: "store-browse", place: .apps, routes: appsBase, act: loaded()),
            Scenario(name: "store-no-reader", place: .apps, routes: ["GET /api/state": state(), "GET /api/store": storeAnswer], act: loaded()),
            Scenario(name: "store-no-cobalt", place: .apps, routes: ["GET /api/state": state([reader()]), "GET /api/store": storeAnswer], act: loaded()),
            Scenario(name: "store-two-readers", place: .apps, routes: ["GET /api/state": state([reader(standing: "current", cobalt: "0.3.37"), reader(volume: libra, model: "Kobo Libra 2")]), "GET /api/store": storeAnswer], act: loaded()),
            Scenario(name: "store-reading", place: .apps, routes: with(appsBase, ["GET /api/apps": .silence]), act: { store, _ in
                await store.loadStore()
                await midway { await store.loadApps() }
            }),
            Scenario(name: "store-fetching", place: .apps, routes: with(appsBase, ["POST /api/apps/catalog": .silence]), act: { store, _ in
                await store.loadStore()
                await midway { await store.loadApps() }
            }),
            Scenario(name: "store-offline", place: .apps, routes: with(appsBase, ["POST /api/apps/catalog": refuse(502, "unreachable", "Couldn’t load the app catalog. Check your internet connection and try again.")]), shots: .none, act: loaded()),
            Scenario(name: "store-picture-fails", place: .apps, routes: appsBase, shots: .failing(["crossword.png", "habits.png"]), act: loaded()),
            Scenario(name: "store-catalog-integrity", place: .apps, routes: with(appsBase, ["POST /api/apps/catalog": refuse(502, "integrity", "Cobalt couldn’t verify the catalog signature. Check for updates before trying again.")]), act: loaded()),
            Scenario(name: "store-reader-unreadable", place: .apps, routes: with(appsBase, ["GET /api/apps": refuse(500, "failed", "The apps on the reader could not be read: .adds/cobalt/apps is not a folder.")]), act: loaded()),
            Scenario(name: "store-without-store", place: .apps, routes: with(appsBase, ["GET /api/store": refuse(404, "not_found", "There is nothing at that address.")]), act: loaded()),
            Scenario(name: "store-on-reader", place: .apps, routes: appsBase, act: scoped(.onReader)),
            Scenario(name: "store-updates", place: .apps, routes: appsBase, act: scoped(.updates)),
            Scenario(name: "store-updates-none", place: .apps, routes: with(appsBase, ["POST /api/apps/catalog": onReader]), act: scoped(.updates)),
            Scenario(name: "store-on-reader-none", place: .apps, routes: with(appsBase, ["GET /api/apps": ok(["apps": [] as [Any]]), "POST /api/apps/catalog": ok(["apps": [entry("crossword", "Crossword", summaries["crossword"]!, "2.1.0", bytes: 2_310_000)]])]), act: scoped(.onReader)),
            Scenario(name: "store-on-reader-no-reader", place: .apps, routes: ["GET /api/state": state(), "GET /api/store": storeAnswer], act: scoped(.onReader)),
            Scenario(name: "store-search", place: .apps, routes: appsBase, act: loaded { store in store.search("puzzle") }),
            Scenario(name: "store-no-match", place: .apps, routes: appsBase, act: loaded { store in store.search("spreadsheet") }),
            Scenario(name: "store-installing", place: .apps, routes: with(appsBase, ["POST /api/apps/install": ok(["job": 5]), "GET /api/job": job(5, "Installing apps", running: true, text: "Backgammon 1.0.1: installed\nFeeds 1.4.0: fetching\n")]), act: loaded { store in await store.installApps(["backgammon", "rss"]) }),
            Scenario(name: "store-installed", place: .apps, routes: with(appsBase, ["POST /api/apps/install": ok(["job": 5]), "GET /api/job": job(5, "Installing an app", running: false, ok: true, text: "Crossword 2.1.0: installed\n")]), act: loaded { store in await store.installApps(["crossword"]) }),
            Scenario(name: "store-install-incomplete", place: .apps, routes: with(appsBase, ["POST /api/apps/install": ok(["job": 5]), "GET /api/job": job(5, "Installing apps", running: false, ok: false, text: "Backgammon 1.0.1: installed\nkobo: Feeds 1.4.0 was not installed: its package does not match the digest in the catalog. Nothing of it was kept.\n")]), act: loaded { store in await store.installApps(["backgammon", "rss"]) }),
            Scenario(name: "store-no-room", place: .apps, routes: with(appsBase, ["POST /api/apps/install": refuse(409, "no_room", "Syncthing needs 9.8 MB and the reader has 1.1 MB free. Remove something from the reader and try again.")]), act: loaded { store in await store.installApps(["syncthing"]) }),
            Scenario(name: "store-read-only", place: .apps, routes: with(appsBase, ["GET /api/state": state([reader(standing: "current", cobalt: "0.3.37", writable: false)])]), act: loaded()),
            Scenario(name: "store-removed", place: .apps, routes: with(appsBase, ["POST /api/apps/remove": ok(["apps": [] as [Any], "removed": ["id": "vault", "title": "Vault"]])]), act: loaded { store in if let pin = store.appsPin { await store.removeApp(id: "vault", title: "Vault", on: pin) } }),
            Scenario(name: "store-app-update", place: .apps, routes: appsBase, act: page("backgammon")),
            Scenario(name: "store-app-long", place: .apps, routes: appsBase, act: page("crossword")),
            Scenario(name: "store-app-many-pictures", place: .apps, routes: appsBase, act: page("lichess")),
            Scenario(name: "store-app-one-picture", place: .apps, routes: appsBase, act: page("morse")),
            Scenario(name: "store-app-setup", place: .apps, routes: appsBase, act: page("homepanel")),
            Scenario(name: "store-app-no-shots", place: .apps, routes: appsBase, act: page("atlas")),
            Scenario(name: "store-app-needs-newer", place: .apps, routes: appsBase, act: page("tide-table")),
            Scenario(name: "store-app-update-needs-newer", place: .apps, routes: appsBase, act: page("panels")),
            Scenario(name: "store-app-no-reader", place: .apps, routes: ["GET /api/state": state(), "GET /api/store": storeAnswer], act: page("backgammon")),
            Scenario(name: "store-app-picture-fails", place: .apps, routes: appsBase, shots: .failing(["crossword/crossword-play.png"]), act: page("crossword")),
            Scenario(name: "store-app-installing", place: .apps, routes: with(appsBase, ["POST /api/apps/install": ok(["job": 5]), "GET /api/job": job(5, "Installing an app", running: true, text: "Crossword 2.1.0: fetching\n")]), act: page("crossword") { store in await store.installApps(["crossword"]) }),
            Scenario(name: "apps-remove-ask", place: .apps, routes: appsBase, act: loaded(), question: { _ in Questions.removal(of: "Vault") }),
        ]
    }

    private static var send: [Scenario] {
        [
            Scenario(name: "send-empty", place: .send, routes: ["GET /api/state": withCobalt, "GET /api/send": ok(sendAnswer(readers: [], waiting: [], reached: nil))], act: { store, _ in await store.loadSend() }),
            Scenario(name: "send-ready", place: .send, routes: sendBase, act: { store, _ in await store.loadSend() }),
            Scenario(name: "send-dropping", place: .send, routes: sendBase, act: { store, desk in
                await store.loadSend()
                desk.dropping = true
            }),
            Scenario(name: "send-nothing-waiting", place: .send, routes: sendIdle, act: { store, _ in await store.loadSend() }),
            // The browsers are set up in Settings. The place sending is
            // done from says where each one stands, or that there is none.
            Scenario(name: "send-browsers", place: .send, routes: with(sendBase, ["GET /api/browsers": ok(["browsers": [browser("chrome", "Chrome", setUp: true, step: chromeStep), browser("firefox", "Firefox", setUp: false), browser("safari", "Safari", setUp: true, step: safariStep)]])]), act: { store, _ in
                await store.loadSend()
                await store.loadBrowsers()
            }),
            Scenario(name: "send-browsers-none", place: .send, routes: with(sendIdle, ["GET /api/browsers": ok(["browsers": [] as [Any]])]), act: { store, _ in
                await store.loadSend()
                await store.loadBrowsers()
            }),
            Scenario(name: "send-history", place: .send, routes: ["GET /api/state": withCobalt, "GET /api/send": ok(sendHistory)], act: { store, _ in await store.loadSend() }),
            Scenario(name: "send-background-on", place: .send, routes: with(sendBase, ["GET /api/send": ok(sendAnswer(waiting: threeWaiting, background: true))]), act: { store, _ in await store.loadSend() }),
            Scenario(name: "send-removed", place: .send, routes: with(sendBase, ["POST /api/send/forget": ok(sendAnswer(waiting: Array(threeWaiting.dropLast())))]), act: { store, _ in
                await store.loadSend()
                if let last = store.send.info?.waiting.last { await store.forget(waiting: last) }
            }),
            Scenario(name: "send-remove-busy", place: .send, routes: with(sendBase, ["POST /api/send/forget": refuse(409, "busy", "A delivery to your Kobo is under way. Remove it when that has finished.")]), act: { store, _ in
                await store.loadSend()
                if let last = store.send.info?.waiting.last { await store.forget(waiting: last) }
            }),
            // A kobo command from before books could wait: nothing says how
            // to remove a thing or send in the background, so neither is
            // offered.
            Scenario(name: "send-older-command", place: .send, routes: with(sendBase, ["GET /api/send": ok(["readers": [["name": "kobo", "paired": true] as [String: Any]], "waiting": [["title": "The Tides of the Severn Estuary", "site": "example.org"], ["title": "How a Lighthouse Lens Is Ground", "site": "journal.example.net"]] as [[String: Any]]])]), act: { store, _ in await store.loadSend() }),
            Scenario(name: "send-two-readers", place: .send, routes: with(sendBase, ["GET /api/send": ok(sendAnswer(readers: ["kobo", "libra"], waiting: [
                waiting("a1", "The Tides of the Severn Estuary", site: "example.org", ago: 3 * 3600),
                waiting("b1", "Middlemarch", kind: "book", file: "Middlemarch.epub", bytes: 1_240_000, reader: "libra", ago: 26 * 3600),
            ], reached: ("libra", 5 * 3600)))]), act: { store, _ in await store.loadSend() }),
            Scenario(name: "send-uploading", place: .send, routes: with(sendBase, ["POST /api/send/file": .silence]), act: { store, _ in
                await store.loadSend()
                await midway { await store.offer(file: file("Winter.cbz", bytes: 48_300_000)) }
                store.uploaded(19_800_000, of: "Winter.cbz")
            }),
            Scenario(name: "send-choice", place: .send, routes: with(sendBase, ["POST /api/send/file": ok(["upload": 7, "name": "Sonata in G.pdf", "bytes": 4096, "choices": [["name": "musicstand", "title": "Music Stand", "purpose": "scores to play from"], ["name": "vault", "title": "Vault", "purpose": "papers to keep"]]])]), act: { store, _ in
                await store.loadSend()
                await store.offer(file: file("Sonata in G.pdf", bytes: 4096), original: true)
                store.choose(app: "musicstand")
            }),
            Scenario(name: "send-replace", place: .send, routes: with(sendBase, ["POST /api/send/file": ok(["upload": 7, "name": "Harbour at dusk.jpg", "bytes": 4096, "app": ["name": "frame", "title": "Frame", "purpose": "a photo on the sleep screen", "replaces": "photo"]])]), act: { store, _ in
                await store.loadSend()
                await store.offer(file: file("Harbour at dusk.jpg", bytes: 4096))
            }),
            sending("send-sending", running: true, text: "preparing Winter.cbz for Panels\n"),
            sending("send-sent", running: false, ok: true, text: "preparing Winter.cbz for Panels\nSent Winter.cbz to Panels on kobo.\n"),
            sending("send-failed", running: false, ok: false, text: "preparing Winter.cbz for Panels\nkobo: \"kobo\" is not answering. Wake it (press power), check Wi-Fi in Cobalt Settings, and run this again.\n", reason: "Couldn’t reach your Kobo. Wake it and check that both devices are on the same Wi-Fi network."),
            sending("send-network-denied", running: false, ok: false, text: "preparing Winter.cbz for Panels\nkobo: could not reach the reader at 192.168.1.20: No route to host (os error 65)\n"),
            Scenario(name: "send-unsupported", place: .send, routes: with(sendBase, ["POST /api/send/file": refuse(422, "unsupported_file", "No app on the reader takes a .numbers file, so Budget.numbers has nowhere to go.")]), act: { store, _ in
                await store.loadSend()
                await store.offer(file: file("Budget.numbers", bytes: 4096))
            }),
            Scenario(name: "send-too-large", place: .send, routes: sendBase, act: { store, _ in
                await store.loadSend()
                await store.offer(file: file("Everything.cbz", bytes: 1_900_000_000))
            }),
            Scenario(name: "send-address-problem", place: .send, routes: sendBase, act: { store, _ in
                await store.loadSend()
                await store.send(address: "example.org/tides")
            }),
            Scenario(name: "send-article-waits", place: .send, routes: with(sendBase, ["POST /api/send/address": ok(["job": 9]), "GET /api/job": job(9, "Sending an article", running: false, ok: true, text: "Waiting for your Kobo: The Tides of the Severn Estuary. Your Kobo did not answer. It may be asleep or away from Wi-Fi. \(goesLater)\n", kind: "send", volume: nil)]), act: { store, _ in
                await store.loadSend()
                await store.send(address: "https://example.org/tides")
            }),
            Scenario(name: "send-article-landed", place: .send, routes: with(sendIdle, ["POST /api/send/address": ok(["job": 9]), "GET /api/job": job(9, "Sending an article", running: false, ok: true, text: "Fetching https://example.org/tides\nLanded on your Kobo: The Tides of the Severn Estuary (4 pictures, 412 KB). 2 more that had been waiting went with it.\n", kind: "send", volume: nil)]), act: { store, _ in
                await store.loadSend()
                await store.send(address: "https://example.org/tides")
            }),
            book("send-book-waits", text: "preparing Middlemarch.epub for Books\nWaiting for your Kobo: Middlemarch.epub (1.2 MB). Your Kobo did not answer. It may be asleep or away from Wi-Fi. \(goesLater)\n"),
            book("send-book-already-waiting", text: "preparing Middlemarch.epub for Books\nMiddlemarch.epub is already waiting for your Kobo. \(goesLater)\n"),
            book("send-book-history", routes: ["GET /api/state": withCobalt, "GET /api/send": ok(sendHistory)],
                 text: "Using your saved reader \"kobo\".\npreparing Middlemarch.epub for Books\nSent Middlemarch.epub to Books on \"kobo\".\n"),
            book("send-book-sent", routes: sendIdle, text: "preparing Middlemarch.epub for Books\nSent Middlemarch.epub to Books on \"kobo\".\n"),
            Scenario(name: "send-queue-sending", place: .send, routes: with(sendBase, ["POST /api/send/queue": ok(["job": 10]), "GET /api/job": job(10, "Sending what is waiting", running: true, text: "", kind: "send", volume: nil)]), act: { store, _ in
                await store.loadSend()
                await store.sendQueue()
            }),
            Scenario(name: "send-queue-still-waiting", place: .send, routes: with(sendBase, ["POST /api/send/queue": ok(["job": 10]), "GET /api/job": job(10, "Sending what is waiting", running: false, ok: false, text: "kobo: Still waiting for your Kobo: 1 article and 2 books. Your Kobo did not answer. It may be asleep or away from Wi-Fi.\n", kind: "send", volume: nil)]), act: { store, _ in
                await store.loadSend()
                await store.sendQueue()
            }),
            Scenario(name: "send-queue-landed", place: .send, routes: with(sendIdle, ["POST /api/send/queue": ok(["job": 10]), "GET /api/job": job(10, "Sending what is waiting", running: false, ok: true, text: "Landed on \"kobo\": 1 article and 2 books.\n  The Tides of the Severn Estuary\n  Middlemarch\n  Field Guide to Estuary Birds\n", kind: "send", volume: nil)]), act: { store, _ in
                await store.loadSend()
                await store.sendQueue()
            }),
        ]
    }

    private static func browsers(_ name: String, _ found: StandIn.Reply, more: [String: StandIn.Reply] = [:], act: (@MainActor (Companion) async -> Void)? = nil) -> Scenario {
        Scenario(
            name: name,
            routes: with(["GET /api/state": withCobalt, "GET /api/send": ok(sendAnswer(waiting: [])), "GET /api/browsers": found], more),
            act: { store, _ in
                await store.loadBrowsers()
                await act?(store)
            },
            surface: .settings(.browsers)
        )
    }

    private static func general(_ name: String, state answer: StandIn.Reply? = nil, send: StandIn.Reply, installedApp: InstalledCommand.InstalledApp? = nil, more: [String: StandIn.Reply] = [:], act: (@MainActor (Companion) async -> Void)? = nil) -> Scenario {
        Scenario(
            name: name,
            routes: with(["GET /api/state": answer ?? state([reader(standing: "current", cobalt: "0.3.37")], update: installed()), "GET /api/send": send], more),
            act: { store, desk in
                desk.installedApp = installedApp
                await store.loadSend()
                await act?(store)
            },
            surface: .settings(.general)
        )
    }

    /// The Settings window, a pane at a time.
    private static var settings: [Scenario] {
        let none = ok(["browsers": [] as [Any]])
        let two = ok(["browsers": [browser("chrome", "Chrome", setUp: false), browser("safari", "Safari", setUp: false)]])
        return [
            general("settings-general", send: ok(sendAnswer(waiting: []))),
            general("settings-general-background-on", send: ok(sendAnswer(waiting: [], background: true))),
            general("settings-general-background-refused", send: ok(sendAnswer(waiting: [])), more: ["POST /api/send/background": refuse(500, "failed", "The system would not start background sending (launchctl bootstrap failed). Keep kobo queue watch running instead, or leave the Cobalt window open.")], act: { store in
                await store.setBackgroundSending(true)
            }),
            // A kobo command from before sending could go on with the
            // window closed, and one that was not put there by the
            // installer: neither choice can be made, and both say so.
            general("settings-general-older-command", state: withCobalt, send: ok(sendAnswer(waiting: [], background: nil))),
            general("settings-general-development", state: withCobalt, send: ok(sendAnswer(waiting: [])), installedApp: .init(url: URL(fileURLWithPath: "/Applications/Cobalt.app"), version: "0.3.38")),
            general("settings-general-reopen", state: state(update: installed("0.3.38", running: false)), send: ok(sendAnswer(waiting: []))),
            general("settings-general-checking", state: state(jobs: [running(14, "Checking the reader", kind: "send", volume: nil)], update: installed()), send: ok(sendAnswer(waiting: []))),
            general("settings-general-updating", state: state(jobs: [running(15, "Updating Cobalt on this computer", kind: "computer", volume: nil)], update: installed()), send: ok(sendAnswer(waiting: []))),
            general("settings-general-disconnected", send: ok(sendAnswer(waiting: [])), act: { $0.serverStopped(said: "") }),
            general("settings-general-unreadable", send: refuse(500, "failed", "The list of what is waiting could not be read.")),
            // Settings opened while the kobo command was still starting.
            // Nothing is loaded for these by hand: each pane has to ask
            // again by itself once the window has a server, or it stays as
            // it was drawn first.
            Scenario(name: "settings-general-opened-early", routes: ["GET /api/state": state([reader(standing: "current", cobalt: "0.3.37")], update: installed()), "GET /api/send": ok(sendAnswer(waiting: []))], late: 600_000_000, surface: .settings(.general)),
            Scenario(name: "settings-browsers-opened-early", routes: ["GET /api/state": withCobalt, "GET /api/send": ok(sendAnswer(waiting: [])), "GET /api/browsers": two], late: 600_000_000, surface: .settings(.browsers)),
            browsers("settings-browsers-none", none),
            browsers("settings-browsers-list", ok(["browsers": [browser("chrome", "Chrome", setUp: true, step: chromeStep), browser("firefox", "Firefox", setUp: false), browser("safari", "Safari", setUp: true, step: safariStep)]])),
            Scenario(name: "settings-browsers-looking", routes: ["GET /api/state": withCobalt, "GET /api/browsers": .silence], act: { store, _ in
                await midway { await store.loadBrowsers() }
            }, surface: .settings(.browsers)),
            browsers("settings-browsers-unreadable", refuse(500, "failed", "The browsers on this computer could not be listed.")),
            browsers("settings-browsers-removed", two, more: ["POST /api/browsers/remove": ok(["browsers": [browser("chrome", "Chrome", setUp: false), browser("safari", "Safari", setUp: false)], "said": "Removed."])], act: { store in
                if let chrome = store.browser.list?.first { await store.change(browser: chrome, setUp: false) }
            }),
            browsers("settings-browsers-failed", two, more: ["POST /api/browsers/setup": refuse(500, "failed", "Send to Kobo could not be added to Chrome. Check write access to the Chrome extensions folder.")], act: { store in
                if let chrome = store.browser.list?.first { await store.change(browser: chrome, setUp: true) }
            }),
        ]
    }

    /// The sentence the kobo command ends with when a thing is kept.
    private static let goesLater = "It goes over when the reader is next on Wi-Fi, if background sending is on or Cobalt is open, and at once with kobo queue send."

    /// A book dropped on the window, and what `kobo send` said of it.
    private static func book(_ name: String, routes: [String: StandIn.Reply]? = nil, text: String) -> Scenario {
        Scenario(name: name, place: .send, routes: with(routes ?? sendBase, [
            "POST /api/send/file": ok(["upload": 7, "name": "Middlemarch.epub", "bytes": 1_240_000, "app": ["name": "books", "title": "Books", "purpose": "books and documents to read"]]),
            "POST /api/send/start": ok(["job": 8]),
            "GET /api/job": job(8, "Sending Middlemarch.epub", running: false, ok: true, text: text, kind: "send", volume: nil),
        ]), act: { store, _ in
            await store.loadSend()
            await store.offer(file: file("Middlemarch.epub", bytes: 1_240_000))
        })
    }

    private static func sending(_ name: String, running: Bool, ok succeeded: Bool? = nil, text: String, reason: String? = nil) -> Scenario {
        Scenario(name: name, place: .send, routes: with(sendBase, [
            "POST /api/send/file": ok(["upload": 7, "name": "Winter.cbz", "bytes": 4096, "app": ["name": "panels", "title": "Panels", "purpose": "comics"]]),
            "POST /api/send/start": ok(["job": 8]),
            "GET /api/job": job(8, "Sending Winter.cbz", running: running, ok: succeeded, text: text, kind: "send", volume: nil, reason: reason),
        ]), act: { store, _ in
            await store.loadSend()
            await store.offer(file: file("Winter.cbz", bytes: 4096))
        })
    }

    private static var window: [Scenario] {
        [
            Scenario(name: "starting", starting: true),
            Scenario(name: "lost-stopped", routes: ["GET /api/state": withCobalt], act: { store, _ in store.serverStopped(said: "") }),
            Scenario(name: "lost-refused", routes: ["GET /api/state": refuse(401, "session", "This session is not accepted.")]),
            Scenario(name: "lost-missing", lost: Lost(.missing(path: "/Users/owner/.local/bin/kobo"))),
            Scenario(name: "lost-exited", lost: Lost(.exited(said: "kobo: 127.0.0.1 could not be listened on: Operation not permitted (os error 1)"))),
            Scenario(name: "lost-silent", lost: Lost(.silent(seconds: 10))),
            Scenario(name: "lost-garbled", lost: Lost(.garbled)),
            Scenario(name: "version-contract", routes: ["GET /api/state": state([reader()], api: 2, kobo: "0.4.0")]),
            Scenario(name: "version-release", routes: ["GET /api/state": state([reader(standing: "current", cobalt: "0.3.37")], kobo: "0.3.36")]),
            Scenario(name: "ask-quit-install", routes: ["GET /api/state": state([reader()], jobs: [running(3, "Installing Cobalt")])], question: { store in store.quitQuestion.map(Questions.alert) }),
            Scenario(name: "ask-quit-install-from-terminal", routes: ["GET /api/state": state([reader()], jobs: [running(3, "Installing Cobalt")])], origin: .terminal, question: { store in store.quitQuestion.map(Questions.alert) }),
            Scenario(name: "ask-quit-send", routes: ["GET /api/state": state([reader()], jobs: [running(8, "Sending Winter.cbz", kind: "send", volume: nil)])], question: { store in store.quitQuestion.map(Questions.alert) }),
            Scenario(name: "ask-quit-upload", place: .send, routes: with(sendBase, ["POST /api/send/file": .silence]), act: { store, _ in
                await midway { await store.offer(file: file("Winter.cbz", bytes: 48_300_000)) }
            }, question: { store in store.quitQuestion.map(Questions.alert) }),
        ]
    }
}
