import XCTest
@testable import Smalt

final class LoginTests: XCTestCase {
    private func arrival(_ origin: String = "https://example.org", status: String = "200") -> Msg {
        Msg("D", 1, [origin + "/login", status, "0", "9", origin])
    }

    func testOnlyCommittedHTTPSDocumentsInOrdinaryWindows() throws {
        XCTAssertNil(LoginSite(arrival(), isPrivate: true))
        var article = arrival()
        article.fields[2] = Data("1".utf8)
        XCTAssertNil(LoginSite(article, isPrivate: false))
        XCTAssertNil(LoginSite(arrival(status: "0"), isPrivate: false))
        XCTAssertNil(LoginSite(arrival(status: "404"), isPrivate: false))
        XCTAssertNil(LoginSite(Msg("D", 1, ["https://example.org/", "200"]), isPrivate: false))
        for origin in ["http://example.org", "https://a@b", "https://example.org/path", "file:///tmp", "null"] {
            XCTAssertNil(LoginSite(arrival(origin), isPrivate: false))
        }
        let site = try XCTUnwrap(LoginSite(arrival(), isPrivate: false))
        XCTAssertTrue(site.accepts(Msg("$", 1, ["9", "https://example.org"])))
        for wrong in [["8", "https://example.org"], ["9", "https://example.org:8443"], ["9", "https://sub.example.org"]] {
            XCTAssertFalse(site.accepts(Msg("$", 1, wrong)))
        }
        let fill = site.fill(tab: 1, fields: ["2", "3"], account: "reader", password: Data("dummy".utf8))
        XCTAssertTrue(site.accepts(fill))
        XCTAssertEqual(fill.fields.count, 6)
        XCTAssertEqual(fill.text(4), "reader")
    }

    func testLocalKeychainWithDisposableAccounts() throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["SMALT_TEST_KEYCHAIN"] == "1",
                          "Opt in to test the macOS login Keychain with disposable items.")
        let origin = "https://" + UUID().uuidString.lowercased() + ".invalid"
        let store = LoginStore(origin: origin)
        let first = Data("test-one".utf8), second = Data("test-two".utf8)
        XCTAssertEqual(try store.accounts(), [])
        try store.save(first, for: "person", update: false)
        defer { try? store.delete("person"); try? store.delete("other") }
        try store.save(second, for: "other", update: false)
        XCTAssertEqual(try store.accounts(), ["other", "person"])
        XCTAssertThrowsError(try store.save(second, for: "person", update: false))
        XCTAssertTrue(try store.password(for: "person") == first)
        XCTAssertThrowsError(try LoginStore(origin: origin + ":8443").password(for: "person"))
        try store.save(second, for: "person", update: true)
        XCTAssertTrue(try store.password(for: "person") == second)
        try store.delete("person")
        XCTAssertThrowsError(try store.password(for: "person"))
        XCTAssertEqual(try store.accounts(), ["other"])
        try store.delete("other")
        XCTAssertEqual(try store.accounts(), [])
    }
}

import AppKit

/// No foreground window or real sign-in needed to exercise the native bar.
private final class LoginWindow: NSWindow {
    override var isKeyWindow: Bool { true }
}

extension LoginTests {
    @MainActor
    func testWhatWasSentIsOfferedToBeKeptOnlyOnceItWasRight() throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["SMALT_TEST_KEYCHAIN"] == "1", "Opt in to test the macOS login Keychain with disposable items.")
        _ = NSApplication.shared
        let window = LoginWindow(contentRect: NSRect(x: 0, y: 0, width: 960, height: 80), styleMask: .titled, backing: .buffered, defer: false)
        let bar = LoginBar()
        bar.window = window
        let controls = bar.controls()
        controls.forEach(bar.bar.addArrangedSubview)
        window.contentView = bar.bar
        bar.bar.isHidden = true
        let origin = "https://" + UUID().uuidString.lowercased() + ".invalid"
        let site = try XCTUnwrap(LoginSite(arrival(origin), isPrivate: false))
        let store = LoginStore(origin: origin)
        defer { bar.dismiss(); try? store.delete("test") }
        func rests(_ seconds: Double) { RunLoop.main.run(until: Date().addingTimeInterval(seconds)) }
        func waits(_ title: String) -> NSButton? {
            let limit = Date().addingTimeInterval(5)
            while bar.bar.isHidden && Date() < limit { rests(0.02) }
            return bar.bar.isHidden ? nil : controls.compactMap { $0 as? NSButton }.first { $0.title == title }
        }
        func hears(_ what: String...) { bar.hear(Msg("$", 1, ["9", origin] + what)) }

        // Nothing is asked while it may still be wrong, or if it was.
        bar.arrived(at: site, status: 200)
        hears("who", "test", "")
        hears("save", "", "wrong")
        rests(0.3)
        XCTAssertTrue(bar.bar.isHidden)
        hears("again", "", "")
        hears("gone", "", "")
        rests(0.3)
        XCTAssertTrue(bar.bar.isHidden)
        hears("save", "", "wrong")
        bar.arrived(at: nil, status: 401)
        rests(2.8)
        XCTAssertTrue(bar.bar.isHidden)

        // The page changes in place. The name is the one from the step before.
        bar.arrived(at: site, status: 200)
        hears("save", "", "dummy")
        hears("gone", "", "")
        XCTAssertNotNil(waits("Save Password"))
        XCTAssertEqual(try store.accounts(), [])
        waits("Save Password")?.performClick(nil)
        rests(0.6)
        XCTAssertEqual(try store.accounts(), ["test"])
        XCTAssertTrue(try store.password(for: "test") == Data("dummy".utf8))
        XCTAssertTrue(try LoginStore.all().contains(LoginStore.Login(origin: origin, account: "test")))

        // Another page comes, which does not ask again.
        hears("save", "test", "other")
        bar.arrived(at: nil, status: 200)
        XCTAssertNotNil(waits("Update Password"))
        bar.dismiss()

        // What there is to fill in goes with its page.
        bar.arrived(at: site, status: 200)
        hears("offer", "1", "0", "")
        XCTAssertNotNil(waits("Fill Username"))
        hears("offer", "1", "2", "")
        rests(0.3)
        XCTAssertNotNil(waits("Fill Password"))
        bar.site = nil
        XCTAssertTrue(bar.bar.isHidden)
    }

    func testTheNameOfTheFirstStepIsKnownForAWhileAndOnlyThere() {
        var named = Named()
        let now = Date()
        named.note("reader", at: "https://a.test", now: now)
        XCTAssertEqual(named.account(at: "https://a.test", now: now.addingTimeInterval(60)), "reader")
        XCTAssertNil(named.account(at: "https://b.test", now: now))
        XCTAssertNil(named.account(at: "https://a.test", now: now.addingTimeInterval(700)))
        XCTAssertEqual(LoginStore.Login(origin: "https://a.test:8443", account: "").host, "a.test:8443")
    }
}
