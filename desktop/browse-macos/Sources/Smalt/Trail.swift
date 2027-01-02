import Foundation

/// The way somebody took through a tab: whole pages, and the steps that pages
/// made within themselves. Back and Forward go through both alike.
///
/// How it grows is the same in all windows, see desktop/smalt-host. Here is
/// only what it came to.
final class Trail {
    struct Stop: Equatable { var url: String, title = "" }
    /// What is to be done to go somewhere.
    enum Way: Equatable {
        case within(Int)
        case load(String)
    }
    private(set) var stops: [Stop] = []
    private(set) var at = 0
    private let number: UInt32
    private static var last: UInt32 = 0

    var here: Stop? { stops.indices.contains(at) ? stops[at] : nil }
    var canGoBack: Bool { at > 0 }
    var canGoForward: Bool { at + 1 < stops.count }

    /// Begins with what an earlier window had, of which nothing is loaded.
    init(_ url: String? = nil, title: String = "") {
        Self.last += 1
        number = Self.last
        if let url { does("from", url, title) }
    }
    deinit { _ = Shared.asks(Msg("t", number, ["end"])) }

    /// The way `by` steps on, if there is one.
    func step(_ by: Int) -> Way? { way(does("step", "\(by)")) }
    /// The page wants to go further than its own steps reach.
    func leave(_ left: Int) -> Way? { way(does("leave", "\(left)")) }
    func reload() -> String? {
        let (what, url) = does("reload")
        return what == "load" ? url : nil
    }
    /// Another page has been asked for, by the window or by the page itself.
    func begins(_ url: String, replaces: Bool) { does("begins", url, replaces ? "1" : "0") }
    /// It is there. Gives how far down it was when it was last left, if it is
    /// one that somebody went back to.
    @discardableResult
    func arrived(_ url: String, leaving top: Double) -> Double? {
        let (what, top) = does("arrived", url, "\(top)")
        return what == "top" ? Double(top) : nil
    }
    /// The page has another address, or has made or taken a step of its own.
    /// `passed` are the addresses of the steps between the last one and this.
    func moved(_ url: String, at now: Int, of all: Int, top: Double, passed: [String] = []) {
        does(["moved", url, "\(now)", "\(all)", "\(top)"] + passed)
    }
    func named(_ title: String) { does("named", title) }

    private func way(_ it: (what: String, value: String)) -> Way? {
        switch it.what {
        case "load": return .load(it.value)
        case "within": return Int(it.value).map(Way.within)
        default: return nil
        }
    }
    @discardableResult
    private func does(_ what: String...) -> (what: String, value: String) { does(what) }
    @discardableResult
    private func does(_ what: [String]) -> (what: String, value: String) {
        guard let m = Shared.asks(Msg("t", number, what)) else { return ("", "") }
        at = Int(m.number(2))
        stops = stride(from: 3, to: m.fields.count - 1, by: 2).map { Stop(url: m.text($0), title: m.text($0 + 1)) }
        return (m.text(0), m.text(1))
    }
}
