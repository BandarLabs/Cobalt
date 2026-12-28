import Foundation

/// The way somebody took through a tab: whole pages, and the steps that pages
/// made within themselves. Back and Forward go through both alike.
struct Trail {
    struct Stop: Equatable {
        var url: String
        var title = ""
        /// How far down it was when it was left.
        var top = 0.0
        /// Which loaded page this step was made in. Only that one can go back
        /// to it by itself.
        fileprivate(set) var page = 0
    }
    /// What is to be done to go somewhere.
    enum Way: Equatable {
        case within(Int)
        case load(String)
    }
    /// What becomes of the list when the page that was asked for arrives.
    private enum Plan: Equatable { case add, replace, stop(Int) }

    private(set) var stops: [Stop] = []
    private(set) var at = -1
    /// Where the first step of the page that is loaded stands in the list.
    private var base = 0
    /// Which of its own steps the page is at, and how many it has.
    private var inner = (at: 0, all: 0)
    private var pages = 0
    /// What the window itself has asked for last.
    private var wish: (url: String, plan: Plan)?
    private var plan = Plan.add
    private static let most = 500

    var here: Stop? { stops.indices.contains(at) ? stops[at] : nil }
    var canGoBack: Bool { at > 0 }
    var canGoForward: Bool { at + 1 < stops.count }

    /// Begins with what an earlier window had, of which nothing is loaded.
    init(_ url: String? = nil, title: String = "") {
        guard let url else { return }
        stops = [Stop(url: url, title: title)]
        at = 0
    }

    /// The way `by` steps on, if there is one.
    mutating func step(_ by: Int) -> Way? {
        let to = at + by
        guard by != 0, stops.indices.contains(to) else { return nil }
        if pages > 0, stops[to].page == pages, to >= base, to <= base + inner.all { return .within(by) }
        wish = (stops[to].url, .stop(to))
        return .load(stops[to].url)
    }
    /// The page wants to go further than its own steps reach.
    mutating func leave(_ left: Int) -> Way? {
        step((left < 0 ? base : base + inner.all) + left - at)
    }
    mutating func reload() -> String? {
        guard let here else { return nil }
        wish = (here.url, .replace)
        return here.url
    }

    /// Another page has been asked for, by the window or by the page itself.
    mutating func begins(_ url: String, replaces: Bool) {
        if let w = wish, w.url == url { plan = w.plan } else { plan = replaces ? .replace : .add }
        wish = nil
    }
    /// It is there. Gives how far down it was when it was last left, if it is
    /// one that somebody went back to.
    @discardableResult
    mutating func arrived(_ url: String, leaving top: Double) -> Double? {
        if stops.indices.contains(at), pages > 0 { stops[at].top = top }
        pages += 1
        inner = (0, 0)
        var restored: Double?
        switch plan {
        case .stop(let to) where stops.indices.contains(to):
            at = to
            restored = stops[to].top
        case .replace where stops.indices.contains(at):
            restored = stops[at].url == url ? stops[at].top : nil
        default:
            stops = Array(stops.prefix(at + 1).suffix(Self.most)) + [Stop(url: url)]
            at = stops.count - 1
        }
        plan = .add
        (stops[at].url, stops[at].page) = (url, pages)
        base = at
        return restored
    }
    /// The page has another address, or has made or taken a step of its own.
    /// `passed` are the addresses of the steps between the last one and this.
    mutating func moved(_ url: String, at now: Int, of all: Int, top: Double, passed: [String] = []) {
        guard stops.indices.contains(at), now >= 0, now <= all, pages > 0 else { return }
        let to = base + now
        if now != inner.at { stops[at].top = top }
        // A step that is new ends what lay ahead. Going forward to the last
        // one that there is looks the same but for the addresses on the way.
        let isKnown = stops.indices.contains(to) && stops[to].page == pages
        let way = base + inner.at + 1
        let isSameWay = passed.enumerated().allSatisfy { n, url in stops.indices.contains(way + n) && stops[way + n].url == url }
        let isNew = now == all && now > inner.at && !(isKnown && stops[to].url == url && all == inner.all && isSameWay)
        if isNew || to >= stops.count {
            let from = base + inner.at + 1
            stops = Array(stops.prefix(min(to, from, stops.count)))
            while stops.count <= to {
                let n = stops.count - from
                stops.append(Stop(url: passed.indices.contains(n) ? passed[n] : url, page: pages))
            }
        }
        at = to
        stops[at].url = url
        stops[at].page = pages
        inner = (now, all)
    }
    mutating func named(_ title: String) {
        if stops.indices.contains(at) { stops[at].title = title }
    }
}
