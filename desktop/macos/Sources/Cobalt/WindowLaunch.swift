import AppKit
import CobaltKit

/// Only the interactive app takes a claim. Page loads and screenshot
/// renderers run independently and never receive a user's documents.
@MainActor
final class WindowLaunch {
    private let identifier = Bundle.main.bundleIdentifier ?? "io.github.bandarlabs.cobalt"
    private var claim: WindowClaim?
    private var owner: pid_t?
    static let replacing = "--replacing"

    init() {
        do {
            let directory = try FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask,
                                                        appropriateFor: nil, create: true)
                .appendingPathComponent(identifier, isDirectory: true)
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
            let claim = try WindowClaim(file: directory.appendingPathComponent("window.lock"))
            self.claim = claim
            owner = try claim.acquire()
        } catch {
            // If the support directory isn't writable, still reuse an existing window.
            owner = NSRunningApplication.runningApplications(withBundleIdentifier: identifier)
                .first { $0 != .current && $0.activationPolicy == .regular && $0.isFinishedLaunching }?.processIdentifier
        }
    }

    var isPrimary: Bool { owner == nil }

    /// Launch Services must see the replacement finish launching before
    /// the previous app gets its completion callback and can quit. Wait
    /// without a window or server, and never take over if quitting is cancelled.
    func waitForPreviousCopy() async -> Bool {
        guard let previous = owner, value(after: Self.replacing) == String(previous), let claim else { return isPrimary }
        for _ in 0..<200 {
            try? await Task.sleep(for: .milliseconds(50))
            do { owner = try claim.acquire() } catch { return false }
            if owner != previous { break }
        }
        return isPrimary
    }

    func reopen(with urls: [URL]) {
        guard let owner, let app = NSRunningApplication(processIdentifier: owner),
              app.bundleIdentifier == identifier else { return }
        app.activate(options: [.activateAllWindows, .activateIgnoringOtherApps])
        let event = NSAppleEventDescriptor(
            eventClass: AEEventClass(kCoreEventClass),
            eventID: AEEventID(urls.isEmpty ? kAEReopenApplication : kAEOpenDocuments),
            targetDescriptor: NSAppleEventDescriptor(processIdentifier: owner),
            returnID: AEReturnID(kAutoGenerateReturnID), transactionID: AETransactionID(kAnyTransactionID)
        )
        if !urls.isEmpty {
            let files = NSAppleEventDescriptor.list()
            for url in urls {
                files.insert(url.isFileURL ? NSAppleEventDescriptor(fileURL: url) : NSAppleEventDescriptor(string: url.absoluteString), at: 0)
            }
            event.setParam(files, forKeyword: AEKeyword(keyDirectObject))
        }
        do {
            _ = try event.sendEvent(options: [.noReply, .neverInteract], timeout: 2)
        } catch {
            if !urls.isEmpty {
                let alert = NSAlert()
                alert.messageText = "Couldn’t open the selection in Cobalt.".cobaltText
                alert.informativeText = "Drag it to the open Cobalt window to try again.".cobaltText
                alert.runModal()
            }
        }
    }
}
