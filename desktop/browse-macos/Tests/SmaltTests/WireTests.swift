import XCTest
@testable import Smalt

final class WireTests: XCTestCase {
    func testAMessageComesOutAsItWentIn() {
        let m = Msg("w", 7, ["1", "", "ü"])
        XCTAssertEqual(Msg(body: m.bytes.dropFirst(4)), m)
    }
    func testOneMessageCanSpanManyReads() throws {
        let p = Pipe()
        var m = Msg("o", 0)
        m.fields.append(Data(repeating: 42, count: 512 << 10))
        let bytes = m.bytes
        DispatchQueue.global().async {
            let out = p.fileHandleForWriting
            for chunk in [bytes.prefix(2), bytes[2..<12], bytes.dropFirst(12), bytes.prefix(6)] {
                try? out.write(contentsOf: chunk)
            }
            try? out.close()
        }
        let input = p.fileHandleForReading
        let (received, size) = try XCTUnwrap(Msg.receive(input))
        XCTAssertEqual(received, m)
        XCTAssertEqual(size, bytes.count - 4)
        XCTAssertNil(Msg.receive(input))
    }
    func testLengthsThatLieAreRefused() {
        XCTAssertNil(Msg(body: Data([120, 0, 0, 0, 1, 0, 0, 0, 9, 1])))
        XCTAssertNil(Msg(body: Data([120, 0, 0])))
    }
    private func tile(_ form: String, _ bytes: Int, _ place: [String] = ["1", "0", "2", "0", "1024", "2", "2"]) -> Tile? {
        var m = Msg("i", 1, place + [form])
        m.fields.append(Data(count: bytes))
        return Tile(m)
    }
    func testATileWhoseBytesDoNotFitItsSizeOrItsRowIsNone() {
        XCTAssertNotNil(tile("rgb", 12))
        XCTAssertNil(tile("rgb", 11))
        XCTAssertNotNil(tile("rgba", 16))
        XCTAssertNil(tile("rgba", 12))
        XCTAssertNil(tile("rgb", 12, ["1", "0", "2", "0", "0", "2", "2"]))
        XCTAssertNil(tile("rgb", 12, ["1", "0", "2", "0", "1024", "-2", "-2"]))
        XCTAssertNil(tile("rgb", 12, ["1", "0", "99999999999", "0", "1024", "2", "2"]))
    }
    func testNewRowsAreWrittenOverAnOlderPictureOfTheSameTile() throws {
        func rows(_ form: String, _ y: Int, _ high: Int, _ v: UInt8) -> Tile? {
            var m = Msg("i", 1, ["1", "0", "0", "0", "\(y)", "4", "\(high)", form])
            m.fields.append(Data(repeating: v, count: 4 * high * 3))
            return Tile(m)
        }
        var t = try XCTUnwrap(rows("rgb", 0, 8, 10))
        let news: [(Int, Int, UInt8)] = [(1, 2, 20), (4, 1, 30), (2, 3, 40), (7, 1, 50)]
        var wanted = [UInt8](repeating: 10, count: 8)
        for (y, high, v) in news {
            t.takes(try XCTUnwrap(rows("part", y, high, v)))
            for i in y..<y + high { wanted[i] = v }
            let s = try XCTUnwrap(t.surface)
            s.lock(options: .readOnly, seed: nil)
            let got = (0..<8).map { s.baseAddress.load(fromByteOffset: $0 * s.bytesPerRow + 12, as: UInt8.self) }
            s.unlock(options: .readOnly, seed: nil)
            XCTAssertEqual(got, wanted)
        }
        // What does not belong to it changes nothing.
        let same = t.surface
        t.takes(try XCTUnwrap(rows("part", 7, 3, 60)))
        XCTAssertTrue(t.surface === same)
    }
    private func plan(_ change: (inout [String]) -> Void = { _ in }) -> Plan? {
        var f = ["3", "1280", "800", "5000", "2", "255,0,0", "1", "to 40", "0",
                 "0 page\n20000 stick:0,-,0,900 0,0,10,20\n", "p d 1 2 3 4\n", "0:3 0:4", "p 1 2 3 4\n", "0 9 1 2 3 4 1 cover\n0 9 1 2\n"]
        change(&f)
        return Plan(Msg("f", 1, f))
    }
    func testAPlanIsReadAndOneThatDoesNotAddUpIsNot() {
        let p = plan()
        XCTAssertEqual(p?.sheets.map(\.id), [0, 20000])
        XCTAssertEqual(p?.go, .to(40))
        XCTAssertEqual([p?.zones.count, p?.gone.count, p?.marks.count], [1, 2, 1])
        XCTAssertEqual(p?.holes.map(\.node), [9])
        XCTAssertEqual(p?.holes.first?.fit, "cover")
        XCTAssertNil(plan { $0[1] = "nan" })
        XCTAssertNil(plan { $0[3] = "1e300" })
        XCTAssertNil(plan { $0[4] = "0" })
        XCTAssertNil(plan { $0[7] = "to inf" }?.go)
        XCTAssertEqual(plan { $0[9] = "0 stick:nan,-,0,1" }?.sheets.first?.way, .stick([]))
        XCTAssertEqual(plan { $0[10] = "p d 9 9 1 1" }?.zones.count, 0)
    }
    func testWhatSticksGoesAlongAsFarAsItMay() {
        let s = Plan.Stick(top: 100, bottom: nil, least: 0, most: 300)
        XCTAssertEqual([0, 150, 1000].map { s.moved($0, $0 + 800) }, [0, 50, 300])
    }
    func testAFileWithoutAnEndGetsOneFromWhatItIs() {
        XCTAssertEqual(Downloads.named("", "text/csv"), "download.csv")
        XCTAssertEqual(Downloads.named("table", "text/csv"), "table.csv")
        XCTAssertEqual(Downloads.named("a.txt", "text/csv"), "a.txt")
        XCTAssertEqual(Downloads.named("a", "nobody/knows"), "a")
    }
    func testWhatIsTypedBecomesAnAddressOrASearch() {
        XCTAssertEqual(address(from: " example.com/a "), "https://example.com/a")
        XCTAssertEqual(address(from: "http://example.com"), "http://example.com")
        XCTAssertEqual(address(from: "e ink & paper"), Search.chosen.url(for: "e ink & paper"))
        XCTAssertEqual(Search.duckduckgo.url(for: "e ink & paper"), "https://duckduckgo.com/?q=e%20ink%20%26%20paper")
        XCTAssertNil(address(from: "  "))
        for words in ["3.14", "what is node.js", "me@example.com", "javascript:alert(1)", "e.g."] {
            XCTAssertTrue(address(from: words)?.hasPrefix(Search.chosen.start) == true, words)
        }
    }
}
