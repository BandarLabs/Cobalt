import CoreGraphics
import Testing

@testable import MirrorKit

struct VerdictTests {
    @Test func aWindowWithNothingToReadIsAskedAgainLessAndLessOften() {
        var verdict = Verdict()
        var asked: [Double] = []
        for second in 0..<300 where verdict.isOpen(now: Double(second)) {
            asked.append(Double(second))
            verdict.settle(.no, now: Double(second))
        }
        #expect(asked == [0, 2, 6, 14, 30, 62, 126, 190, 254])
    }

    @Test func aWindowWithSomethingToReadIsNotAskedAgain() {
        var verdict = Verdict()
        verdict.settle(.no, now: 0)
        verdict.settle(.yes, now: 2)
        #expect(!verdict.isOpen(now: 9000))
        #expect(verdict.reading == .yes)
    }
}

struct FramingTests {
    private let screen = CGRect(x: 1512, y: 982, width: 1512, height: 982)

    @Test func theEmptyScreenRoundAWindowIsLeftOut() {
        let window = CGRect(x: 1600, y: 1100, width: 900, height: 600)
        let area = Framing.area(of: [window], on: screen)
        #expect(area == CGRect(x: 1592, y: 1092, width: 916, height: 616))
    }

    @Test func aTallWindowIsShownWithTheScreenBesideIt() {
        let window = CGRect(x: 1520, y: 990, width: 500, height: 960)
        let area = Framing.area(of: [window], on: screen)
        #expect(area.contains(window))
        #expect(screen.contains(area))
        #expect(area.width >= area.height * 1.29)
    }

    @Test func windowsPartlyOffTheScreenAreCutAtItsEdge() {
        let windows = [
            CGRect(x: 1300, y: 900, width: 700, height: 700),
            CGRect(x: 2400, y: 1500, width: 900, height: 700),
        ]
        #expect(Framing.area(of: windows, on: screen) == screen)
        #expect(Framing.area(of: [], on: screen) == screen)
    }
}
