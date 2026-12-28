import Testing

@testable import MirrorKit

struct StirringTests {
    /// When a page is read over `seconds`, looked at every 0.4 of one as the
    /// engine does, with something in it changing at `changes`.
    private func reads(over seconds: Double, changing changes: [Double]) -> [Double] {
        var stirring = Stirring()
        var read = 0.0
        var ahead = changes[...]
        var reads: [Double] = []
        for step in 1...Int(seconds / 0.4) {
            let now = Double(step) * 0.4
            while let next = ahead.first, next <= now {
                stirring.heard(at: next)
                ahead = ahead.dropFirst()
            }
            if stirring.isTime(now: now, read: read, least: 0) {
                reads.append(now)
                read = now
            }
        }
        return reads
    }

    @Test func aPageBeingTypedInIsReadOnceTheTypingStops() {
        let typing = stride(from: 0.1, to: 3, by: 0.12).map { $0 }
        let reads = reads(over: 20, changing: typing)
        #expect(reads.count == 1)
        #expect(reads[0] > 4.4 && reads[0] < 5)
    }

    @Test func aPageThatNeverStopsChangingIsReadLessAndLessOften() {
        let clock = stride(from: 0.5, to: 600, by: 1).map { $0 }
        let reads = reads(over: 600, changing: clock)
        #expect(reads.count < 16)
        #expect(reads[0] < 7)
        #expect(reads.last! - reads[reads.count - 2] > 55)
    }

    @Test func aPageNothingChangesInIsNotReadAgain() {
        #expect(reads(over: 60, changing: []).isEmpty)
    }
}
