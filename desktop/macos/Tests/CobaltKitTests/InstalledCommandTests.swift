import Foundation
import Testing
@testable import CobaltKit

@Suite("Which kobo command the window starts")
struct InstalledCommandTests {
    let home = URL(fileURLWithPath: "/Users/owner")
    let host = URL(fileURLWithPath: "/Users/owner/.local/share/kobo/hosts/0.3.56-stable/Cobalt.app")
    let applications = URL(fileURLWithPath: "/Applications/Cobalt.app")

    @Test("The app the installer keeps beside the command starts that command")
    func beside() {
        let command = InstalledCommand.locate(beside: host, environment: [:], home: home, exists: { _ in true }, read: { _ in nil })
        #expect(command.path == "/Users/owner/.local/share/kobo/hosts/0.3.56-stable/kobo")
    }

    @Test("The copy in Applications starts the command through the installer's launcher")
    func fromApplications() {
        let command = InstalledCommand.locate(beside: applications, environment: [:], home: home, exists: {
            $0.path == "/Users/owner/.local/share/kobo/launcher/kobo"
        }, read: { _ in nil })
        #expect(command.path == "/Users/owner/.local/share/kobo/launcher/kobo")
    }

    @Test("An installation the installer recorded is found from the Finder, whatever its folder")
    func recorded() {
        let command = InstalledCommand.locate(
            beside: applications,
            environment: [:],
            home: home,
            exists: { $0.path == "/Volumes/Data/kobo/launcher/kobo" },
            read: { $0.path == "/Users/owner/Library/Application Support/Cobalt/kobo-launcher" ? "/Volumes/Data/kobo/launcher/kobo\n" : nil }
        )
        #expect(command.path == "/Volumes/Data/kobo/launcher/kobo")
    }

    @Test("An installation kept where XDG_DATA_HOME says is found there")
    func dataHome() {
        let command = InstalledCommand.locate(
            beside: applications,
            environment: ["XDG_DATA_HOME": "/Users/owner/data"],
            home: home,
            exists: { $0.path == "/Users/owner/data/kobo/launcher/kobo" },
            read: { _ in nil }
        )
        #expect(command.path == "/Users/owner/data/kobo/launcher/kobo")
    }

    @Test("With no command anywhere the window names the one it looked for beside itself")
    func nowhere() {
        let command = InstalledCommand.locate(beside: applications, environment: [:], home: home, exists: { _ in false }, read: { _ in nil })
        #expect(command.path == "/Applications/kobo")
    }
}
