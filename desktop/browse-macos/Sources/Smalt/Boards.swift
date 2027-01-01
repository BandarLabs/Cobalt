import Foundation

/// Memory that the pages write and this window reads, as in
/// engine/src/board.rs. A tile lies there, and only where it does comes through
/// the pipe. All of this is for the one thread that listens.
final class Boards {
    private struct Board {
        let tab: UInt32
        let at: UnsafeMutableRawPointer
        let size: Int
    }
    private var all: [Int: Board] = [:]
    private let answer: (Msg) -> Void
    init(answer: @escaping (Msg) -> Void) { self.answer = answer }
    deinit { all.values.forEach { munmap($0.at, $0.size) } }

    /// Swift has no name for it, as it takes more after these if it is to make
    /// one.
    private static let open: (@convention(c) (UnsafePointer<CChar>, Int32) -> Int32)? =
        dlsym(UnsafeMutableRawPointer(bitPattern: -2), "shm_open").map { unsafeBitCast($0, to: (@convention(c) (UnsafePointer<CChar>, Int32) -> Int32).self) }
    static var canRead: Bool { open != nil }

    /// What the broker says of them.
    func hears(_ m: Msg) {
        guard let number = Int(m.text(1)) else { return }
        switch m.text(0) {
        case "new":
            guard let size = Int(m.text(2)), (1...(64 << 20)).contains(size), let board = Self.board(m.text(3), size, m.tab) else { return }
            all[number] = board
            answer(Msg("_", m.tab, ["yes", "\(number)"]))
        case "gone":
            if let b = all.removeValue(forKey: number) { munmap(b.at, b.size) }
        default: break
        }
    }
    private static func board(_ name: String, _ size: Int, _ tab: UInt32) -> Board? {
        guard let file = open?(name, O_RDONLY), file >= 0 else { return nil }
        defer { close(file) }
        var about = stat()
        // To read behind its end would end this program.
        guard fstat(file, &about) == 0, about.st_size >= size,
              let at = mmap(nil, size, PROT_READ, MAP_SHARED, file, 0), at != MAP_FAILED else { return nil }
        return Board(tab: tab, at: at, size: size)
    }
    /// Has somebody read the pixels of a tile that lies on one of them, and its
    /// page write there again. They may not be kept. A tab gets at its own only.
    func read<T>(_ m: Msg, _ how: (Data) -> T?) -> T? {
        let n = m.text(9).split(separator: " ").compactMap { Int($0) }
        guard n.count == 4, let b = all[n[0]], b.tab == m.tab else { return nil }
        defer { answer(Msg("_", m.tab, ["free", "\(n[0])", "\(n[1])"])) }
        guard n[2] >= 0, n[3] > 0, n[2] <= b.size, n[3] <= b.size - n[2] else { return nil }
        return how(Data(bytesNoCopy: b.at + n[2], count: n[3], deallocator: .none))
    }
}
