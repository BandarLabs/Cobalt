import Foundation
import Testing
@testable import CobaltKit

@Suite("One Cobalt window per user")
struct WindowClaimTests {
    @Test("A launch sees the other process and can take over when it exits")
    func takeOver() throws {
        let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: file) }

        // A second descriptor in this process would share its POSIX lock.
        // Use another process and wait for it to signal that it owns the lock.
        let holder = Process()
        let ready = Pipe()
        let input = Pipe()
        holder.executableURL = URL(fileURLWithPath: "/usr/bin/lockf")
        holder.arguments = ["-k", file.path, "/bin/sh", "-c", "echo ready; read answer"]
        holder.standardInput = input
        holder.standardOutput = ready
        try holder.run()
        defer { if holder.isRunning { holder.terminate() } }
        try #require(ready.fileHandleForReading.availableData == Data("ready\n".utf8))

        let launch = try WindowClaim(file: file)
        let owner = try launch.acquire()
        #expect(owner != nil)
        input.fileHandleForWriting.write(Data("quit\n".utf8))
        holder.waitUntilExit()
        #expect(try launch.acquire() == nil)
    }

    @Test("A stale file cannot prevent launch")
    func stale() throws {
        let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: file) }
        try Data("12345".utf8).write(to: file)
        let launch = try WindowClaim(file: file)
        #expect(try launch.acquire() == nil)
    }
}
