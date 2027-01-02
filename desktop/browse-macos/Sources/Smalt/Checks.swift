#if CHECKS
import AppKit
import ScreenCaptureKit

/// Takes orders from standard input, one to a line, and answers on standard
/// output. Only in builds that are made to be checked, see check.sh. What it
/// does goes the way of the hand: events are given to the window as the system
/// gives them, and no other program notices.
enum Checks {
    static func begin() {
        setvbuf(stdout, nil, _IOLBF, 0)
        Thread {
            while let line = readLine() {
                let done = DispatchSemaphore(value: 0)
                DispatchQueue.main.async { run(line.split(separator: " ", maxSplits: 40).map(String.init)) { print($0); done.signal() } }
                done.wait()
            }
            DispatchQueue.main.async { NSApp.terminate(nil) }
        }.start()
    }
    /// A window from what its layers hold, as good as that goes.
    private static func put(_ w: NSWindow, together file: String) -> Bool {
        guard let v = w.contentView, let rep = v.bitmapImageRepForCachingDisplay(in: v.bounds) else { return false }
        v.cacheDisplay(in: v.bounds, to: rep)
        guard let c = NSGraphicsContext(bitmapImageRep: rep)?.cgContext, let base = v.layer else { return false }
        // From the top left, whichever way the view goes.
        c.translateBy(x: 0, y: v.bounds.height)
        c.scaleBy(x: 1, y: -1)
        func walk(_ l: CALayer, _ clip: CGRect) {
            guard !l.isHidden, l.opacity > 0.01 else { return }
            var r = base.convert(l.bounds, from: l)
            if !base.contentsAreFlipped() { r.origin.y = v.bounds.height - r.maxY }
            let clip = l.masksToBounds ? clip.intersection(r) : clip
            guard !clip.isNull else { return }
            if let any = l.contents, CFGetTypeID(any as CFTypeRef) == IOSurfaceGetTypeID() {
                let s = any as! IOSurface
                if let i = CIContext().createCGImage(CIImage(ioSurface: unsafeBitCast(s, to: IOSurfaceRef.self)), from: CGRect(x: 0, y: 0, width: s.width, height: s.height)) {
                    c.saveGState()
                    c.clip(to: clip)
                    c.translateBy(x: r.minX, y: r.maxY)
                    c.scaleBy(x: 1, y: -1)
                    c.draw(i, in: CGRect(origin: .zero, size: r.size))
                    c.restoreGState()
                }
            } else if let color = l.backgroundColor, color.alpha > 0 {
                c.setFillColor(color)
                c.fill(r.intersection(clip))
            }
            for s in (l.sublayers ?? []).sorted(by: { $0.zPosition < $1.zPosition }) { walk(s, clip) }
        }
        if let b = BrowserWindow.open.first(where: { $0.window === w }), let l = b.page.layer {
            var r = base.convert(l.bounds, from: l)
            if !base.contentsAreFlipped() { r.origin.y = v.bounds.height - r.maxY }
            walk(l, r)
        }
        guard let data = rep.representation(using: .png, properties: [:]) else { return false }
        return (try? data.write(to: URL(fileURLWithPath: file))) != nil
    }
    private static var window: BrowserWindow? {
        let all = BrowserWindow.open
        return all.first { $0.window?.isKeyWindow == true } ?? all.last { $0.window?.isVisible == true && $0.window?.tabGroup?.selectedWindow ?? $0.window === $0.window } ?? all.last
    }
    private static func run(_ w: [String], _ then: @escaping (String) -> Void) {
        guard let verb = w.first, let b = window, let win = b.window else { return then("no window") }
        // The system says nothing of windows that others are in front of.
        BrowserWindow.open.forEach { $0.looksWhetherSeen(onlyNews: true) }
        func n(_ i: Int) -> Double { i < w.count ? Double(w[i]) ?? 0 : 0 }
        func mods(_ t: String) -> NSEvent.ModifierFlags {
            var m: NSEvent.ModifierFlags = []
            if t.contains("s") { m.insert(.shift) }
            if t.contains("c") { m.insert(.control) }
            if t.contains("a") { m.insert(.option) }
            if t.contains("m") { m.insert(.command) }
            return m
        }
        let at = b.page.convert(NSPoint(x: n(1), y: n(2)), to: nil)
        func mouse(_ kind: NSEvent.EventType, _ m: NSEvent.ModifierFlags, _ count: Int = 1) -> NSEvent {
            NSEvent.mouseEvent(with: kind, location: at, modifierFlags: m, timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: win.windowNumber, context: nil, eventNumber: 0, clickCount: count, pressure: 1)!
        }
        switch verb {
        case "wait": DispatchQueue.main.asyncAfter(deadline: .now() + n(1) / 1000) { then("waited") }
        case "size":
            guard let win = b.window else { return then("none") }
            win.setFrame(CGRect(origin: win.frame.origin, size: CGSize(width: n(1), height: n(2))), display: true)
            then("\(win.frame.size)")
        case "go":
            b.go(w[1])
            then("ok")
        case "move":
            b.page.mouseMoved(with: mouse(.mouseMoved, []))
            then("ok")
        case "click":
            let m = mods(w.count > 3 ? w[3] : "")
            // The first press on a window that is not in front only brings it there.
            let to: (NSEvent) -> Void = win.isKeyWindow || n(2) < 0 ? { win.sendEvent($0) } : { $0.type == .leftMouseDown ? b.page.mouseDown(with: $0) : b.page.mouseUp(with: $0) }
            to(mouse(.leftMouseDown, m))
            to(mouse(.leftMouseUp, m))
            then("ok")
        case "drag":
            // From one place to another with the button down.
            func at(_ x: Double, _ y: Double, _ kind: NSEvent.EventType) -> NSEvent {
                let p = b.page.convert(NSPoint(x: x, y: y), to: nil)
                return NSEvent.mouseEvent(with: kind, location: p, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: win.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!
            }
            b.page.mouseDown(with: at(n(1), n(2), .leftMouseDown))
            for i in 1...8 { b.page.mouseDragged(with: at(n(1) + (n(3) - n(1)) * Double(i) / 8, n(2) + (n(4) - n(2)) * Double(i) / 8, .leftMouseDragged)) }
            b.page.mouseUp(with: at(n(3), n(4), .leftMouseUp))
            then("ok")
        case "pull":
            // The same as a hand does it, in so many milliseconds.
            let count = max(Int(n(5) / 8), 1), number = win.windowNumber
            func put(_ i: Int, _ kind: NSEvent.EventType) {
                let part = Double(i) / Double(count)
                let p = b.page.convert(NSPoint(x: n(1) + (n(3) - n(1)) * part, y: n(2) + (n(4) - n(2)) * part), to: nil)
                let e = NSEvent.mouseEvent(with: kind, location: p, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: number, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!
                switch kind {
                case .leftMouseDown: b.page.mouseDown(with: e)
                case .leftMouseUp: b.page.mouseUp(with: e)
                default: b.page.mouseDragged(with: e)
                }
            }
            put(0, .leftMouseDown)
            for i in 1...count { DispatchQueue.main.asyncAfter(deadline: .now() + 0.008 * Double(i)) { put(i, .leftMouseDragged) } }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.008 * Double(count + 2)) { put(count, .leftMouseUp); then("ok") }
        case "type":
            // Into whatever has the keys, a letter at a time.
            for c in w.dropFirst().joined(separator: " ") { (win.firstResponder as? NSTextView)?.insertText(String(c), replacementRange: NSRange(location: NSNotFound, length: 0)) }
            then("ok")
        case "field":
            let e = win.firstResponder as? NSTextView
            then("\(e?.string ?? "none") chosen \(e.map { NSStringFromRange($0.selectedRange()) } ?? "") windows \(NSApp.windows.filter(\.isVisible).count)")
        case "press":
            let name = w.dropFirst().joined(separator: " ")
            func look(_ v: NSView) -> NSButton? {
                if let b = v as? NSButton, b.title == name || b.toolTip == name { return b }
                return v.subviews.lazy.compactMap(look).first
            }
            let all = NSApp.windows.filter(\.isVisible).compactMap { $0.contentView?.superview ?? $0.contentView }
            guard let found = all.lazy.compactMap(look).first else { return then("no button") }
            found.performClick(nil)
            then("pressed")
        case "right":
            b.page.rightMouseDown(with: mouse(.rightMouseDown, []))
            then("ok")
        case "key":
            // What a keyboard sends with the keys that write nothing.
            let says = ["Escape": "\u{1b}", "Return": "\r", "Down": "\u{F701}", "Up": "\u{F700}", "Backspace": "\u{7f}", "Tab": "\t"][w[1]] ?? w[1]
            let e = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: mods(w.count > 3 ? w[3] : ""), timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: win.windowNumber, context: nil, characters: says, charactersIgnoringModifiers: says, isARepeat: false, keyCode: UInt16(n(2)))!
            // In the background AppKit can consume an editing shortcut with
            // no key window and no action target. For this event only, give
            // the menu the responder of the window that received the key.
            var bound: NSMenuItem?
            if !NSApp.isActive, NSApp.keyWindow == nil, let first = win.firstResponder,
               let edit = NSApp.mainMenu?.items.compactMap(\.submenu).first(where: { $0.title == "Edit" }),
               let item = edit.items.first(where: { $0.keyEquivalent == says && $0.keyEquivalentModifierMask == e.modifierFlags }),
               item.target == nil, let action = item.action, first.responds(to: action), NSApp.target(forAction: action) == nil {
                item.target = first
                bound = item
            }
            defer { bound?.target = nil }
            let isTaken = e.modifierFlags.contains(.command) && (win.performKeyEquivalent(with: e) || NSApp.mainMenu?.performKeyEquivalent(with: e) == true)
            if !isTaken { win.sendEvent(e) }
            then(isTaken ? "taken" : "ok")
        case "wheel":
            // Many small turns, as a hand makes them, and how long the main
            // thread needed for each.
            var left = max(Int(n(4)), 1), worst = 0.0, all = 0.0, holes = 0
            let count = Double(left)
            // Keep real keyboard modifiers and concurrent trackpad activity
            // out of the unphased mouse wheel we send to this window.
            guard let source = CGEventSource(stateID: .privateState) else { return then("no wheel source") }
            // An event without a window tells its place on the screen, and one
            // that nobody has given a time has happened at none.
            let place = b.page.convert(NSPoint(x: n(1), y: n(2)), to: nil), high = NSScreen.screens.first?.frame.height ?? 0
            func turn() {
                guard left > 0 else {
                    let timing = String(format: "worst %.2f ms, mean %.2f ms, seen without a tile %d", worst, all / count, holes)
                    // An ordered window can still be occluded by the lock screen.
                    let state = win.occlusionState
                    return then(timing + ", occlusionState=\(state.rawValue) occluded=\(!state.contains(.visible)) isVisible=\(win.isVisible)")
                }
                left -= 1
                let t = CACurrentMediaTime()
                guard let c = CGEvent(scrollWheelEvent2Source: source, units: .pixel, wheelCount: 1, wheel1: Int32(-n(3)), wheel2: 0, wheel3: 0) else { return then("no wheel event") }
                c.flags = []
                c.location = CGPoint(x: place.x, y: high - place.y)
                c.timestamp = CGEventTimestamp(ProcessInfo.processInfo.systemUptime * 1e9)
                guard let e = NSEvent(cgEvent: c) else { return then("no wheel event") }
                b.page.wheel(e)
                let took = (CACurrentMediaTime() - t) * 1000
                (worst, all) = (max(worst, took), all + took)
                holes += b.page.holes > 0 ? 1 : 0
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.008, execute: turn)
            }
            turn()
        case "menu":
            let name = w.dropFirst().joined(separator: " ")
            func look(_ m: NSMenu) -> (NSMenu, Int)? {
                m.update()
                for (i, x) in m.items.enumerated() {
                    if x.title == name { return (m, i) }
                    if let s = x.submenu, let f = look(s) { return f }
                }
                return nil
            }
            guard let (m, i) = NSApp.mainMenu.flatMap(look) else { return then("no such item") }
            // Smalt need not be the program in front for this.
            guard let a = m.items[i].action else { return then("nothing") }
            let to: AnyObject? = m.items[i].target ?? (b.responds(to: a) ? b : b.page.responds(to: a) ? b.page : win)
            if to === b, !b.validateMenuItem(m.items[i]) { return then("disabled") }
            then(NSApp.sendAction(a, to: to, from: m.items[i]) ? "ok" : "refused")
        case "numbers": b.counted(then)
        case "js": b.asks(w.dropFirst().joined(separator: " "), then)
        case "state": then(b.checked)
        case "sleep":
            // Has tabs that nobody looks at sleep after so many seconds.
            b.page.send("&", [w[1]])
            then("ok")
        case "tiles":
            then(BrowserWindow.open.map { "\($0.isAsleep ? "asleep " : "")\($0.page.isInFront ? "front" : "behind") \($0.page.count) tiles \($0.page.bytes >> 20) MB" }.joined(separator: " | "))
        case "tabs": then(BrowserWindow.open.map { ($0.window?.title ?? "") + ($0 === b ? " *" : "") }.joined(separator: " | "))
        case "draw":
            // The windows as they draw themselves, wherever they are.
            let file = w[1]
            for (i, w) in NSApp.windows.filter(\.isVisible).enumerated() {
                guard let v = w.contentView?.superview, let rep = v.bitmapImageRepForCachingDisplay(in: v.bounds) else { continue }
                v.cacheDisplay(in: v.bounds, to: rep)
                try? rep.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: file + "\(i).png"))
            }
            then("drawn")
        case "shot":
            let file = w[1]
            Task {
                var said = "saved"
                do {
                    let all = try await SCShareableContent.currentProcess
                    let mine = all.windows.filter { one in one.isOnScreen && one.frame.width > 100 && NSApp.windows.contains { $0.windowNumber == Int(one.windowID) } }.sorted { $0.frame.width * $0.frame.height > $1.frame.width * $1.frame.height }
                    for (k, x) in mine.prefix(4).enumerated() {
                        let c = SCStreamConfiguration()
                        (c.width, c.height) = (Int(x.frame.width * 2), Int(x.frame.height * 2))
                        let i = try await SCScreenshotManager.captureImage(contentFilter: SCContentFilter(desktopIndependentWindow: x), configuration: c)
                        try png(i)?.write(to: URL(fileURLWithPath: k == 0 ? file : file.replacingOccurrences(of: ".png", with: "-\(k).png")))
                    }
                    if mine.isEmpty { said = await MainActor.run { put(win, together: file) ? "saved from its layers" : "no window on screen" } }
                } catch {
                    // With the display asleep the system gives no pictures.
                    said = await MainActor.run { put(win, together: file) ? "saved without the system" : "\(error)" }
                }
                let s = said
                await MainActor.run { then(s) }
            }
        default: then("what?")
        }
    }
}
#endif
