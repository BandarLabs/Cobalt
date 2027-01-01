import AppKit
import IOSurface

/// Shows a page and passes on the mouse and the keys.
///
/// The page is there in tiles, some screens ahead of what is seen. The system
/// scrolls them as it does everything else on the Mac, and the page is told
/// afterwards where it stands. So it moves also while a script is busy.
final class PageView: NSView, NSTextInputClient {
    var send: (Character, [String]) -> Void = { _, _ in }
    /// The same for what is not text.
    var hand: (Character, [Data]) -> Void = { _, _ in }
    /// The page is asked what is there when the right button goes down.
    var menuAt: NSEvent?
    /// Somebody has just done something with the page, so it may open windows.
    private(set) var touchedAt = 0.0
    private(set) lazy var films = Films(self)
    var filmsChanged: () -> Void = {}
    /// It has the whole screen, and what to do for somebody who wants out.
    var isWide = false
    var leaves: () -> Void = {}
    /// Files that are dropped on the page and that it does not want are opened.
    var dropped: ([URL]) -> Void = { _ in }
    var zoomed: () -> Void = {}
    /// One step back or on: whether there is one, and taking it.
    var canStep: (Int) -> Bool = { _ in false }
    var step: (Int) -> Void = { _ in }
    /// Where the page is to stand once it is high enough, as it did when it
    /// was left. Whoever scrolls meanwhile has other plans.
    private var back: (top: Double, until: Double)?
    private let scroll = PageScroll()
    private let sheet = Sheet()
    private(set) var plan: Plan?
    private var sheets: [Int: SheetLayer] = [:]
    private var tiles: [Tile.Place: Tile] = [:]
    /// Those that belong to a plan that has not come yet.
    private var next: [Tile] = []
    private(set) var bytes = 0
    var count: Int { tiles.count }
    /// What is shown is still the page before.
    private var isPast = true
    /// The top of what the page takes for its window, in its own pixels.
    private(set) var top = 0.0
    private var marks: [CALayer] = []
    private var cursor = NSCursor.arrow

    /// Bytes for the tiles of a page in front and of one behind others.
    private static let room = [160 << 20, 40 << 20]
    var isInFront = true {
        didSet {
            guard isInFront != oldValue else { return }
            tell(now: true)
            if !isInFront { dropSpares() }
            keepsStep()
        }
    }

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        scroll.owner = self
        scroll.documentView = sheet
        addSubview(scroll)
        for name in [NSView.boundsDidChangeNotification, NSView.frameDidChangeNotification] {
            watches.append(NotificationCenter.default.addObserver(forName: name, object: scroll.contentView, queue: nil) { [weak self] n in
                n.name == NSView.boundsDidChangeNotification ? self?.moved() : self?.sized()
            })
        }
        scroll.contentView.postsBoundsChangedNotifications = true
        scroll.contentView.postsFrameChangedNotifications = true
        registerForDraggedTypes([.fileURL, .URL])
    }
    private var watches: [NSObjectProtocol] = []
    deinit { watches.forEach(NotificationCenter.default.removeObserver) }
    required init?(coder: NSCoder) { fatalError() }

    override var isFlipped: Bool { true }
    override var acceptsFirstResponder: Bool { true }
    override func layout() {
        super.layout()
        scroll.frame = bounds
    }

    // ---- What the page sends ----

    /// Another page has come. What is there stays until that one is painted.
    ///
    /// The films of a page that comes back later are kept.
    func isOther(from top: Double? = nil, keeps: Bool = false) {
        isPast = true
        wheelPoint = nil
        back = top.flatMap { $0 > 0 ? ($0, CACurrentMediaTime() + 6) : nil }
        next = []
        if !keeps { films.stop() }
        marked = ""
        tellSize()
    }
    func take(_ t: Tile) {
        if !isPast, let plan, t.plan == plan.number {
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            put(t)
            CATransaction.commit()
        } else if next.count < 2000, next.reduce(t.bytes, { $0 + $1.bytes }) <= 200 << 20 {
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
        if let b = back {
            if p.go != nil || CACurrentMediaTime() > b.until { back = nil } else {
                to = b.top
                if (p.high * unit - layoutHigh) / unit >= b.top { back = nil }
            }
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
        keepsStep()
        mark(p.marks)
        moved()
        placeFilms()
        wheelIsFree()
    }
    func take(gone: [Tile.Place]) { gone.forEach(drop) }

    private func put(_ t: Tile) {
        guard let s = sheets[t.place.sheet] else { return }
        if t.isPart {
            guard var whole = tiles[t.place] else { return }
            let before = whole.bytes
            whole.takes(t)
            bytes += whole.bytes - before
            tiles[t.place] = whole
            s.tiles[t.place.row]?.contents = whole.surface
            spareAt = CACurrentMediaTime()
            restsSoon()
            return
        }
        // A page says less than this. One that does not is not to be trusted.
        guard bytes + t.bytes - (tiles[t.place]?.bytes ?? 0) < 400 << 20 else { return }
        bytes += t.bytes - (tiles[t.place]?.bytes ?? 0)
        if let was = tiles[t.place] { throwsAway(was.surfaces) }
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
    /// A second surface of each tile that changes saves making one for every
    /// step. It is as large as the tile, so it goes once nothing has changed
    /// for so many seconds.
    private static let spareStays = 2.0
    private var spareAt = 0.0
    private var willDropSpares = false
    private func restsSoon(after: Double = PageView.spareStays) {
        guard !willDropSpares else { return }
        willDropSpares = true
        DispatchQueue.main.asyncAfter(deadline: .now() + after) { [weak self] in
            guard let self else { return }
            willDropSpares = false
            let left = Self.spareStays - (CACurrentMediaTime() - spareAt)
            left > 0.01 ? restsSoon(after: left) : dropSpares()
        }
    }
    private func dropSpares() {
        for (place, t) in tiles where t.hasSpare {
            bytes -= t.bytes
            tiles[place]?.rests()
            bytes += tiles[place]?.bytes ?? 0
            throwsAway(t.surfaces.filter { $0 !== t.surface })
        }
    }
    /// The system holds on to what a window has shown until it draws that
    /// window again, which it does not while nobody sees it. So the pixels are
    /// thrown away here, once the layers have something else or are gone. That
    /// goes for the last ones before the window was hidden too, as another tab
    /// often changes the height of this one on its way.
    private var past: [IOSurface] = []
    private func throwsAway(_ all: [IOSurface]) {
        guard !all.isEmpty else { return }
        past += all
        guard past.count == all.count else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) { [weak self] in
            guard let self else { return }
            if !isInFront { past.forEach { _ = $0.setPurgeable(.purgeableEmpty, oldState: nil) } }
            past = []
        }
    }
    /// Its page is gone until somebody looks at it again. What was seen of it
    /// last may stay for that, as long as nothing else needs the memory.
    func sleeps() {
        for t in tiles.values { t.surfaces.forEach { _ = $0.setPurgeable(.purgeableVolatile, oldState: nil) } }
    }
    /// Shows that until the page is there again, where it is left.
    func wakes() {
        for (place, t) in tiles {
            let isGone = t.surfaces.contains { s in
                // None of the states is the one that nothing is taken from.
                var was: IOSurfacePurgeabilityState = []
                return s.setPurgeable([], oldState: &was) != KERN_SUCCESS || was == .purgeableEmpty
            }
            if isGone { drop(place) }
        }
    }
    private func drop(_ p: Tile.Place) {
        guard let t = tiles.removeValue(forKey: p) else { return }
        bytes -= t.bytes
        throwsAway(t.surfaces)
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
            var (x, y) = (0.0, 0.0)
            switch s.way {
            case .page: break
            // On whole dots, or its letters would swim.
            case .moved(let right, let down): (x, y) = ((right * unit * dots).rounded() / dots, (down * unit * dots).rounded() / dots)
            case .screen: y = layoutTop
            case .stick(let all):
                y = all.reduce(0) { $0 + $1.moved(now, now + plan.size.height) } * unit
                // On whole dots of the screen.
                y = seen.minY + ((y - seen.minY) * dots).rounded() / dots
                if y.magnitude < 0.5 / dots { y = 0 }
            }
            s.place(y, x)
        }
        for (l, m) in zip(marks, plan.marks) where m.isStill { l.frame = frame(of: m) }
        if !films.all.isEmpty { layFilms() }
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
    /// How long the display shows a picture, and when it was last asked.
    private var refresh = 1.0 / 60
    private var askedDisplayAt = -Double.infinity
    private var display: CADisplayLink?
    /// Its clock and ours go apart by a thousandth of a second in this time.
    private static let goesApart = 10.0
    /// Tells the page when the display shows something new, so that what moves
    /// there is in step with it. One of its pictures is enough to know the
    /// next ones by, so nothing ticks while nothing happens.
    private func keepsStep() {
        guard isInFront, window != nil else {
            display?.invalidate()
            display = nil
            return
        }
        guard display == nil, CACurrentMediaTime() - askedDisplayAt > Self.goesApart else { return }
        display = displayLink(target: self, selector: #selector(hasShown))
        display?.add(to: .main, forMode: .common)
    }
    @objc private func hasShown(_ d: CADisplayLink) {
        d.invalidate()
        display = nil
        guard d.duration > 0 else { return }
        (refresh, askedDisplayAt) = (d.duration, CACurrentMediaTime())
        send(";", ["\(Int(d.duration * 1e9))", "\(Int(d.timestamp * 1e9))"])
    }
    override func viewDidMoveToWindow() { keepsStep() }
    /// Another display, or none any more.
    func isElsewhere() {
        askedDisplayAt = -.infinity
        keepsStep()
    }

    private var toldAt = 0.0
    private var willTell = false
    private var told = -1.0
    func tell(now: Bool = false) {
        guard let plan, !isPast else { return }
        let t = CACurrentMediaTime()
        // The system scrolls with each picture of the display, and one that comes
        // a little early is still the next one.
        if !now, t - toldAt < refresh * 0.75 {
            if !willTell {
                willTell = true
                DispatchQueue.main.asyncAfter(deadline: .now() + refresh) { [weak self] in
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

    /// For checks: the wheel is turned over the page.
    func wheel(_ e: NSEvent) { scroll.scrollWheel(with: e) }

    // ---- Films ----

    /// Puts each film where the page has a hole for it, and takes away those
    /// that are only heard.
    func placeFilms() {
        guard let plan else { return }
        for (node, f) in films.all {
            guard let h = plan.holes.first(where: { $0.node == node }), !isPast else {
                f.box.removeFromSuperview()
                continue
            }
            if f.box.superview == nil { sheet.addSubview(f.box) }
            f.hasBar = h.hasBar
            f.fit(h.fit == "cover" ? .resizeAspectFill : h.fit == "fill" ? .resize : .resizeAspect)
        }
        layFilms()
    }
    private func layFilms() {
        guard let plan else { return }
        for h in plan.holes {
            guard let v = films.all[h.node]?.box, v.superview === sheet, let s = sheets[h.sheet] else { continue }
            let r = CGRect(x: h.rect.minX * unit, y: h.rect.minY * unit + s.down, width: h.rect.width * unit, height: h.rect.height * unit)
            if v.frame != r { v.frame = r }
            // Beneath the sheet that has the hole, and above the ones below it.
            v.layer?.zPosition = s.outer.zPosition - 0.5
        }
    }
    /// Whether something of the page lies over a film at this place.
    fileprivate func isCovered(_ p: NSPoint) -> Bool {
        guard let plan else { return true }
        for s in sheets.values {
            let at = CGPoint(x: (p.x - s.across) / unit * plan.scale, y: (p.y - s.down) / unit * plan.scale)
            let row = Int(at.y) / Tile.high
            guard at.y >= 0, let place = sheets.first(where: { $0.value === s })?.key else { continue }
            if tiles[.init(sheet: place, row: row)]?.covers(at) == true { return true }
        }
        return false
    }

    // ---- Marked text ----

    private func frame(of m: Plan.Mark) -> CGRect {
        CGRect(x: m.rect.minX * unit, y: m.rect.minY * unit + (m.isStill ? layoutTop : 0), width: m.rect.width * unit, height: m.rect.height * unit)
    }
    private func mark(_ all: [Plan.Mark]) {
        while marks.count > all.count { marks.removeLast().removeFromSuperlayer() }
        while marks.count < all.count {
            let l = CALayer()
            // Over white it is the blue of marked text on this computer, and it
            // is seen over a dark page too.
            l.backgroundColor = CGColor(srgbRed: 0, green: 122 / 255, blue: 1, alpha: 77 / 255)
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
    private var wheelPoint: NSPoint?
    /// What has been scrolled since the page was last asked. One question at a
    /// time, or a page that paints slowly would fall ever further behind.
    private var owed = CGSize.zero
    private var askedAt: Double?
    private var lastPlace = ["0", "0"]

    /// True if the page is asked what to do with it.
    fileprivate func takes(_ e: NSEvent) -> Bool {
        guard let plan, !isPast else { return true }
        back = nil
        // A mouse wheel has no phases. Keep its target while the content
        // moves under it, but hit-test again when the user moves the pointer.
        // A trackpad gesture keeps its target through momentum.
        let unphased = e.phase.isEmpty && e.momentumPhase.isEmpty
        let newTurn = unphased && (wheelPoint != e.locationInWindow || e.timestamp - wheeledAt > 0.25)
        wheelPoint = unphased ? e.locationInWindow : nil
        if e.phase.contains(.began) || e.phase.contains(.mayBegin) || newTurn {
            isForPage = isMeantForPage(e, plan)
            if !isForPage, swipes(e) { return true }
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
    /// Two fingers across the page go back or on, as everywhere on the Mac.
    private func swipes(_ e: NSEvent) -> Bool {
        let isAcross = abs(e.scrollingDeltaX) > abs(e.scrollingDeltaY) * 1.5
        guard e.phase.contains(.began), isAcross, NSEvent.isSwipeTrackingFromScrollEventsEnabled, scroll.magnification < 1.01 else { return false }
        let by = e.scrollingDeltaX > 0 ? -1 : 1
        guard canStep(by) else { return false }
        let sign = NSImageView(image: NSImage(systemSymbolName: by < 0 ? "chevron.left.circle.fill" : "chevron.right.circle.fill", accessibilityDescription: nil)!)
        sign.symbolConfiguration = .init(pointSize: 44, weight: .regular)
        sign.contentTintColor = .controlAccentColor
        sign.frame = NSRect(x: by < 0 ? 12 : bounds.maxX - 72, y: bounds.midY - 30, width: 60, height: 60)
        sign.alphaValue = 0
        addSubview(sign)
        e.trackSwipeEvent(options: [.lockDirection, .clampGestureAmount], dampenAmountThresholdMin: by > 0 ? -1 : 0, max: by < 0 ? 1 : 0) { [weak self] amount, phase, isDone, _ in
            sign.alphaValue = min(abs(amount) * 2, 1)
            if phase == .ended, abs(amount) > 0.01 { self?.step(by) }
            if isDone { sign.removeFromSuperview() }
        }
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
    func place(_ e: NSEvent) -> [String] {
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
    private func press(_ down: Bool, _ e: NSEvent, _ button: Int) {
        touchedAt = CACurrentMediaTime()
        mouse(down ? "d" : "u", e, ["\(e.clickCount)", "\(button)", held(e)])
    }
    override func mouseDown(with e: NSEvent) {
        window?.makeFirstResponder(self)
        // As everywhere on the Mac, this is the other button.
        if e.modifierFlags.contains(.control) { return rightMouseDown(with: e) }
        press(true, e, 0)
    }
    override func mouseUp(with e: NSEvent) { if !e.modifierFlags.contains(.control) { press(false, e, 0) } }
    override func otherMouseDown(with e: NSEvent) {
        // The two at the side of the mouse.
        if e.buttonNumber == 3 || e.buttonNumber == 4 { return step(e.buttonNumber == 3 ? -1 : 1) }
        press(true, e, min(e.buttonNumber, 4) == 2 ? 1 : min(e.buttonNumber, 4))
    }
    override func otherMouseUp(with e: NSEvent) { if e.buttonNumber < 3 { press(false, e, min(e.buttonNumber, 4) == 2 ? 1 : min(e.buttonNumber, 4)) } }
    override func rightMouseDown(with e: NSEvent) {
        window?.makeFirstResponder(self)
        touchedAt = CACurrentMediaTime()
        menuAt = e
        mouse("M", e)
    }

    // ---- Files that are dropped ----

    override func draggingEntered(_ s: NSDraggingInfo) -> NSDragOperation { .copy }
    override func performDragOperation(_ s: NSDraggingInfo) -> Bool {
        let all = s.draggingPasteboard.readObjects(forClasses: [NSURL.self]) as? [URL] ?? []
        dropped(all)
        return !all.isEmpty
    }

    // ---- The keys ----

    private static let names: [Int: String] = [
        36: "Enter", 76: "Enter", 48: "Tab", 51: "Backspace", 53: "Escape", 117: "Delete",
        115: "Home", 119: "End", 116: "PageUp", 121: "PageDown",
        123: "ArrowLeft", 124: "ArrowRight", 125: "ArrowDown", 126: "ArrowUp",
        122: "F1", 120: "F2", 99: "F3", 118: "F4", 96: "F5", 97: "F6", 98: "F7", 100: "F8",
    ]
    /// Somebody has chosen it in a menu, which may have been open for long.
    func save(_ url: String) {
        touchedAt = CACurrentMediaTime()
        send("S", [url, "", "save"])
    }
    private func key(_ name: String, _ held: String) {
        touchedAt = CACurrentMediaTime()
        send("k", [name, held])
    }
    override func keyDown(with e: NSEvent) {
        if isWide, e.keyCode == 53 { return leaves() }
        if told != top { tell(now: true) }
        NSCursor.setHiddenUntilMouseMoves(true)
        // While a word is being put together its keys are for the input method.
        if marked.isEmpty {
            if let name = Self.names[Int(e.keyCode)] { return key(name, held(e)) }
            if e.charactersIgnoringModifiers == " " { return key(" ", held(e)) }
            if e.modifierFlags.contains(.control), let c = e.charactersIgnoringModifiers { return key(c, held(e)) }
        }
        // Other keys go by way of the system, for accents and input methods.
        interpretKeyEvents([e])
    }
    /// What no menu has taken may be a shortcut of the page.
    override func performKeyEquivalent(with e: NSEvent) -> Bool {
        guard window?.firstResponder === self, e.modifierFlags.contains(.command) else { return super.performKeyEquivalent(with: e) }
        if NSApp.mainMenu?.performKeyEquivalent(with: e) == true { return true }
        guard let name = Self.names[Int(e.keyCode)] ?? e.charactersIgnoringModifiers else { return false }
        key(name, held(e))
        return true
    }
    private func held(_ e: NSEvent) -> String {
        [(NSEvent.ModifierFlags.shift, "s"), (.control, "c"), (.option, "a"), (.command, "m")]
            .filter { e.modifierFlags.contains($0.0) }.map(\.1).joined()
    }

    // ---- Text from the keyboard or an input method ----

    /// A word that is still being put together. The page hears of it when it
    /// is done, and until then it stands in a small field over the page.
    private var marked = "" { didSet { showMarked() } }
    private lazy var draft: NSTextField = {
        let f = NSTextField(labelWithString: "")
        (f.drawsBackground, f.backgroundColor, f.font) = (true, .textBackgroundColor, .systemFont(ofSize: 15))
        return f
    }()
    private func showMarked() {
        draft.stringValue = marked
        guard !marked.isEmpty else { return draft.removeFromSuperview() }
        draft.sizeToFit()
        let at = pointedAt.map { convert($0.locationInWindow, from: nil) } ?? NSPoint(x: 20, y: 20)
        draft.setFrameOrigin(NSPoint(x: min(at.x, bounds.maxX - draft.frame.width), y: min(at.y + 8, bounds.maxY - draft.frame.height)))
        if draft.superview == nil { addSubview(draft) }
    }
    func insertText(_ text: Any, replacementRange _: NSRange) {
        marked = ""
        touchedAt = CACurrentMediaTime()
        let text = (text as? NSAttributedString)?.string ?? text as? String ?? ""
        for c in text { send(c.unicodeScalars.count == 1 ? "k" : "t", [String(c)]) }
    }
    func setMarkedText(_ text: Any, selectedRange _: NSRange, replacementRange _: NSRange) {
        marked = (text as? NSAttributedString)?.string ?? text as? String ?? ""
    }
    func unmarkText() { marked = "" }
    func selectedRange() -> NSRange { NSRange(location: NSNotFound, length: 0) }
    func markedRange() -> NSRange { marked.isEmpty ? NSRange(location: NSNotFound, length: 0) : NSRange(location: 0, length: marked.utf16.count) }
    func hasMarkedText() -> Bool { !marked.isEmpty }
    func attributedSubstring(forProposedRange _: NSRange, actualRange _: NSRangePointer?) -> NSAttributedString? { nil }
    func validAttributesForMarkedText() -> [NSAttributedString.Key] { [] }
    func firstRect(forCharacterRange _: NSRange, actualRange _: NSRangePointer?) -> NSRect {
        let r = draft.superview == nil ? NSRect(x: 20, y: 20, width: 1, height: 20) : draft.frame
        return window?.convertToScreen(convert(r, to: nil)) ?? .zero
    }
    func characterIndex(for _: NSPoint) -> Int { NSNotFound }
    override func doCommand(by: Selector) {}

    @objc func copy(_: Any?) { key("c", "m") }
    @objc func cut(_: Any?) { key("x", "m") }
    @objc func undo(_: Any?) { key("z", "m") }
    @objc func redo(_: Any?) { key("z", "ms") }
    override func selectAll(_: Any?) { key("a", "m") }
    @objc func paste(_: Any?) {
        touchedAt = CACurrentMediaTime()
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
        // Two fingers make all of it larger, about the place where they are.
        allowsMagnification = true
        (minMagnification, maxMagnification) = (1, 5)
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
    /// A film has the mouse where it is seen, and the page everywhere else.
    override func hitTest(_ point: NSPoint) -> NSView? {
        let hit = super.hitTest(point)
        guard let hit, hit !== self, let page = enclosingScrollView as? PageScroll else { return hit }
        return page.owner?.isCovered(superview?.convert(point, to: self) ?? point) == true ? self : hit
    }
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
    private(set) var down = 0.0, across = 0.0
    func place(_ y: Double, _ x: Double) {
        (down, across) = (y, x)
        position = CGPoint(x: x - edge.x, y: y - edge.y)
    }
}
