import Foundation
import Testing
@testable import CobaltKit

struct DisplayLanguageTests {
    @Test("Format once after translating, even when a filename looks like a placeholder")
    func upload() {
        let language = DisplayLanguage { key in
            key == "{0} is too large to send here. Use {1} in Terminal for files over {2}."
                ? "{0} ist zu groß. Über {2} bitte {1} verwenden." : key
        }
        let message = Advice.uploadRefusal(name: "Test {1}.pdf", size: 3_000, limit: 2_000, language: language)
        #expect(message == "Test {1}.pdf ist zu groß. Über 2.0 KB bitte kobo send verwenden.")
    }

    @Test("Version numbers and commands stay unchanged when the advice changes language")
    func versions() {
        let language = DisplayLanguage { key in
            switch key {
            case "Run kobo update in Terminal, then reopen Cobalt.": "Ejecuta kobo update en Terminal y vuelve a abrir Cobalt."
            case "Unknown Cobalt version": "Versión de Cobalt desconocida"
            default: key
            }
        }
        let issue = VersionTrouble.contract(app: nil, kobo: "1.2.3")
        #expect(issue.detail(in: language) == "Versión de Cobalt desconocida · kobo 1.2.3. Ejecuta kobo update en Terminal y vuelve a abrir Cobalt.")
    }

    @Test("Time since the last transfer uses the selected language and its plural forms")
    func age() {
        let now = Date(timeIntervalSince1970: 10_000)
        let language = DisplayLanguage(locale: Locale(identifier: "pl"))
        #expect(Advice.age(since: 9_880, now: now, language: language).contains("2 minuty"))
        #expect(Advice.age(since: 9_700, now: now, language: language).contains("5 minut"))
    }
}
