import AppKit

/// Whether something is a word, by the system's own dictionary.
enum Spelling {
    private static let lock = NSLock()
    private static var known: [String: Bool] = [:]

    static func knows(_ word: String) -> Bool {
        guard word.count > 1 else { return false }
        return lock.withLock {
            if let known = known[word] { return known }
            let wrong = NSSpellChecker.shared.checkSpelling(of: word, startingAt: 0)
            known[word] = wrong.location == NSNotFound
            return wrong.location == NSNotFound
        }
    }
}
