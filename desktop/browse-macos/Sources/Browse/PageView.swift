import AppKit

/// Shows a page and passes on the mouse and the keys.
///
/// The page is there in tiles, some screens ahead of what is seen. The system
/// scrolls them as it does everything else on the Mac, and the page is told
/// afterwards where it stands. So it moves also while a script is busy.
final class PageView: NSView {
    var send: (Character, [String]) -> Void = { _, _ in }
    private let scroll = PageScroll()
    private let sheet = Sheet()
    private(set) var plan: Plan?
    private var sheets: [Int: SheetLayer] = [:]
    private var tiles: [Tile.Place: Tile] = [:]
    /// Those that belong to a plan that has not come yet.
    private var next: [Tile] = []
    private var bytes = 0
    /// What is shown is still the page before.
    private var isPast = true
    /// The top of what the page takes for its window, in its own pixels.
    private(set) var top = 0.0
    private var marks: [CALayer] = []
    private var cursor = NSCursor.arrow

    /// Bytes for the tiles of a page in front and of one behind others.
    private static let room = [160 << 20, 40 << 20]
    var isInFront = true { didSet { if isInFront != oldValue { tell(now: true) } } }

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        scroll.owner = self
        scroll.documentView = sheet
        addSubview(scroll)
        for name in [NSView.boundsDidChangeNotification, NSView.frameDidChangeNotification] {
            NotificationCenter.default.addObserver(forName: name, object: scroll.contentView, queue: nil) { [weak self] n in
                n.name == NSView.boundsDidChangeNotification ? self?.moved() : self?.sized()
            }
        }
        scroll.contentView.postsBoundsChangedNotifications = true
        scroll.contentView.postsFrameChangedNotifications = true
    }
    required init?(coder: NSCoder) { fatalError() }

    override var isFlipped: Bool { true }
    override var acceptsFirstResponder: Bool { true }
    override func layout() {
        super.layout()
        scroll.frame = bounds
    }

    // ---- What the page sends ----

    /// Another page has come. What is there stays until that one is painted.
    func isOther() {
        isPast = true
        next = []
        tellSize()
    }
    func take(_ t: Tile) {
        if !isPast, let plan, t.plan == plan.number {
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            put(t)
            CATransaction.commit()
        } else if next.count < 2000 {
            next.append(t)
        }
    }
    func take(_ p: Plan) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        if isPast { Array(tiles.keys).forEach(drop) }
        let was = isPast ? 0 : top
        isPast = false
        plan = p
        order(p)
        p.gone.forEach(drop)
        for place in tiles.keys where sheets[place.sheet] == nil { drop(place) }
        next.filter { $0.plan == p.number }.forEach(put)
        next = []
        layer?.backgroundColor = p.ground
        sheet.layer?.backgroundColor = p.ground
        scroll.backgroundColor = NSColor(cgColor: p.ground) ?? .white
        // The tiles keep their size if the page is only painted more finely.
        for (place, t) in tiles { sheets[place.sheet]?.tiles[place.row]?.frame = frame(of: t) }
        let clip = scroll.contentView
        let size = NSSize(width: scroll.contentSize.width, height: max(p.high * unit, scroll.contentSize.height))
        isPlacing = true
        if sheet.frame.size != size { sheet.setFrameSize(size) }
        var to = was
        switch p.go {
        case .to(let y): to = y
        case .by(let y): to += y
        case nil: break
        }
        // What is enlarged by hand is seen from further down than its top.
        let more = p.go == nil && was == top ? clip.bounds.minY - layoutTop : 0
        let y = min(max(to * unit, 0), max(size.height - layoutHigh, 0))
        layoutTop = y
        if abs(clip.bounds.minY - y - more) > 0.01, !isBeyond || p.go != nil {
            clip.scroll(to: NSPoint(x: clip.bounds.minX, y: y + more))
            scroll.reflectScrolledClipView(clip)
        }
        isPlacing = false
        mark(p.marks)
        moved()
        wheelIsFree()
    }
    func take(gone: [Tile.Place]) { gone.forEach(drop) }

    private func put(_ t: Tile) {
        guard let s = sheets[t.place.sheet] else { return }
        // A page says less than this. One that does not is not to be trusted.
        guard bytes + t.bytes - (tiles[t.place]?.bytes ?? 0) < 400 << 20 else { return }
        bytes += t.bytes - (tiles[t.place]?.bytes ?? 0)
        tiles[t.place] = t
        let l = s.tiles[t.place.row] ?? {
            let l = CALayer()
            l.anchorPoint = .zero
            l.contentsGravity = .resize
            // Or fine lines would be seen where they meet.
            l.edgeAntialiasingMask = []
            s.addSublayer(l)
            s.tiles[t.place.row] = l
            return l
        }()
        l.frame = frame(of: t)
        l.isOpaque = t.isOpaque
        l.contents = t.surface
        l.backgroundColor = t.color
    }
    private func drop(_ p: Tile.Place) {
        guard let t = tiles.removeValue(forKey: p) else { return }
        bytes -= t.bytes
        sheets[p.sheet]?.tiles.removeValue(forKey: p.row)?.removeFromSuperlayer()
    }
    private func order(_ p: Plan) {
        var left = sheets
        sheets = [:]
        for (n, s) in p.sheets.enumerated() where sheets[s.id] == nil {
            let l = left.removeValue(forKey: s.id) ?? SheetLayer()
            l.way = s.way
            l.zPosition = CGFloat(n)
            l.cut(s.clip.map { CGRect(x: $0.minX * unit, y: $0.minY * unit, width: $0.width * unit, height: $0.height * unit) })
            if l.outer.superlayer == nil { sheet.layer?.addSublayer(l.outer) }
            l.outer.zPosition = CGFloat(n)
            sheets[s.id] = l
        }
        left.values.forEach { $0.outer.removeFromSuperlayer() }
    }

    // ---- Where things are ----

    var zoom = 1.0 { didSet { tellSize() } }
    /// Which size of the page's pixels was asked for with which density.
    private var asked: [(scale: Double, unit: Double)] = []
    /// Points to one pixel of the page.
    private var unit: Double {
        guard let plan else { return zoom }
        return asked.last { abs($0.scale - plan.scale) < 1e-3 }?.unit ?? plan.scale / dots
    }
    private var dots: Double { Double(window?.backingScaleFactor ?? 2) }
    private func frame(of t: Tile) -> CGRect {
        guard let plan else { return .zero }
        // Exactly one dot to one, wherever that is what was painted.
        let each = abs(plan.scale - dots * unit) < 1e-3 ? 1 / dots : unit / plan.scale
        return CGRect(x: t.rect.minX * each, y: t.rect.minY * each, width: t.rect.width * each, height: t.rect.height * each)
    }
    private var layoutTop = 0.0
    private var layoutHigh: Double { Double(scroll.contentSize.height) }
    private var isPlacing = false
    /// Pulled over its end by hand.
    private var isBeyond: Bool {
        let b = scroll.contentView.bounds
        return b.minY < -0.5 || b.maxY > sheet.frame.height + 0.5
    }

    /// The system has scrolled the page, or the page has another plan.
    private func moved() {
        guard let plan, !isPlacing else { return }
        let seen = scroll.contentView.bounds
        // Enlarged by hand, the window sees a part of what the page takes for
        // it, and takes that along at its edges.
        let least = Double(seen.maxY) - layoutHigh, most = Double(seen.minY)
        layoutTop = min(max(layoutTop, least), most)
        let end = max(Double(sheet.frame.height) - layoutHigh, 0)
        layoutTop = min(max(layoutTop, 0), end)
        let now = layoutTop / unit
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        for s in sheets.values {
            var y = 0.0
            switch s.way {
            case .page: break
            case .screen: y = layoutTop
            case .stick(let all):
                y = all.reduce(0) { $0 + $1.moved(now, now + plan.size.height) } * unit
                // On whole dots of the screen.
                y = seen.minY + ((y - seen.minY) * dots).rounded() / dots
                if y.magnitude < 0.5 / dots { y = 0 }
            }
            s.place(y)
        }
        for (l, m) in zip(marks, plan.marks) where m.isStill { l.frame = frame(of: m) }
        CATransaction.commit()
        if now != top {
            let t = CACurrentMediaTime()
            let by = (now - top) / max(t - movedAt, 0.004)
            speed = t - movedAt > 0.2 ? by.sign == .minus ? -1 : 1 : speed * 0.6 + by * 0.4
            movedAt = t
            top = now
            tell()
        }
    }
    private var speed = 0.0
    private var movedAt = 0.0

    /// Tells the page where it stands, but not more often than it can use.
    private var toldAt = 0.0
    private var willTell = false
    private var told = -1.0
    func tell(now: Bool = false) {
        guard let plan, !isPast else { return }
        let t = CACurrentMediaTime()
        if !now, t - toldAt < 0.016 {
            if !willTell {
                willTell = true
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.016) { [weak self] in
                    self?.willTell = false
                    self?.tell()
                }
            }
            return
        }
        if !now, told == top, speed == 0 { return }
        (toldAt, told) = (t, top)
        send("y", ["\(top)", "\(plan.moves)", "\(speed)", "\(Self.room[isInFront ? 0 : 1])"])
        // Once it rests, the mouse is over something else.
        resting?.cancel()
        let rest = DispatchWorkItem { [weak self] in
            guard let self, self.speed != 0 else { return }
            self.speed = 0
            self.tell(now: true)
            self.pointAgain()
        }
        resting = rest
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.12, execute: rest)
    }
    private var resting: DispatchWorkItem?

    private func sized() {
        guard scroll.contentSize != sizeTold else { return }
        tellSize()
    }
    private var sizeTold = NSSize.zero
    override func viewDidChangeBackingProperties() { tellSize() }
    func tellSize() {
        let size = scroll.contentSize
        let (w, h) = (Int(size.width / zoom), Int(size.height / zoom))
        guard w > 0, h > 0, window != nil else { return }
        sizeTold = size
        let scale = dots * zoom
        asked.removeAll { $0.scale == scale }
        asked = asked.suffix(8) + [(scale, zoom)]
        send("r", ["\(w)", "\(h)", "\(scale)"])
    }
    /// How many of the tiles that should be seen are not there. For tests.
    var holes: Int {
        guard let plan else { return 0 }
        let from = Int(top * plan.scale) / Tile.high
        let to = Int(min((top + plan.size.height), plan.high) * plan.scale - 1) / Tile.high
        return from > to ? 0 : (from...to).filter { tiles[.init(sheet: 0, row: $0)] == nil }.count
    }

    // ---- Marked text ----

    private func frame(of m: Plan.Mark) -> CGRect {
        CGRect(x: m.rect.minX * unit, y: m.rect.minY * unit + (m.isStill ? layoutTop : 0), width: m.rect.width * unit, height: m.rect.height * unit)
    }
    private func mark(_ all: [Plan.Mark]) {
        while marks.count > all.count { marks.removeLast().removeFromSuperlayer() }
        while marks.count < all.count {
            let l = CALayer()
            l.backgroundColor = CGColor(srgbRed: 178 / 255, green: 215 / 255, blue: 1, alpha: 1)
            l.compositingFilter = "multiplyBlendMode"
            l.zPosition = 1000
            sheet.layer?.addSublayer(l)
            marks.append(l)
        }
        for (l, m) in zip(marks, all) { l.frame = frame(of: m) }
    }

    // ---- The wheel ----

    /// Whom the wheel has been meant for since it began to turn. It stays so
    /// until it rests, or a page would take it over in passing.
    private var isForPage = false
    private var wheeledAt = 0.0
    /// What has been scrolled since the page was last asked. One question at a
    /// time, or a page that paints slowly would fall ever further behind.
    private var owed = CGSize.zero
    private var askedAt: Double?
    private var lastPlace = ["0", "0"]

    /// True if the page is asked what to do with it.
    fileprivate func takes(_ e: NSEvent) -> Bool {
        guard let plan, !isPast else { return true }
        let isPause = e.timestamp - wheeledAt > 0.25 && e.momentumPhase.isEmpty
        if e.phase.contains(.began) || e.phase.contains(.mayBegin) || (e.phase.isEmpty && isPause) {
            isForPage = isMeantForPage(e, plan)
        }
        wheeledAt = e.timestamp
        guard isForPage else { return plan.isLocked }
        let by = e.hasPreciseScrollingDeltas ? 1.0 : 16.0
        owed.width -= e.scrollingDeltaX * by / unit
        owed.height -= e.scrollingDeltaY * by / unit
        lastPlace = place(e)
        askPage()
        return true
    }
    private func isMeantForPage(_ e: NSEvent, _ plan: Plan) -> Bool {
        let p = convert(toPage: e)
        let isAcross = abs(e.scrollingDeltaX) > abs(e.scrollingDeltaY)
        let way: Character = isAcross ? (e.scrollingDeltaX < 0 ? "r" : "l") : (e.scrollingDeltaY > 0 ? "u" : "d")
        return plan.zones.contains { z in
            z.rect.contains(z.isStill ? CGPoint(x: p.x, y: p.y - top) : p) && (z.ways.contains("a") || z.ways.contains(way))
        }
    }
    private func askPage() {
        let now = CACurrentMediaTime()
        guard owed != .zero, askedAt.map({ now - $0 > 0.15 }) ?? true else { return }
        askedAt = now
        send("w", lastPlace + ["\(owed.width)", "\(owed.height)"])
        owed = .zero
    }
    private func wheelIsFree() {
        askedAt = nil
        askPage()
    }

    // ---- The mouse ----

    private func convert(toPage e: NSEvent) -> CGPoint {
        let p = sheet.convert(e.locationInWindow, from: nil)
        return CGPoint(x: p.x / unit, y: p.y / unit)
    }
    private func place(_ e: NSEvent) -> [String] {
        let p = convert(toPage: e)
        return ["\(p.x)", "\(p.y - top)"]
    }
    override func updateTrackingAreas() {
        trackingAreas.forEach(removeTrackingArea)
        addTrackingArea(NSTrackingArea(
            rect: .zero, options: [.mouseMoved, .activeInKeyWindow, .inVisibleRect, .cursorUpdate], owner: self))
        super.updateTrackingAreas()
    }
    override func cursorUpdate(with event: NSEvent) { cursor.set() }
    func point(_ kind: Int) {
        cursor = [NSCursor.arrow, .pointingHand, .iBeam][min(max(kind, 0), 2)]
        cursor.set()
    }
    private var pointedAt: NSEvent?
    private func pointAgain() {
        guard let e = pointedAt, window?.isKeyWindow == true else { return }
        send("m", place(e))
    }
    /// The page has to know where it stands before it hears of a place in it.
    private func mouse(_ kind: Character, _ e: NSEvent, _ more: [String] = []) {
        if told != top { tell(now: true) }
        send(kind, place(e) + more)
    }
    override func mouseMoved(with e: NSEvent) {
        pointedAt = e
        mouse("m", e)
    }
    override func mouseDragged(with e: NSEvent) {
        mouse("m", e)
        // Goes on beyond what is seen.
        sheet.autoscroll(with: e)
    }
    override func mouseDown(with e: NSEvent) {
        window?.makeFirstResponder(self)
        mouse("d", e, ["\(e.clickCount)"])
    }
    override func mouseUp(with e: NSEvent) { mouse("u", e) }

    // ---- The keys ----

    private static let names: [Int: String] = [
        36: "Enter", 76: "Enter", 48: "Tab", 51: "Backspace", 53: "Escape", 117: "Delete",
        115: "Home", 119: "End", 116: "PageUp", 121: "PageDown",
        123: "ArrowLeft", 124: "ArrowRight", 125: "ArrowDown", 126: "ArrowUp",
    ]
    override func keyDown(with e: NSEvent) {
        if told != top { tell(now: true) }
        if let name = Self.names[Int(e.keyCode)] { return send("k", [name, held(e)]) }
        if e.charactersIgnoringModifiers == " " { return send("k", [" ", held(e)]) }
        // Other keys go by way of the system, for accents and input methods.
        interpretKeyEvents([e])
    }
    private func held(_ e: NSEvent) -> String {
        [(NSEvent.ModifierFlags.shift, "s"), (.control, "c"), (.option, "a"), (.command, "m")]
            .filter { e.modifierFlags.contains($0.0) }.map(\.1).joined()
    }
    override func insertText(_ text: Any) {
        let text = (text as? NSAttributedString)?.string ?? text as? String ?? ""
        for c in text { send(c.unicodeScalars.count == 1 ? "k" : "t", [String(c)]) }
    }
    override func doCommand(by: Selector) {}
    @objc func copy(_: Any?) { send("k", ["c", "m"]) }
    @objc func cut(_: Any?) { send("k", ["x", "m"]) }
    override func selectAll(_: Any?) { send("k", ["a", "m"]) }
    @objc func paste(_: Any?) {
        if let text = NSPasteboard.general.string(forType: .string) { send("t", [text]) }
    }
}

/// The part of the window that is scrolled.
final class PageScroll: NSScrollView {
    weak var owner: PageView?
    override init(frame: NSRect) {
        super.init(frame: frame)
        hasVerticalScroller = true
        autohidesScrollers = true
        drawsBackground = true
        backgroundColor = .white
        borderType = .noBorder
        automaticallyAdjustsContentInsets = false
        horizontalScrollElasticity = .none
        verticalScrollElasticity = .automatic
        // As far as three lines of text with each step of a wheel.
        verticalLineScroll = 40
    }
    required init?(coder: NSCoder) { fatalError() }
    override func scrollWheel(with e: NSEvent) {
        if owner?.takes(e) != true { super.scrollWheel(with: e) }
    }
}
/// As high as the page. It draws nothing itself.
private final class Sheet: NSView {
    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        layerContentsRedrawPolicy = .never
        layer?.backgroundColor = .white
    }
    required init?(coder: NSCoder) { fatalError() }
    override var isFlipped: Bool { true }
    override var wantsUpdateLayer: Bool { true }
    override func updateLayer() {}
}
/// Tiles that move in one piece.
private final class SheetLayer: CALayer {
    var way = Plan.Way.page
    var tiles: [Int: CALayer] = [:]
    private var frameOfIt: CALayer?
    private var edge = CGPoint.zero
    /// What of it is in the page: itself, or what it is seen through.
    var outer: CALayer { frameOfIt ?? self }

    override init() {
        super.init()
        anchorPoint = .zero
    }
    override init(layer: Any) { super.init(layer: layer) }
    required init?(coder: NSCoder) { fatalError() }

    func cut(_ to: CGRect?) {
        guard let to else {
            if let f = frameOfIt {
                f.removeFromSuperlayer()
                removeFromSuperlayer()
                (frameOfIt, edge) = (nil, .zero)
            }
            return
        }
        if frameOfIt == nil {
            removeFromSuperlayer()
            let f = CALayer()
            f.masksToBounds = true
            f.addSublayer(self)
            frameOfIt = f
        }
        frameOfIt?.frame = to
        edge = to.origin
    }
    func place(_ y: Double) { position = CGPoint(x: -edge.x, y: y - edge.y) }
}
