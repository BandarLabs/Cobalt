import Foundation

/// Runs work with room for a page however deep its boxes go.
///
/// A page is boxes in boxes, and is copied, judged and written by going down
/// into each. A queue's own thread has half a megabyte for that, which a long
/// essay with its comments under it was too deep for, and running out ends the
/// whole program. A thread given its own room costs nothing to start beside
/// what it then does.
enum Room {
    static func run<T>(_ work: @escaping () -> T) -> T {
        // Written on the one thread before the other is let go on.
        nonisolated(unsafe) let work = work
        nonisolated(unsafe) var made: T?
        let done = DispatchSemaphore(value: 0)
        let thread = Thread {
            made = work()
            done.signal()
        }
        thread.stackSize = 64 << 20
        thread.qualityOfService = .userInitiated
        thread.start()
        done.wait()
        return made!
    }
}
