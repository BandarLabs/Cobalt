import Foundation
@testable import CobaltKit

/// Lends `PanelMemory` a store of its own to one test at a time.
///
/// The memory is a single store for the whole process, and tests run side
/// by side. Two tests that each pointed it at a private store would put the
/// original back while the other was still using it, and the other would
/// then read from a store it never wrote to. A test that needs the memory to
/// itself takes the lease, which waits until the test before it has ended.
enum PanelMemoryLease {
    private actor Turns {
        private var held = false
        private var waiting: [CheckedContinuation<Void, Never>] = []

        func take() async {
            guard held else {
                held = true
                return
            }
            await withCheckedContinuation { waiting.append($0) }
        }

        func give() {
            if waiting.isEmpty {
                held = false
            } else {
                waiting.removeFirst().resume()
            }
        }
    }

    private static let turns = Turns()
    // Read and written only by the test holding the lease.
    nonisolated(unsafe) private static var kept: UserDefaults?

    /// Waits for the lease, then points the memory at a new empty store.
    static func take() async {
        await turns.take()
        kept = PanelMemory.defaults
        PanelMemory.defaults = UserDefaults(suiteName: "PanelMemoryLease.\(UUID().uuidString)")!
    }

    /// Puts the memory back where it was and lets the next test have it.
    /// It does not wait, so a test can end its lease in a `defer`.
    static func end() {
        if let kept {
            PanelMemory.defaults = kept
        }
        kept = nil
        Task { await turns.give() }
    }
}
