import XCTest
@testable import Smalt

final class TrailTests: XCTestCase {
    /// A trail through whole pages, each of them loaded.
    private func trail(_ urls: String...) -> Trail {
        var t = Trail()
        for u in urls {
            t.begins(u, replaces: false)
            t.arrived(u, leaving: 0)
        }
        return t
    }
    private func urls(_ t: Trail) -> [String] { t.stops.map(\.url) }

    func testBackGoesThroughTheStepsOfAPageAndThenLeavesIt() {
        var t = trail("a", "b")
        t.moved("b1", at: 1, of: 1, top: 30)
        t.moved("b2", at: 2, of: 2, top: 60)
        XCTAssertEqual(urls(t), ["a", "b", "b1", "b2"])
        XCTAssertEqual(t.step(-1), .within(-1))
        t.moved("b1", at: 1, of: 2, top: 0)
        XCTAssertEqual(t.here?.url, "b1")
        XCTAssertTrue(t.canGoForward)
        XCTAssertEqual(t.step(1), .within(1))
        XCTAssertEqual(t.step(-2), .load("a"))
        t.begins("a", replaces: false)
        t.arrived("a", leaving: 0)
        XCTAssertEqual([t.here?.url, t.canGoBack ? "back" : "", t.canGoForward ? "on" : ""], ["a", "", "on"])
        XCTAssertEqual(urls(t).count, 4)
    }
    func testStepsThatWereMadeAtOnceEachHaveTheirOwnAddress() {
        var t = trail("a")
        t.moved("a3", at: 3, of: 3, top: 0, passed: ["a1", "a2"])
        XCTAssertEqual(urls(t), ["a", "a1", "a2", "a3"])
        t.moved("a1", at: 1, of: 3, top: 0)
        // Three new ones from the first on end the two that lay ahead.
        t.moved("c", at: 4, of: 4, top: 0, passed: ["x", "b"])
        XCTAssertEqual(urls(t), ["a", "a1", "x", "b", "c"])
    }
    func testAStepOfAPageEndsWhatLayAhead() {
        var t = trail("a", "b")
        _ = t.step(-1)
        t.begins("a", replaces: false)
        t.arrived("a", leaving: 0)
        t.moved("a1", at: 1, of: 1, top: 0)
        XCTAssertEqual(urls(t), ["a", "a1"])
        t.moved("a", at: 0, of: 1, top: 0)
        XCTAssertEqual(t.step(1), .within(1))
        t.moved("a1", at: 1, of: 1, top: 0)
        XCTAssertEqual(urls(t), ["a", "a1"])
        t.moved("a", at: 0, of: 1, top: 0)
        t.moved("other", at: 1, of: 1, top: 0)
        XCTAssertEqual(urls(t), ["a", "other"])
    }
    func testAnAddressThatIsOnlyReplacedIsNoStep() {
        var t = trail("a")
        t.moved("a?x", at: 0, of: 0, top: 0)
        XCTAssertEqual(urls(t), ["a?x"])
        t.begins("b", replaces: true)
        t.arrived("b", leaving: 0)
        XCTAssertEqual(urls(t), ["b"])
        XCTAssertFalse(t.canGoBack)
    }
    func testWhoeverGoesBackIsWhereHeWas() {
        var t = trail("a")
        t.begins("b", replaces: false)
        XCTAssertNil(t.arrived("b", leaving: 740))
        _ = t.step(-1)
        t.begins("a", replaces: false)
        XCTAssertEqual(t.arrived("a", leaving: 5), 740)
        XCTAssertEqual(t.reload(), "a")
        t.begins("a", replaces: false)
        XCTAssertEqual(t.arrived("a", leaving: 90), 90)
        XCTAssertEqual(urls(t), ["a", "b"])
    }
    func testGoingBackThatComesToNothingLeavesTheListAsItWas() {
        var t = trail("a", "b", "c")
        _ = t.step(-1)
        // Another address is typed before that one has come.
        t.begins("b", replaces: false)
        t.begins("d", replaces: false)
        t.arrived("d", leaving: 0)
        XCTAssertEqual(urls(t), ["a", "b", "c", "d"])
        XCTAssertEqual(t.step(-1), .load("c"))
    }
    func testNewStepsThatEndWhereOldOnesDidReplaceThoseBetween() {
        var t = trail("a")
        t.moved("b", at: 1, of: 1, top: 0)
        t.moved("c", at: 2, of: 2, top: 0)
        t.moved("a", at: 0, of: 2, top: 0)
        // Both were made before the window looked again.
        t.moved("c", at: 2, of: 2, top: 0, passed: ["d"])
        XCTAssertEqual(urls(t), ["a", "d", "c"])
        // Going back and forward over them is no new way.
        t.moved("a", at: 0, of: 2, top: 0)
        t.moved("c", at: 2, of: 2, top: 0, passed: ["d"])
        XCTAssertEqual(urls(t), ["a", "d", "c"])
        XCTAssertEqual(t.step(-1), .within(-1))
    }
    func testAPageThatWantsToLeaveGoesOnFromItsOwnSteps() {
        var t = trail("a", "b")
        t.moved("b1", at: 1, of: 1, top: 0)
        XCTAssertEqual(t.leave(-1), .load("a"))
        XCTAssertNil(t.leave(1))
        XCTAssertNil(t.leave(-5))
    }
    func testWhatAnEarlierWindowHadIsLoadedAnew() {
        var t = Trail("a", title: "A")
        XCTAssertEqual(t.reload(), "a")
        t.begins("a", replaces: false)
        t.arrived("a", leaving: 0)
        XCTAssertEqual(urls(t), ["a"])
    }
    func testAFileGetsANameThatStaysInItsFolder() {
        XCTAssertEqual(Downloads.safe("../../.zshrc"), "_.._.zshrc")
        XCTAssertEqual(Downloads.safe(".."), "Download")
        XCTAssertEqual(Downloads.safe("a\u{202E}gpj.exe"), "a_gpj.exe")
        XCTAssertEqual(Downloads.safe(""), "Download")
        XCTAssertLessThan(Downloads.safe(String(repeating: "é", count: 500) + ".pdf").utf8.count, 200)
        XCTAssertTrue(Downloads.safe(String(repeating: "é", count: 500) + ".pdf").hasSuffix(".pdf"))
    }
}
