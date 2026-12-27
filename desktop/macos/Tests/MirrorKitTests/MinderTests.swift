import Testing

@testable import MirrorKit

struct MinderTests {
    @Test func aProgramEndsWhenItIsToldTo() {
        #expect(Minding.isGone(after: .toldTo))
    }

    @Test func aProgramEndsWithTheOneThatStartedItHoweverThatWent() {
        #expect(Minding.isGone(after: .lineCut))
    }

    @Test func aProgramThatEndsByItselfLeavesNothingBehind() {
        #expect(Minding.isGone(after: .byItself))
    }
}
