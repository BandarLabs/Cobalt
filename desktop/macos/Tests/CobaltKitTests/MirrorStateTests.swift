import Foundation
import Testing

@testable import CobaltKit

struct MirrorStateTests {
    private func reading() -> MirrorState {
        var state = MirrorState()
        state.on = true
        state.open = true
        state.title = "Common kingfisher"
        state.source = "en.wikipedia.org"
        return state
    }

    @Test func theLineSaysWhatIsOnTheKoboOrWhatItIsWaitingFor() {
        var state = MirrorState()
        #expect(state.line == "Off")
        state.on = true
        #expect(state.line == "Open Mirror on your Kobo")
        state.open = true
        #expect(state.line == "Nothing to show yet")
        #expect(reading().line == "Common kingfisher · en.wikipedia.org")
        state = reading()
        state.mayRead = false
        #expect(state.line == "Waiting for permission to read windows")
    }

    @Test func aSourceThatOnlyRepeatsTheTitleIsNotSaidTwice() {
        var state = reading()
        state.source = state.title
        #expect(state.line == "Common kingfisher")
    }

    @Test func theOcrModelSaysWhatItTakesAndHowFarItHasCome() {
        var model = OcrModel(here: false, percent: 0, megabytes: 658)
        #expect(model.line(fetching: false) == "Reads scanned pages, formulas and tables. 658 MB.")
        model.percent = 43
        #expect(model.line(fetching: true) == "Downloading, 43%")
        model.percent = 100
        #expect(model.line(fetching: true) == "Checking the download")
        model.here = true
        #expect(model.line(fetching: false) == "Uses 658 MB on this Mac.")
    }

    @Test func onlyAPageThatIsUpCanBeKept() {
        #expect(reading().canHold)
        var away = reading()
        away.open = false
        #expect(!away.canHold)
        #expect(!MirrorState().canHold)
    }

    @Test func theDesktopIsNoAppsToRefuse() {
        var state = reading()
        #expect(!state.canRefuse)
        state.program = "com.apple.Safari"
        state.programName = "Safari"
        #expect(state.canRefuse)
    }

    @Test func theChoicesAreTheSameForTheWindowAndForTerminal() throws {
        let name = "cobalt-mirror-tests-\(UUID().uuidString)"
        let one = try #require(UserDefaults(suiteName: name))
        defer { one.removePersistentDomain(forName: name) }
        MirrorChoices(one).on = true
        MirrorChoices(one).never = ["com.apple.mail", "com.apple.mail", "com.apple.MobileSMS"]
        let other = MirrorChoices(try #require(UserDefaults(suiteName: name)))
        #expect(other.on)
        #expect(other.never == ["com.apple.MobileSMS", "com.apple.mail"])
    }
}
