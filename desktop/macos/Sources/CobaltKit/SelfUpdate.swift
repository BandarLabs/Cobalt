import Foundation

/// The rules by which the window keeps this computer's Cobalt up to date
/// without being asked, and moves itself onto a newer release once one is
/// installed under it.
///
/// Nothing here downloads, checks or replaces anything. The update is the
/// one `kobo update` makes, started through the server the window already
/// talks to, so a release reaches this computer by one path whoever asks
/// for it: verified against the release's signature, staged where nothing
/// is using it, and selected in one step at the end. What is decided here
/// is only when to ask for it, and when a window that has been left behind
/// by an update can be swapped for the new one without anybody losing what
/// they were in the middle of.
///
/// An open window that is older than what is installed is not harmless. Its
/// kobo command keeps watching the queue of things waiting for the reader,
/// with the rules of the release it came from, and a queue written by a
/// newer release is not one those rules were made for.
public enum SelfUpdate {
    /// How long after the window opens before it first asks. An owner who
    /// has just opened it is about to do something with it, and an update
    /// is never what that is.
    public static let firstWait: TimeInterval = 10 * 60

    /// How long between one question and the next, whatever the answer was.
    /// Releases come days apart, so a few times a day finds each one the day
    /// it comes out, and a question that failed for want of a network is
    /// not asked again at once and again after that.
    public static let interval: TimeInterval = 6 * 60 * 60

    /// How long to wait after the newer release failed to open before
    /// trying to open it again, so a release that will not start is not
    /// started every minute.
    public static let relaunchRetry: TimeInterval = 60 * 60

    /// Whether it is time to ask for an update.
    ///
    /// A last question dated after now is a clock that has been put back,
    /// and is not allowed to put the next question off by however far it
    /// went.
    public static func checkIsDue(opened: Date, lastCheck: Date?, now: Date) -> Bool {
        guard now.timeIntervalSince(opened) >= firstWait else { return false }
        guard let lastCheck, lastCheck <= now else { return true }
        return now.timeIntervalSince(lastCheck) >= interval
    }

    /// Where the kobo command keeps its state: `KOBO_CONFIG_DIR` when it is
    /// set, else `.config/kobo` in the home folder. The server the window
    /// starts is given the window's own surroundings, so this is the folder
    /// that server uses.
    public static func configFolder(environment: [String: String], home: URL) -> URL {
        if let folder = environment["KOBO_CONFIG_DIR"], !folder.isEmpty {
            return URL(fileURLWithPath: folder, isDirectory: true)
        }
        return home.appendingPathComponent(".config/kobo", isDirectory: true)
    }

    /// Whether something is sending from the queue at this moment.
    ///
    /// A send holds the queue by making a folder in it, with a file inside
    /// naming the moment the claim may be taken over. Quitting the window
    /// stops its kobo command, and one stopped half way through a send
    /// leaves the claim behind it, which holds up every other sender until
    /// it runs out: two hours and more for a batch of books. So the window
    /// is not swapped while the queue is held, by anybody. A claim whose
    /// time is past is one its holder is no longer keeping, and a claim with
    /// no time in it is honoured for as long as the kobo command honours
    /// one.
    public static func queueIsClaimed(config: URL, now: Date, files: FileManager = .default) -> Bool {
        let claim = config.appendingPathComponent("clip/queue/.delivering", isDirectory: true)
        var folder: ObjCBool = false
        guard files.fileExists(atPath: claim.path, isDirectory: &folder), folder.boolValue else { return false }
        let token = (try? String(contentsOf: claim.appendingPathComponent("owner"), encoding: .utf8)) ?? ""
        let expires = token.split(separator: "\n").lazy
            .compactMap { line -> TimeInterval? in
                let parts = line.split(separator: "=", maxSplits: 1)
                guard parts.count == 2, parts[0].trimmingCharacters(in: .whitespaces) == "expires" else { return nil }
                return TimeInterval(parts[1].trimmingCharacters(in: .whitespaces))
            }
            .first
        if let expires {
            return now.timeIntervalSince1970 <= expires
        }
        let made = (try? files.attributesOfItem(atPath: claim.path)[.modificationDate] as? Date) ?? now
        return now.timeIntervalSince(made) <= unmarkedClaim
    }

    /// How long the kobo command honours a claim that says nothing of when
    /// it ends: its longest send and the margin after it.
    static let unmarkedClaim: TimeInterval = 2 * 60 * 60 + 5 * 60

    /// The version an app bundle says it is, read from the disk now.
    ///
    /// Read from the file and not through the system's record of the
    /// bundle, which is made once and kept: the point is to notice that
    /// the files have been replaced since this app was started from them.
    public static func versionOnDisk(of bundle: URL) -> String? {
        let list = bundle.appendingPathComponent("Contents/Info.plist")
        guard let data = try? Data(contentsOf: list),
              let plist = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any]
        else { return nil }
        return plist["CFBundleShortVersionString"] as? String
    }

    /// The app to open in place of this window, when it has been left
    /// behind by an update, and nil when it has not.
    ///
    /// Left behind means one of two things. The kobo command the window
    /// started is no longer the one installed, which the server itself
    /// says; or the app the window was opened from has been replaced on
    /// the disk by the release that is installed, while this window still
    /// runs the copy that was there before.
    ///
    /// The app opened is the one this window was opened from, when its
    /// files are now the installed release, because that is the copy the
    /// owner keeps in the Dock and finds in Applications, and the one the
    /// system's permissions were given to. Where that copy could not be
    /// replaced, the installed release's own app is opened, which every
    /// update puts beside its kobo command.
    public static func relaunchTarget(
        installed: HostUpdate?,
        appVersion: String?,
        bundle: URL,
        onDisk: String?
    ) -> URL? {
        guard let installed, let appVersion else { return nil }
        let ownCopyIsInstalled = onDisk == installed.installed
        if !installed.running {
            if ownCopyIsInstalled { return bundle }
            return installed.app.map { URL(fileURLWithPath: $0, isDirectory: true) }
        }
        if ownCopyIsInstalled, appVersion != installed.installed {
            return bundle
        }
        return nil
    }
}

public enum MacUpdateState: Equatable, Sendable {
    case connecting, disconnected(Lost), incompatible, unmanaged
    case reopen(HostUpdate)
    case busy, updating, ready
}

extension Companion {
    /// The menu and General settings must agree about what a click will do.
    public var macUpdateState: MacUpdateState {
        switch link {
        case .starting: return .connecting
        case .lost(let lost): return .disconnected(lost)
        case .connected: break
        }
        guard let computer else { return .connecting }
        guard versionTrouble?.blocks != true else { return .incompatible }
        if errand.starting || errand.job?.running == true {
            return errand.open == .update ? .updating : .busy
        }
        if backgroundUpdate != nil { return .updating }
        guard let update = computer.update else { return .unmanaged }
        return update.running ? .ready : .reopen(update)
    }

    /// Whether nothing is happening that swapping the window would cut
    /// short or throw away.
    ///
    /// Every job the server is running counts, not only the ones this
    /// window is following, because quitting stops the server once its
    /// jobs are done and a job started from elsewhere is someone's too. So
    /// does an errand, a plan or a repair on screen, an account being
    /// connected, and a file still being handed over.
    public var nothingInProgress: Bool {
        guard link == .connected, let state else { return false }
        if case .uploading = send.file { return false }
        return running.isEmpty
            && !state.jobs.contains(where: \.running)
            && backgroundUpdate == nil
            && errand.open == nil
            && reader.plan == nil
            && reader.repair == nil
            && connecting == nil
    }

    /// Starts `kobo update` for this computer with nothing on screen.
    ///
    /// The server picks the channel, which is the one the installed release
    /// came from, and refuses when the release this window runs is no
    /// longer the installed one; either way the window is never what moves
    /// an installation between channels. A refusal or a failure is let go
    /// without a word: the next question is hours away, and the owner who
    /// asks from the menu is told the reason there.
    @discardableResult
    public func updateInBackground() async -> Bool {
        guard let client, macUpdateState == .ready, nothingInProgress else { return false }
        do {
            backgroundUpdate = try await client.update()
            return true
        } catch {
            return false
        }
    }
}
