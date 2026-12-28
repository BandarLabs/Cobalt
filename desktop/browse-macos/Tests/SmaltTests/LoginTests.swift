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
        XCTAssertTrue(site.accepts(Msg("@", 1, ["9", "https://example.org"])))
        for wrong in [["8", "https://example.org"], ["9", "https://example.org:8443"], ["9", "https://sub.example.org"]] {
            XCTAssertFalse(site.accepts(Msg("@", 1, wrong)))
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
    func testSavePromptSurvivesRedirectButFillDoesNot() throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["SMALT_TEST_KEYCHAIN"] == "1")
        _ = NSApplication.shared
        let window = LoginWindow(contentRect: NSRect(x: 0, y: 0, width: 960, height: 80),
                                 styleMask: .titled, backing: .buffered, defer: false)
        let bar = LoginBar()
        bar.window = window
        let controls = bar.controls()
        controls.forEach(bar.bar.addArrangedSubview)
        window.contentView = bar.bar
        let origin = "https://" + UUID().uuidString.lowercased() + ".invalid"
        let site = try XCTUnwrap(LoginSite(arrival(origin), isPrivate: false))
        let store = LoginStore(origin: origin)
        defer { bar.dismiss(); try? store.delete("test") }
        func waitForBar(_ title: String) throws -> NSButton {
            let limit = Date().addingTimeInterval(4)
            while bar.bar.isHidden && Date() < limit { RunLoop.main.run(until: Date().addingTimeInterval(0.02)) }
            XCTAssertFalse(bar.bar.isHidden)
            return try XCTUnwrap(controls.compactMap { $0 as? NSButton }.first { $0.title == title })
        }

        bar.site = site
        let submit = Msg("@", 1, ["9", origin, "save", "test", "dummy"])
        bar.hear(submit)
        bar.site = nil
        let save = try waitForBar("Save Password")
        XCTAssertEqual(try store.accounts(), [])
        let saved = expectation(description: "Save finished")
        bar.notice = { _ in saved.fulfill() }
        save.performClick(nil)
        wait(for: [saved], timeout: 5)
        XCTAssertTrue(try store.password(for: "test") == Data("dummy".utf8))

        bar.site = site
        bar.hear(submit)
        _ = try waitForBar("Update Password")
        bar.dismiss()
        bar.hear(Msg("@", 1, ["9", origin, "offer", "1", "2"]))
        _ = try waitForBar("Fill Password")
        bar.site = nil
        XCTAssertTrue(bar.bar.isHidden)
    }
}
