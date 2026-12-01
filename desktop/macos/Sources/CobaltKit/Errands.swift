import Foundation

/// Work that is not about the reader on the cable: bringing the Cobalt on
/// this computer up to date, and reading a saved reader's diagnostics over
/// Wi-Fi. Each was a command to type until the window could start it.
public enum Errand: Equatable, Sendable {
    case update
    case check
}

public struct ErrandDesk: Equatable, Sendable {
    /// The errand the Reader place is showing, when it is showing one.
    public var open: Errand?
    public var job: FollowedJob?
    /// Why it was not started.
    public var problem = ""
    public var starting = false

    public init(open: Errand? = nil, job: FollowedJob? = nil) {
        self.open = open
        self.job = job
    }
}

/// An account being connected from an app's page.
///
/// What is typed into the form is not kept here. The token is the one thing
/// in the window that is a secret, and the record is what the render mode
/// draws and the tests print.
public struct ConnectDesk: Equatable, Sendable {
    /// The app whose account it is.
    public var app: String
    public var job: FollowedJob?
    /// Why it was not started.
    public var problem = ""
    public var starting = false

    public init(app: String, job: FollowedJob? = nil) {
        self.app = app
        self.job = job
    }
}

/// The dictionaries on the reader that is plugged in.
public struct DictionaryDesk: Equatable, Sendable {
    /// The reader the list is of. When another is chosen the list is of
    /// something else and is dropped.
    public var key = ""
    public var held: Dictionaries?
    /// Why the list could not be read.
    public var problem: Failure?
    /// Why a dictionary was not added or removed.
    public var refusal = ""
    /// The file being handed over, before the install has started.
    public var adding: String?
    public var job: FollowedJob?
    /// The dictionary being removed at this moment.
    public var removing: String?

    public init(key: String = "") {
        self.key = key
    }
}

/// An errand as the Reader place shows it: the question before it starts,
/// the wait, and how it came out.
public struct ErrandScene: Equatable, Sendable {
    public enum Phase: Equatable, Sendable { case asking, running, done, failed }

    public var phase: Phase
    public var heading: String
    /// What starting it does and does not do, said before it is started.
    public var points: [String] = []
    /// What the button that starts it says.
    public var verb = ""
    /// Why it failed, as a sentence.
    public var reason = ""
    public var elapsed = ""
    /// Everything the command said.
    public var said: [Block] = []
    /// The two lines of a check that answer what an owner asked: which
    /// reader this is, and whether it is in order.
    public var outcome: [Block] = []
    /// A release that is installed and is not the one this window is, which
    /// is how an update that found something ends.
    public var newer: HostUpdate?

    public static func scene(for desk: ErrandDesk, computer: Computer?, now: Date) -> ErrandScene {
        let errand = desk.open ?? .update
        guard let job = desk.job else {
            switch errand {
            case .update:
                return ErrandScene(
                    phase: .asking,
                    heading: "Update Cobalt on this computer",
                    points: ["The kobo command and this app are replaced together.", "Nothing on a reader changes."],
                    verb: "Update"
                )
            case .check:
                return ErrandScene(
                    phase: .asking,
                    heading: "Check the reader",
                    points: ["The reader has to be awake and on Wi-Fi.", "Nothing on it is changed."],
                    verb: "Check"
                )
            }
        }
        let said = Said.reflow(job.text)
        if job.running {
            var scene = ErrandScene(phase: .running, heading: job.title)
            scene.elapsed = Said.elapsed(now.timeIntervalSince(job.began))
            scene.said = said
            return scene
        }
        if job.failed {
            var scene = ErrandScene(phase: .failed, heading: errand == .update ? "The update did not finish." : "The reader was not checked.")
            scene.reason = job.whyFailed
            scene.said = said
            return scene
        }
        var scene = ErrandScene(phase: .done, heading: "The reader answered.")
        scene.said = said
        scene.outcome = errand == .check ? checked(job.text) : []
        if errand == .update {
            // Read from what is installed now and not from what the updater
            // printed: its sentences are its own to reword, and whether a
            // newer release is selected is a fact the server reports.
            if let update = computer?.update, !update.running {
                scene.heading = "Cobalt \(update.installed) is installed."
                scene.newer = update
            } else if let update = computer?.update {
                scene.heading = "Cobalt \(update.installed) is current on the \(update.channel) channel."
            } else {
                scene.heading = "Cobalt is up to date."
            }
        }
        return scene
    }

    /// What `kobo doctor` found, out of everything it printed.
    ///
    /// Its report is written for whoever is porting Cobalt to a reader and
    /// is mostly the panel's geometry. Two of its lines are for an owner:
    /// the profile it matched, which names the model, and the result. They
    /// are read by the names the command gives them, so a release that
    /// rewords either leaves this empty and the whole report shown instead.
    static func checked(_ text: String) -> [Block] {
        var blocks: [Block] = []
        for line in text.split(separator: "\n").map(String.init) {
            if let profile = value(of: "profile", in: line) {
                // "clara-bw-391 (Kobo Clara BW)": the name in brackets is
                // the one on the box.
                let model = profile.split(separator: "(").last.map { $0.trimmingCharacters(in: CharacterSet(charactersIn: ") ")) }
                blocks.append(.fact(name: "Model", value: profile == "unsupported" ? "Not one Cobalt runs on" : model ?? profile))
            } else if let result = value(of: "result", in: line) {
                blocks.append(.fact(name: "Result", value: result.prefix(1).uppercased() + result.dropFirst()))
            }
        }
        return blocks.count == 2 ? blocks : []
    }

    private static func value(of name: String, in line: String) -> String? {
        guard line.hasPrefix("\(name): ") else { return nil }
        let value = line.dropFirst(name.count + 2).trimmingCharacters(in: .whitespaces)
        return value.isEmpty ? nil : value
    }
}
