import Foundation

/// Work that is not about the reader on the cable: bringing the Cobalt on
/// this computer up to date, and asking a saved reader whether it answers
/// over Wi-Fi. Each was a command to type until the window could start it.
public enum Errand: Equatable, Hashable, Sendable {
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
    /// The kobo command behind the window is from before it could list
    /// dictionaries, so there is nothing to show and nothing is offered.
    public var unknownToServer = false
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
                    points: ["It is asked to answer over Wi-Fi, for up to 20 seconds.", "Nothing on it is changed."],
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
            var scene = ErrandScene(phase: .failed, heading: errand == .update ? "The update did not finish." : "The reader was not reached.")
            scene.reason = job.whyFailed
            scene.said = said
            return scene
        }
        var scene = ErrandScene(phase: .done, heading: "The reader answered.")
        scene.said = said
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
}
