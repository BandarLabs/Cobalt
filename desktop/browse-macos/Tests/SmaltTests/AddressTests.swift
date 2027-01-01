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
    func testANameMayHaveAnythingBehindIt() {
        XCTAssertEqual(address(from: "example.org/a?ref=user@host"), "https://example.org/a?ref=user@host")
        XCTAssertEqual(address(from: "example.org?to=https://a.b/"), "https://example.org?to=https://a.b/")
        XCTAssertEqual(address(from: "user@example.org/a"), Search.chosen.url(for: "user@example.org/a"))
    }
    func testWhatIsNoAddressIsNotSentToASearch() {
        for t in ["https://", "http:///a", "view-source:https://", "https://?q", "file:///Users/me/a.pdf", "~/a.pdf", "/Users/me/my letter.txt"] { XCTAssertNil(address(from: t), t) }
        XCTAssertNotNil(address(from: "/shrug"))
    }
    private func found(_ typed: String, _ history: [Entry], _ bookmarks: [Entry] = []) -> [String] {
        Library.meant(by: typed, in: Library.Known.all(history, bookmarks)).map(\.url)
    }
    func testTheLikeliestOnesAreOfferedFirst() {
        let now = Date()
        func e(_ url: String, _ title: String = "", _ count: Int = 1, days: Double = 0) -> Entry { Entry(url: url, title: title, at: now - days * 86400, count: count) }
        let all = [e("https://a.example/news"), e("https://www.news.example/", "Daily", 9, days: 2), e("https://b.example/x", "Old NEWS", 1, days: 90), e("https://c.example/École", "ÉCOLE")]
        XCTAssertEqual(found("news", all), ["https://www.news.example/", "https://a.example/news", "https://b.example/x"])
        XCTAssertEqual(found("example news", all).count, 3)
        XCTAssertEqual(found("école", all), ["https://c.example/École"])
        XCTAssertEqual(found("nowhere", all), [])
        XCTAssertEqual(found("  ", all), [])
        // One that is marked too is there once, by either of its names.
        let mark = [e("https://b.example/x", "My favourite"), e("https://d.example/", "Other")]
        XCTAssertEqual(found("favourite", all, mark), ["https://b.example/x"])
        XCTAssertEqual(found("example/x", all, mark), ["https://b.example/x"])
        XCTAssertEqual(found("d.ex", all, mark), ["https://d.example/"])
        XCTAssertEqual(found("e", (0..<50).map { e("https://e\($0).example/") }).count, 7)
    }
    /// Every letter asks, so it must be done well before the next one.
    func testALongHistoryIsSearchedWhileOneTypes() {
        let history = (0..<20_000).map { Entry(url: "https://site\($0 % 900).example.com/page/\($0)", title: "Page \($0) of many", at: Date(), count: $0 % 7) }
        let marks = (0..<300).map { Entry(url: "https://site\($0).example.com/", title: "Mark", at: Date()) }
        func ms(_ what: () -> Void) -> Double {
            let from = DispatchTime.now().uptimeNanoseconds
            what()
            return Double(DispatchTime.now().uptimeNanoseconds - from) / 1e6
        }
        var all: [Library.Known] = []
        var line = String(format: "  taken apart in %.1f ms", ms { all = Library.Known.all(history, marks) })
        for t in ["a", "e", "site1", "site4 page 904", "noresult"] {
            let took = ms { _ = Library.meant(by: t, in: all) }
            line += String(format: ", %@ %.2f", t, took)
            XCTAssertLessThan(took, 500)
        }
        print(line)
    }
    func testNothingThatATestDoesIsWrittenIntoSomebodysLibrary() {
        let own = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].path
        XCTAssertFalse(Folder.base.path.hasPrefix(own))
    }
}
