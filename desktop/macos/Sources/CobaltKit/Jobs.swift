import Foundation

/// How a failed job can be started again without going back through the
/// steps that led to it.
public enum Again: Equatable, Sendable {
    case install(volume: String)
    case remove(volume: String)
    case apps(volume: String, ids: [String])
    case repair(volume: String)
    case backup(volume: String)
}

/// A job the window is following: what the server last said about it, and
/// what the window has kept from every time it asked.
public struct FollowedJob: Equatable, Identifiable, Sendable {
    public var id: Int
    public var kind: JobKind
    public var title: String
    /// Everything it has printed, joined from each poll's share.
    public var text = ""
    /// The offset to ask from next.
    public var next = 0
    public var running = true
    public var ok: Bool?
    public var code: Int?
    public var volume: String?
    public var began: Date
    /// When it last printed anything, which is what "still going" is
    /// measured from.
    public var lastHeard: Date
    public var again: Again?
    /// How far a first install has got, when the server says.
    public var setup: SetupProgress?
    /// Why it failed, in the window's own words, when the server has them.
    public var reason: String?

    /// Whether the reader this job was writing to over a cable has gone.
    /// A job sent to a reader on Wi-Fi has no volume, and the reader not
    /// being plugged in is how that job was meant to run, so it is never
    /// reported as pulled out.
    public func readerPulled(in state: ServerState?) -> Bool {
        guard let volume, let state else { return false }
        return !state.readers.contains { $0.volume == volume }
    }

    /// What to tell the owner about a failure. For the failures it knows,
    /// the server says it with no file or command in it. For the rest it is
    /// the sentence the command stopped on, and failing that, that it said
    /// nothing.
    public var whyFailed: String {
        if let reason, !reason.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return reason }
        let stoppedOn = Said.sentence(Said.failure(text))
        return stoppedOn.isEmpty ? "The operation stopped unexpectedly." : stoppedOn
    }

    public init(id: Int, kind: JobKind, title: String, volume: String?, began: Date, again: Again? = nil) {
        self.id = id
        self.kind = kind
        self.title = title
        self.volume = volume
        self.began = began
        self.lastHeard = began
        self.again = again
    }

    public var failed: Bool { !running && ok != true }
}

/// A reader job as the Reader place shows it: going, done, or failed with
/// its reason and where that leaves the reader.
public struct JobScene: Equatable, Sendable {
    public enum Phase: Equatable, Sendable { case running, done, failed }

    public var phase: Phase
    public var heading: String
    /// Why it failed, as a sentence.
    public var reason = ""
    /// What the reader has on it after the failure.
    public var aftermath = ""
    /// What to expect, shown until the job has something to show.
    public var waiting = ""
    /// Said when the job has printed nothing for longer than is usual.
    public var quiet = ""
    /// Said when the reader went away under a job that was not done with it.
    public var pulled = ""
    /// The part the owner acts on: the steps for the reader, or all of it
    /// when the command had no such turn.
    public var next: [Block] = []
    /// What was done to the reader, folded away under the steps.
    public var report: [Block] = []
    public var elapsed = ""
    /// Where an install has got to, as a short list that advances. Empty
    /// for any job that is not an install.
    public var stages: [Stage] = []
    /// Everything the command has said, for whoever wants all of it.
    public var said: [Block] = []
    /// How far a backup has got, from its last progress line. Nil for any
    /// other job, and for a backup that has not said its total yet.
    public var fraction: Double?
    /// Whether the command has turned to the steps for the reader.
    public var turned = false
    public var setup: SetupProgress?

    public struct Stage: Equatable, Sendable {
        public enum State: Equatable, Sendable { case done, current, waiting }
        public var title: String
        public var state: State
    }

    /// The four things an install does, and the line setup prints when
    /// each is behind it. An install is a minute or two of output that
    /// nobody waiting needs to read; which of four things is happening is
    /// what they want to know. The lines are setup's own headings, so a
    /// release that rewords one leaves a stage showing as not yet done
    /// and loses nothing, since everything it said is still there to open.
    private static let installStages: [(title: String, done: String)] = [
        ("Checking your Kobo", "Ready to install Cobalt"),
        ("Copying Cobalt to your Kobo", "\nSet up "),
        ("Ejecting your Kobo", "volume ejected"),
        ("Finding your Kobo on Wi-Fi", "The reader is back on Wi-Fi"),
    ]

    /// The same four things in the server's own account of them, which is
    /// what is used whenever the server gives one. Reading setup's printed
    /// lines is kept for a kobo command too old to say. A step the two
    /// share has one name in both, so an install reads the same whichever
    /// way its progress is known.
    private static let told: [(title: String, stage: SetupStage)] = [
        ("Copying Cobalt to your Kobo", .writing),
        ("Ejecting your Kobo", .eject),
        ("Finding your Kobo on Wi-Fi", .finding),
        ("Pairing with this Mac", .securing),
    ]

    static func stages(of job: FollowedJob) -> [Stage] {
        if let setup = job.setup {
            let order: [SetupStage] = [.writing, .eject, .finding, .securing]
            let at: Int
            switch setup.stage {
            case .ready: at = order.count
            case .notFound, .several, .noNetwork: at = 2
            case .failed, .unknown: return []
            default: at = order.firstIndex(of: setup.stage) ?? 0
            }
            return told.enumerated().map { index, stage in
                Stage(title: stage.title, state: index < at ? .done : index == at ? .current : .waiting)
            }
        }
        guard job.title.hasPrefix("Installing Cobalt") || job.title.hasPrefix("Updating Cobalt") else { return [] }
        var reached = true
        return installStages.map { stage in
            let done = job.text.contains(stage.done)
            defer { if !done { reached = false } }
            return Stage(title: stage.title, state: done ? .done : reached ? .current : .waiting)
        }
    }
    /// The reader the job wrote to, when it is still mounted and so still
    /// needs ejecting before the cable comes out.
    public var connected: Reader?
    /// The folder a finished backup went to, so it can be shown in the
    /// Finder.
    public var backedUp: String?

    /// How long a job may print nothing before the window says so, and how
    /// long before it says something is wrong. Setup's own longest wait is
    /// five minutes for the reader to come back on Wi-Fi, and it prints
    /// while it waits.
    static let quietAfter: TimeInterval = 120
    static let stuckAfter: TimeInterval = 600

    private static let done = [
        "Installing Cobalt": "Cobalt is installed.",
        "Installing Cobalt again": "Cobalt is installed again.",
        "Updating Cobalt": "Cobalt is updated.",
        "Removing Cobalt": "Cobalt is removed.",
        "Repairing Cobalt": "Cobalt is repaired.",
    ]

    /// The line `kobo backup` ends on, "Backed up 245.3 MB (1840 files) to
    /// FOLDER", split into the sentence to show and the folder.
    static func backedUp(_ text: String) -> (heading: String, folder: String)? {
        guard let line = text.split(separator: "\n").last(where: { $0.hasPrefix("Backed up ") }),
              let to = line.range(of: " to /") else { return nil }
        let folder = String(line[line.index(after: to.lowerBound)...].dropFirst(3))
            .trimmingCharacters(in: .whitespaces)
        let shown = (folder as NSString).abbreviatingWithTildeInPath
        return ("\(line[..<to.lowerBound]) to \(shown).", folder)
    }

    /// How far a backup has got, from the last "copied SIZE of SIZE" line
    /// `kobo backup` prints. Nil until a line with a total arrives.
    static func backupFraction(_ text: String) -> Double? {
        guard let line = text.split(separator: "\n").last(where: { $0.hasPrefix("copied ") }),
              let of = line.range(of: " of ") else { return nil }
        let copied = line[line.index(line.startIndex, offsetBy: 7)..<of.lowerBound]
        guard let done = bytes(in: copied), let total = bytes(in: line[of.upperBound...]), total > 0 else { return nil }
        return min(max(done / total, 0), 1)
    }

    /// A size as `kobo` prints one: "900 bytes", "12 kB" or "245.3 MB".
    private static func bytes(in text: Substring) -> Double? {
        let parts = text.trimmingCharacters(in: .whitespaces).split(separator: " ")
        guard parts.count == 2, let number = Double(parts[0]) else { return nil }
        switch parts[1] {
        case "bytes": return number
        case "kB": return number * 1_000
        case "MB": return number * 1_000_000
        default: return nil
        }
    }

    private static func isTurn(_ block: Block?) -> Bool {
        guard case .heading(let text)? = block else { return false }
        return text.hasPrefix("Next")
    }

    public static func scene(for job: FollowedJob, state: ServerState?, now: Date,
                             language: DisplayLanguage = .init()) -> JobScene {
        let reader = state?.readers.first { $0.volume == job.volume }
        if job.failed {
            let heading: String
            switch job.title {
            case "Installing Cobalt", "Installing Cobalt again": heading = "Installation failed"
            case "Updating Cobalt": heading = "Cobalt update failed"
            case "Removing Cobalt": heading = "Couldn’t remove Cobalt"
            case "Repairing Cobalt": heading = "Couldn’t repair Cobalt"
            case "": heading = "Operation failed"
            default: heading = "\(job.title) failed"
            }
            var scene = JobScene(phase: .failed, heading: heading)
            scene.reason = job.whyFailed
            scene.aftermath = Advice.afterFailure(volume: job.volume, state: state)
            scene.next = Said.reflow(job.text)
            return scene
        }
        let all = Said.reflow(job.text)
        let (report, next) = Said.afterwards(all)
        if !job.running {
            var scene = JobScene(phase: .done, heading: done[job.title] ?? "Done.")
            scene.setup = job.setup
            scene.stages = stages(of: job)
            scene.said = all
            scene.next = next
            scene.report = report
            scene.connected = reader
            if case .backup? = job.again {
                // A backup only reads, so there is nothing to eject for.
                scene.connected = nil
                if let backedUp = backedUp(job.text) {
                    scene.heading = backedUp.heading
                    scene.backedUp = backedUp.folder
                }
            }
            return scene
        }
        var scene = JobScene(phase: .running, heading: job.title.isEmpty ? "Working" : job.title)
        scene.next = next
        scene.report = report
        scene.said = all
        scene.turned = !report.isEmpty || isTurn(next.first)
        scene.stages = stages(of: job)
        scene.setup = job.setup
        scene.elapsed = Said.elapsed(now.timeIntervalSince(job.began))
        if case .backup? = job.again {
            scene.fraction = backupFraction(job.text)
        }
        // Until the command turns to the steps for the reader there is
        // nothing for the owner to do but leave it alone, so that is said.
        if report.isEmpty {
            scene.waiting = "Leave the reader plugged in."
        }
        let silence = now.timeIntervalSince(job.lastHeard)
        if silence >= stuckAfter {
            scene.quiet = language.format("No progress for {0}. Keep your Kobo connected. Closing Cobalt won’t stop this operation.",
                                          Said.elapsed(silence))
        } else if silence >= quietAfter {
            scene.quiet = language.format("Still working. Last update {0} ago.", Said.elapsed(silence))
        }
        // An install ejects the reader itself near the end and then waits
        // for it on Wi-Fi, so a reader that has gone is only news when the
        // job had not got that far.
        if job.volume != nil, state != nil, reader == nil, report.isEmpty, !job.text.contains("ejected") {
            scene.waiting = ""
            scene.quiet = ""
            scene.pulled = "Your Kobo disconnected. Wait for the current step to stop before reconnecting."
        }
        return scene
    }
}
