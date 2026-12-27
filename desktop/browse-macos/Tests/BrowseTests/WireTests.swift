import XCTest
@testable import Browse

final class WireTests: XCTestCase {
    func testAMessageComesOutAsItWentIn() {
        let m = Msg("w", 7, ["1", "", "ü"])
        XCTAssertEqual(Msg(body: m.bytes.dropFirst(4)), m)
    }
    func testLengthsThatLieAreRefused() {
        XCTAssertNil(Msg(body: Data([120, 0, 0, 0, 1, 0, 0, 0, 9, 1])))
        XCTAssertNil(Msg(body: Data([120, 0, 0])))
    }
    func testAPictureWhoseBytesDoNotFitItsSizeIsNotShown() {
        var m = Msg("F", 1, ["0", "10", "2", "2", "2"])
        m.fields.append(Data(count: 11))
        XCTAssertNil(Frame(m))
        m.fields[5] = Data(count: 12)
        XCTAssertNotNil(Frame(m))
    }
    func testWhatIsTypedBecomesAnAddressOrASearch() {
        XCTAssertEqual(address(from: " example.com/a "), "https://example.com/a")
        XCTAssertEqual(address(from: "http://example.com"), "http://example.com")
        XCTAssertEqual(address(from: "e ink & paper"), "https://duckduckgo.com/html/?q=e%20ink%20%26%20paper")
        XCTAssertEqual(address(from: "file:///etc/passwd"), "https://duckduckgo.com/html/?q=file:///etc/passwd")
        XCTAssertNil(address(from: "  "))
    }
}
