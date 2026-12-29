import XCTest
@testable import Smalt

final class ReaderTests: XCTestCase {
    /// The thread that reads goes on for as long as Smalt does. What it has made
    /// of a tile must not wait for its end.
    func testATileThatNobodyShowsAnyMoreIsGone() throws {
        final class Seen { weak var surface: IOSurface? }
        let pipe = Pipe()
        let all = expectation(description: "every tile was heard of")
        all.expectedFulfillmentCount = 5
        var seen: [Seen] = []
        Thread {
            Engine.listen(to: pipe.fileHandleForReading, Backlog(most: 1 << 20)) { _, news in
                guard case .tile(let t) = news else { return }
                let s = Seen()
                s.surface = t.surface
                XCTAssertNotNil(s.surface)
                seen.append(s)
                all.fulfill()
            }
        }.start()
        for row in 0..<5 {
            var m = Msg("i", 1, ["1", "0", "\(row)", "0", "\(row * Tile.high)", "4", "8", "rgb"])
            m.fields.append(Data(count: 4 * 8 * 3))
            try pipe.fileHandleForWriting.write(contentsOf: m.bytes)
        }
        wait(for: [all], timeout: 5)
        let until = Date().addingTimeInterval(2)
        while seen.contains(where: { $0.surface != nil }), Date() < until { RunLoop.main.run(until: Date().addingTimeInterval(0.02)) }
        XCTAssertEqual(seen.filter { $0.surface != nil }.count, 0)
        try pipe.fileHandleForWriting.close()
    }
    /// A window that is behind lets the reader wait, and then nothing is missing
    /// or out of order. When Smalt ends nobody is left waiting.
    func testAWindowThatIsBehindLetsTheReaderWait() {
        let b = Backlog(most: 100)
        let window = DispatchQueue(label: "window")
        window.suspend()
        let lock = NSLock()
        var (brought, seen) = (0, [Int]())
        let isDone = expectation(description: "all was brought")
        Thread {
            for n in 0..<20 {
                b.add(40)
                lock.withLock { brought += 1 }
                window.async {
                    seen.append(n)
                    b.remove(40)
                }
            }
            // More than there is room for comes through alone, and the next one
            // only because it is over.
            b.add(500)
            b.add(500)
            isDone.fulfill()
        }.start()
        Thread.sleep(forTimeInterval: 0.3)
        XCTAssertEqual(lock.withLock { brought }, 2)
        window.resume()
        Thread.sleep(forTimeInterval: 0.1)
        window.sync { XCTAssertEqual(seen, Array(0..<20)) }
        b.end()
        wait(for: [isDone], timeout: 5)
    }
}
