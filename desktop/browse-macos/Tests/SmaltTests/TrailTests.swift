import XCTest
@testable import Smalt

/// That the window is told what came of it. What does come of it is tested in
/// desktop/smalt-host.
final class TrailTests: XCTestCase {
    /// A trail through whole pages, each of them loaded.
    private func trail(_ urls: String...) -> Trail {
        let t = Trail()
        for u in urls {
            t.begins(u, replaces: false)
            t.arrived(u, leaving: 0)
        }
        return t
    }
    private func urls(_ t: Trail) -> [String] { t.stops.map(\.url) }

    func testBackGoesThroughTheStepsOfAPageAndThenLeavesIt() {
        let t = trail("a", "b")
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
        let t = trail("a")
        t.moved("a3", at: 3, of: 3, top: 0, passed: ["a1", "a2"])
        XCTAssertEqual(urls(t), ["a", "a1", "a2", "a3"])
        t.moved("a1", at: 1, of: 3, top: 0)
        // Three new ones from the first on end the two that lay ahead.
        t.moved("c", at: 4, of: 4, top: 0, passed: ["x", "b"])
        XCTAssertEqual(urls(t), ["a", "a1", "x", "b", "c"])
    }
    func testWhoeverGoesBackIsWhereHeWas() {
        let t = trail("a")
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
    func testAPageThatWantsToLeaveGoesOnFromItsOwnSteps() {
        let t = trail("a", "b")
        t.moved("b1", at: 1, of: 1, top: 0)
        XCTAssertEqual(t.leave(-1), .load("a"))
        XCTAssertNil(t.leave(1))
        XCTAssertNil(t.leave(-5))
    }
    func testWhatAnEarlierWindowHadIsLoadedAnew() {
        let t = Trail("a", title: "A")
        XCTAssertEqual(t.reload(), "a")
        t.begins("a", replaces: false)
        t.arrived("a", leaving: 0)
        XCTAssertEqual(urls(t), ["a"])
    }
    func testAFileGetsANameThatStaysInItsFolder() {
        XCTAssertEqual(Downloads.safe("../../.zshrc"), "_.._.zshrc")
        XCTAssertEqual(Downloads.safe(""), "Download")
    }
}
