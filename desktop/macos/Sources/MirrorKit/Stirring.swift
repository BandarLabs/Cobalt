/// When a page that is changing under its reader is read again.
///
/// Somebody types in it, an answer is being written out in it a word at a
/// time, a clock in it goes round. Each of those is a change to what the page
/// says, and following every one would have the reader's screen redrawn
/// several times a second. So a page is left until it has been still for a
/// moment. One that is never still is read now and then, and less often the
/// longer that goes on.
struct Stirring {
    /// How long a page has to have been still, in seconds. Longer than a
    /// clock is between two seconds, which would otherwise be still at each.
    static let still = 1.5
    /// How long one that is not still waits at first, and at most.
    static let first = 6.0
    static let most = 60.0

    /// The moment of the last change that has not been read, in seconds on
    /// whatever clock the engine goes by.
    private var last: Double?
    /// Times in a row it was read without having been still.
    private var restless = 0

    /// Something changed that has not been read.
    var isUnread: Bool { last != nil }

    mutating func heard(at moment: Double) { last = moment }

    /// Another page is up, and whatever was changing went with the last one.
    mutating func forget() { self = Stirring() }

    /// Whether to read the page now, when it was last read at `read`. Counted
    /// as read when so, and asked about again before long when not.
    mutating func isTime(now: Double, read: Double, least: Double) -> Bool {
        guard let last, now - read > least else { return false }
        if now - last >= Self.still {
            restless = 0
        } else if now - read >= min(Self.most, Self.first * Double(1 << restless)) {
            restless = min(restless + 1, 8)
        } else {
            return false
        }
        self.last = nil
        return true
    }
}
