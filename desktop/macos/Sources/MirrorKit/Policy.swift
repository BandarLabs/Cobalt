import CoreGraphics
import Foundation

/// A window as it stands on the screen.
public struct Standing: Equatable, Sendable {
    public var id: UInt32
    public var pid: Int32
    public var app: String
    public var title: String
    public var frame: CGRect
    /// How much of the screen shows this window and nothing over it.
    public var share: Double

    public init(
        id: UInt32, pid: Int32, app: String, title: String, frame: CGRect, share: Double
    ) {
        self.id = id
        self.pid = pid
        self.app = app
        self.title = title
        self.frame = frame
        self.share = share
    }
}

/// What the reader should be showing.
public enum Target: Equatable, Sendable {
    /// Nothing worth changing the page for.
    case nothing
    case desktop
    case window(UInt32)
}

/// Chooses between the desktop and one thing on it.
///
/// With several things on the screen nobody can say which one is being read,
/// so the reader shows all of them. Choosing one is a click in it, the same
/// click that would be made to scroll it. A window that has the screen to
/// itself needs no click.
public enum Policy {
    /// The least of the screen a window shows before it counts as one of the
    /// things on it. Below this are the edge of a window behind another, and
    /// palettes.
    static let least = 0.06

    /// How much of the screen makes a window the only thing on it, whatever
    /// shows round its edges.
    static let whole = 0.72

    /// `windows` run from front to back. `chosen` is the window last clicked
    /// or switched to here. `picked` is one picked on the reader, which is
    /// shown wherever it stands: picking something there is no reason to move
    /// the windows about here.
    public static func target(
        _ windows: [Standing], chosen: UInt32?, picked: UInt32? = nil,
        reading: (Standing) -> Reading
    ) -> Target {
        if let picked, windows.contains(where: { $0.id == picked }) { return .window(picked) }
        let counted = windows.filter { $0.share >= least }
        guard let front = counted.first else { return .nothing }
        let alone = counted.count == 1 || front.share >= whole
        guard alone || chosen == front.id else { return .desktop }
        return reading(front) == .yes ? .window(front.id) : .desktop
    }
}

/// The window a link pressed on the reader opens in.
///
/// It is nearly always the one the link was in, and which one it is shows by
/// its name changing. A browser may be set to open a window of its own for a
/// link, or keep to another it has, and a link in a letter opens in a browser
/// the letter was not in.
struct Awaited {
    /// The windows there were and their names, when the link was pressed.
    var names: [UInt32: String]
    /// The one the link was in.
    var from: UInt32?

    func opened(in windows: [Standing], isBrowser: (Standing) -> Bool) -> UInt32? {
        let changed = windows.filter { names[$0.id] != $0.title && isBrowser($0) }
        return (changed.first { $0.id == from } ?? changed.first)?.id
    }
}

/// Shares of the screen, from windows listed front to back.
public enum Occlusion {
    /// Counts points rather than cutting rectangles: a few hundred of them
    /// place a window's share to within a hundredth or so, and windows
    /// overlapping in any arrangement are no harder than one.
    public static func shares(_ frames: [CGRect], in screen: CGRect) -> [Double] {
        var seen = [Int](repeating: 0, count: frames.count)
        let across = 40
        let down = 25
        for row in 0..<down {
            for column in 0..<across {
                let point = CGPoint(
                    x: screen.minX + (Double(column) + 0.5) * screen.width / Double(across),
                    y: screen.minY + (Double(row) + 0.5) * screen.height / Double(down))
                if let top = frames.firstIndex(where: { $0.contains(point) }) { seen[top] += 1 }
            }
        }
        return seen.map { Double($0) / Double(across * down) }
    }
}

/// The part of a screen a picture of the desktop is of.
public enum Framing {
    /// The windows, with a little room round them. The empty screen beside a
    /// window says nothing, and leaving it out draws the window larger.
    ///
    /// It is never much taller than it is wide: the list of what can be read
    /// goes under it.
    public static func area(of windows: [CGRect], on screen: CGRect) -> CGRect {
        let shown = windows.map { $0.intersection(screen) }.filter { !$0.isNull && !$0.isEmpty }
        guard let first = shown.first else { return screen }
        var area = shown.dropFirst().reduce(first) { $0.union($1) }
            .insetBy(dx: -8, dy: -8).intersection(screen)
        let wanted = min(area.height * 1.3, screen.width)
        if area.width < wanted {
            let left = area.midX - wanted / 2
            area.origin.x = min(max(left, screen.minX), screen.maxX - wanted)
            area.size.width = wanted
        }
        return area.integral.intersection(screen)
    }
}

/// Whether there is something to read in a window on the desktop.
///
/// Asking means reading some of it, so an answer is kept. One that found
/// nothing is not kept for good: the window may only have been opened, with
/// its page still on the way. It is asked about again, less often each time.
struct Verdict {
    private(set) var reading = Reading.no
    /// What the page calls itself. A browser cuts the middle out of a long
    /// name before it puts it on a window.
    var title = ""
    private var asked: Double?
    private var misses = 0

    func isOpen(now: Double) -> Bool {
        guard let asked else { return true }
        return reading == .no && now - asked >= Double(min(64, 1 << misses))
    }

    mutating func settle(_ found: Reading, now: Double) {
        reading = found
        asked = now
        misses = min(misses + 1, 6)
    }
}
