import XCTest
@testable import Smalt

final class AddressTests: XCTestCase {
    private func been(_ all: String...) -> [Entry] { all.map { Entry(url: $0, title: "", at: Date()) } }

    func testTheRestOfAKnownNameIsOffered() {
        let all = been("https://www.example.com/a/b?q=1", "https://news.example.org/")
        XCTAssertEqual(Library.rest(of: "exa", all), "mple.com")
        XCTAssertEqual(Library.rest(of: "EXA", all), "mple.com")
        XCTAssertEqual(Library.rest(of: "www.e", all), "xample.com")
        XCTAssertEqual(Library.rest(of: "example.com/a", all), "/b")
        XCTAssertEqual(Library.rest(of: "ne", all), "ws.example.org")
    }
    func testNothingIsOfferedWhereItWouldBeInTheWay() {
        let all = been("https://www.example.com/")
        XCTAssertNil(Library.rest(of: "", all))
        XCTAssertNil(Library.rest(of: "ample", all))
        XCTAssertNil(Library.rest(of: "example of", all))
        XCTAssertNil(Library.rest(of: "example.com", all))
    }
    func testWhatIsTypedIsAnAddressOrASearch() {
        XCTAssertEqual(address(from: " example.com/a "), "https://example.com/a")
        XCTAssertEqual(address(from: "what is a kobo"), Search.chosen.url(for: "what is a kobo"))
        XCTAssertEqual(address(from: "3.14"), Search.chosen.url(for: "3.14"))
        XCTAssertNil(address(from: "  "))
    }
    /// Every letter asks, so it must be done well before the next one.
    func testALongHistoryIsSearchedWhileOneTypes() {
        Library.history.all = (0..<20_000).map { Entry(url: "https://site\($0 % 900).example.com/page/\($0)", title: "Page \($0) of many", at: Date(), count: $0 % 7) }
        Library.bookmarks.all = (0..<300).map { Entry(url: "https://site\($0).example.com/", title: "Mark", at: Date()) }
        let from = Date()
        XCTAssertEqual(Library.meant(by: "site1").count, 7)
        let took = Date().timeIntervalSince(from)
        print("  \(Int(took * 1000)) ms for 20000 pages")
        XCTAssertLessThan(took, 1)
        (Library.history.all, Library.bookmarks.all) = ([], [])
    }
}
