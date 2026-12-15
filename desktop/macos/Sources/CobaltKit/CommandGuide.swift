import Foundation

/// The matching CLI owns the command list. Each entry can have multiple
/// usages and wrapped descriptions, e.g. apps, queue and clip.
public struct CommandGuide: Identifiable, Equatable, Sendable {
    public var id: String
    public var summary: String

    public static func parse(_ help: String) -> [Self] {
        var entries: [Self] = []
        var current: Int?
        for raw in help.components(separatedBy: .newlines) {
            if raw == "Reading the output:" { break }
            guard raw.hasPrefix("  ") else { current = nil; continue }
            let line = raw.trimmingCharacters(in: .whitespaces)
            if raw.hasPrefix("   ") {
                if let current { entries[current].summary += " " + line }
                continue
            }
            guard let first = line.split(separator: " ").first,
                  first.first?.isLetter == true,
                  first.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-") }) else {
                current = nil
                continue
            }
            let name = String(first)
            if let index = entries.firstIndex(where: { $0.id == name }) {
                entries[index].summary += "\n" + line
                current = index
            } else {
                current = entries.count
                entries.append(Self(id: name, summary: line))
            }
        }
        return entries
    }

    public static func help(at executable: URL, for entry: Self? = nil) async throws -> String {
        try await Task.detached(priority: .userInitiated) {
            let process = Process()
            process.executableURL = executable
            process.arguments = (entry.map { [$0.id] } ?? []) + ["--help"]
            process.standardInput = FileHandle.nullDevice
            let output = Pipe()
            process.standardOutput = output
            process.standardError = output
            try process.run()
            let data = output.fileHandleForReading.readDataToEndOfFile()
            process.waitUntilExit()
            guard process.terminationStatus == 0 else { throw CocoaError(.fileReadUnknown) }
            return String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
        }.value
    }
}
