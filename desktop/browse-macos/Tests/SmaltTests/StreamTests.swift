import XCTest
@testable import Smalt

final class StreamTests: XCTestCase {
    private static let second: Int64 = 1_000_000_000
    /// Pictures of 40 ms as the page tells of them, each with when it is decoded
    /// and when it is shown.
    private func pictures(_ times: [(Int64, Int64)]) -> Msg {
        var table = Data()
        for (decoded, shown) in times {
            for v in [decoded, shown, Self.second / 25] { withUnsafeBytes(of: v.bigEndian) { table.append(contentsOf: $0) } }
            for v in [UInt32(1), 1] { withUnsafeBytes(of: v.bigEndian) { table.append(contentsOf: $0) } }
        }
        var m = Msg("v", 1, ["1", "samples", "1"])
        m.fields += [table, Data(count: times.count), Data()]
        return m
    }
    private func track() throws -> Track {
        var m = Msg("v", 1, ["1", "track", "1", "1", ""])
        m.fields += [Data([0]), Data("1000".utf8), Data()]
        return Track(try XCTUnwrap(Track.Kind(m)))
    }
    func testInvalidTimesRejectTheWholeBatch() throws {
        let t = try track()
        for bad: Int64 in [.min, .max] {
            XCTAssertNil(t.put(pictures([(0, 0), (1, bad)])))
            XCTAssertNil(t.put(pictures([(bad, 0)])))
        }
        var long = pictures([(0, 0)])
        long.fields[3].replaceSubrange(16..<24, with: Data(repeating: 0x7f, count: 8))
        XCTAssertNil(t.put(long))
        XCTAssertTrue(t.all.isEmpty)
        XCTAssertEqual(t.size, 0)
        XCTAssertNotNil(t.put(pictures([(-1, 0)])))
    }
    func testWhatIsThereEndsAtTheFirstHole() throws {
        let t = try track()
        let step = Self.second / 25
        XCTAssertEqual(t.end(from: 0), 0)
        // Nothing for two seconds, four seconds of film, a hole of one, and two
        // more. In each pair the second is shown first, as films have it.
        let all = (50..<150).map { Int64($0) } + (176..<226).map { Int64($0) }
        XCTAssertNotNil(t.put(pictures(all.map { ($0 * step, ($0 ^ 1) * step) })))
        XCTAssertEqual(t.end(from: 0), 0)
        XCTAssertEqual(t.end(from: 50 * step), 150 * step)
        XCTAssertEqual(t.end(from: 149 * step), 150 * step)
        XCTAssertEqual(t.end(from: 180 * step), 226 * step)
        XCTAssertEqual(t.end(from: 226 * step), 0)
    }
}
