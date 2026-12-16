import AppKit
import CobaltKit
import SwiftUI

/// Drawing every state of the app to a file, so each can be looked at
/// without arranging for it to happen.
///
/// `Cobalt --render-states DIR` builds the same window the app shows, over
/// the same record, fed by the same client and decoding; only the server is
/// a script. The window is never put on screen. Its views are asked to draw
/// themselves into a bitmap, which needs no permission to record the screen
/// and no one at the keyboard.
///
/// What that cannot show is whatever the window server composes rather than
/// the views: on recent systems the glass of the sidebar and the toolbar,
/// and whatever is drawn through it. Asked to draw themselves, the
/// sidebar's rows draw nothing, the chosen segment of a control in the
/// toolbar loses its word, the button that hides the sidebar comes out
/// white on white, and the search field loses what was typed into it or,
/// in a narrow window, the symbol on the button it becomes. Those are put
/// back here, each from the thing the app itself made and each said for
/// what it is in `Glass` below, so that an image of the window can be read
/// as the window. The glass itself is not imitated.
///
/// A sheet cannot be hung on a window that is not on screen, so the sheet
/// that connects an app to an account is drawn by itself, as the questions
/// are.
@MainActor
enum Renderer {
    struct Size {
        var name: String
        var width: CGFloat
        var height: CGFloat
    }

    /// The smallest the window goes and the size it opens at.
    static let sizes = [
        Size(name: "narrow", width: MainWindow.smallest.width, height: MainWindow.smallest.height),
        Size(name: "wide", width: MainWindow.usual.width, height: MainWindow.usual.height),
    ]

    /// `height` draws the window at its usual width and that height and at
    /// no other size, for looking at what a place has below where the
    /// window ends.
    ///
    /// `kinds` keeps the run to some of the four images a state has, named
    /// as their files end: `wide-light`, `narrow-dark`. A look through
    /// every state does not need all four of each.
    static func run(into directory: URL, only: String?, scale: CGFloat, height: CGFloat? = nil, kinds: Set<String>? = nil) async -> Int32 {
        let sizes = height.map { [Size(name: "tall", width: MainWindow.usual.width, height: $0)] } ?? sizes
        do {
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        } catch {
            FileHandle.standardError.write(Data("cannot create \(directory.path): \(error.localizedDescription)\n".utf8))
            return 1
        }
        var failed = 0
        var written = 0
        for scenario in Scenarios.all where only.map({ scenario.name.contains($0) }) ?? true {
            for dark in [false, true] {
                let appearance = dark ? "dark" : "light"
                // A state with one image for each appearance is drawn when
                // any image of that appearance was asked for.
                if let kinds, !kinds.contains(where: { $0.hasSuffix(appearance) }) { continue }
                do {
                    if scenario.question != nil {
                        let staged = await scenario.stage()
                        defer { staged.close() }
                        guard let alert = scenario.question?(staged.store) else { throw Problem.nothingToDraw }
                        alert.window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
                        alert.layout()
                        let file = directory.appendingPathComponent("\(scenario.name)-sheet-\(appearance).png")
                        try await capture(alert.window, scale: scale, to: file)
                        written += 1
                        continue
                    }
                    if scenario.surface != .window {
                        let staged = await scenario.stage()
                        defer { staged.close() }
                        let window = lone(scenario.surface, of: staged)
                        window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
                        let file = directory.appendingPathComponent("\(scenario.name)-\(appearance).png")
                        defer { window.contentViewController = nil }
                        if scenario.late != nil {
                            // The window is up before its server. It is
                            // laid out as it is then, so that whatever it
                            // asks for on opening is asked for with nobody
                            // to answer, and drawn once the server is there.
                            for _ in 0..<60 where staged.store.link != .connected {
                                window.layoutIfNeeded()
                                window.displayIfNeeded()
                                try await Task.sleep(nanoseconds: 50_000_000)
                            }
                        }
                        try await capture(window, scale: scale, to: file, whole: true)
                        written += 1
                        continue
                    }
                    for size in sizes where kinds?.contains("\(size.name)-\(appearance)") ?? true {
                        let staged = await scenario.stage()
                        defer { staged.close() }
                        let window = MainWindow.make(store: staged.store, desk: staged.desk)
                        window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
                        window.setContentSize(NSSize(width: size.width, height: size.height))
                        let file = directory.appendingPathComponent("\(scenario.name)-\(size.name)-\(appearance).png")
                        defer { window.contentViewController = nil }
                        try await capture(window, scale: scale, to: file, staged: staged)
                        written += 1
                    }
                } catch {
                    failed += 1
                    FileHandle.standardError.write(Data("\(scenario.name) (\(appearance)) did not render: \(error)\n".utf8))
                }
            }
        }
        print("\(written) images in \(directory.path)\(failed == 0 ? "" : ", \(failed) states failed")")
        return failed == 0 && written > 0 ? 0 : 1
    }

    enum Problem: Error { case noFrame, noBitmap, blank, nothingToDraw }

    /// A window for one of the things that is not the main window, sized
    /// to what is in it.
    private static func lone(_ surface: Scenarios.Surface, of staged: Scenarios.Staged) -> NSWindow {
        if case .settings(let tab) = surface {
            return SettingsWindow.make(store: staged.store, desk: staged.desk, opening: tab)
        }
        let sheet: AnyView
        if case .readerSettings(let name) = surface {
            sheet = AnyView(ReaderSettingsSheet(name: name))
        } else {
            sheet = AnyView(ConnectSheet())
        }
        let host = NSHostingController(rootView: sheet
            .environmentObject(staged.store)
            .environmentObject(staged.desk)
            .environment(\.controlActiveState, .key))
        host.sizingOptions = [.preferredContentSize]
        // A sheet has no title bar, and a window with one would leave a
        // bare strip above what the sheet says.
        let window = NSWindow(contentViewController: host)
        window.styleMask = [.borderless]
        return window
    }

    /// `whole` is for a window with no sidebar and no toolbar of the main
    /// window's kind, where all of the image is counted when it is asked
    /// whether anything was drawn.
    static func capture(_ window: NSWindow, scale: CGFloat, to file: URL, whole entire: Bool = false, staged: Scenarios.Staged? = nil) async throws {
        // The views lay themselves out and their tasks run over a few turns
        // of the run loop. A scripted server answers at once, so a few
        // short waits are enough for the window to reach the state it will
        // stay in.
        for _ in 0..<4 {
            window.layoutIfNeeded()
            window.displayIfNeeded()
            try await Task.sleep(nanoseconds: 70_000_000)
        }
        guard let frame = window.contentView?.superview else { throw Problem.noFrame }
        let bounds = frame.bounds
        func bitmap() -> NSBitmapImageRep? {
            let bitmap = NSBitmapImageRep(
                bitmapDataPlanes: nil,
                pixelsWide: Int((bounds.width * scale).rounded()),
                pixelsHigh: Int((bounds.height * scale).rounded()),
                bitsPerSample: 8,
                samplesPerPixel: 4,
                hasAlpha: true,
                isPlanar: false,
                colorSpaceName: .deviceRGB,
                bytesPerRow: 0,
                bitsPerPixel: 0
            )
            bitmap?.size = bounds.size
            return bitmap
        }
        guard let drawn = bitmap(), let whole = bitmap() else { throw Problem.noBitmap }
        frame.cacheDisplay(in: bounds, to: drawn)
        var side: Glass.Side?
        if let staged { side = await Glass.sidebar(of: window, in: frame, staged: staged, scale: scale) }

        // Where no view drew, the bitmap is clear. On screen that is where
        // the window's own background shows, so that is what is put there.
        guard let context = NSGraphicsContext(bitmapImageRep: whole) else { throw Problem.noBitmap }
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = context
        (window.appearance ?? NSApp.effectiveAppearance).performAsCurrentDrawingAppearance {
            NSColor.windowBackgroundColor.setFill()
            NSRect(origin: .zero, size: bounds.size).fill()
        }
        drawn.draw(in: NSRect(origin: .zero, size: bounds.size), from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: false, hints: nil)
        if staged != nil {
            (window.appearance ?? NSApp.effectiveAppearance).performAsCurrentDrawingAppearance {
                side?.draw()
                Glass.restoreToolbar(of: window, in: frame, over: drawn)
            }
        }
        NSGraphicsContext.restoreGraphicsState()

        guard let png = whole.representation(using: .png, properties: [:]) else { throw Problem.noBitmap }
        // The file is written whatever is in it, so there is something to
        // look at. A place that drew nothing is then reported as a failure,
        // because a state that silently rendered as an empty pane is what
        // this mode exists to catch.
        try png.write(to: file)
        guard hasDetail(whole, below: entire ? 0 : Int(54 * scale), fromLeft: entire ? 0 : 3) else { throw Problem.blank }
    }

    /// Whether anything was drawn beneath the toolbar, in the part of the
    /// window the place fills. A place whose layout has failed still has a
    /// title bar and a toolbar above an empty pane, so they are not counted.
    /// Every pixel is read, because a place with one line of small grey
    /// text in it is easily missed by a sample.
    private static func hasDetail(_ bitmap: NSBitmapImageRep, below toolbar: Int, fromLeft tenths: Int) -> Bool {
        guard let data = bitmap.bitmapData, bitmap.bitsPerPixel == 32 else { return true }
        let left = bitmap.pixelsWide * tenths / 10
        let first = min(toolbar, bitmap.pixelsHigh / 2)
        var seen = Set<UInt32>()
        for y in first..<bitmap.pixelsHigh {
            let row = data + y * bitmap.bytesPerRow
            for x in left..<bitmap.pixelsWide {
                let pixel = row + x * 4
                seen.insert(UInt32(pixel[0]) << 16 | UInt32(pixel[1]) << 8 | UInt32(pixel[2]))
                if seen.count > 12 { return true }
            }
        }
        return false
    }

    /// Puts one state on screen as a real window, for looking at what the
    /// compositor adds. Not used by the render; a person runs it.
    static func show(_ name: String, narrow: Bool, dark: Bool) async -> Bool {
        guard let scenario = Scenarios.all.first(where: { $0.name == name }) else { return false }
        let staged = await scenario.stage(rendering: false)
        let size = narrow ? sizes[0] : sizes[1]
        if let alert = scenario.question?(staged.store) {
            alert.window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            alert.layout()
            alert.window.center()
            alert.window.orderFrontRegardless()
            print("window \(alert.window.windowNumber)")
            fflush(stdout)
        } else {
            let window = scenario.surface == .window ? MainWindow.make(store: staged.store, desk: staged.desk) : lone(scenario.surface, of: staged)
            window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            if scenario.surface == .window { window.setContentSize(NSSize(width: size.width, height: size.height)) }
            window.center()
            window.orderFrontRegardless()
            shown.append(window)
            print("window \(window.windowNumber)")
            fflush(stdout)
        }
        kept.append(staged)
        return true
    }

    private static var shown: [NSWindow] = []
    private static var kept: [Scenarios.Staged] = []
}

/// What the main window's glass takes with it when the window is drawn to
/// a file, put back from what the app made.
///
/// None of this is in the app. It exists so that an image of the window
/// shows the places down its side and the choice made in its toolbar, which
/// on screen the system draws and here it does not. What is put back is
/// kept to what can be had from the app's own views: the sidebar is the
/// app's sidebar view drawn in a window with no glass and set on the rows
/// the window's own sidebar laid out, the word in the toolbar is the
/// control's own label, what is in the search field is the field's own
/// text, and the buttons get the system's own symbols for them.
/// Three things are made up, and are a likeness and not a record: the grey
/// behind the place that is open, which stands in for the system's
/// highlight, the accent colour on the sidebar's symbols, which the system
/// gives them on screen and a drawing to a file does not, and the grey of
/// the two toolbar symbols, which is matched by eye to the ones beside
/// them.
@MainActor
enum Glass {
    struct Side {
        var picture: NSBitmapImageRep
        var rect: NSRect
        /// The part of the window the sidebar has, which the picture is
        /// kept inside.
        var pane: NSRect
        var chosen: NSRect?
        /// The window under its toolbar, when a file is held over it. What
        /// the window lays over itself then is over the sidebar as well,
        /// and a sidebar put back afterwards would sit on top of it.
        var covered: NSRect?

        func draw() {
            NSGraphicsContext.current?.saveGraphicsState()
            defer { NSGraphicsContext.current?.restoreGraphicsState() }
            pane.clip()
            picture.draw(in: rect, from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: false, hints: nil)
            if let chosen {
                // Laid over the row and not under it, because the list
                // paints its own ground. Thin enough to leave the words
                // as dark as they were.
                NSColor.labelColor.withAlphaComponent(0.09).setFill()
                NSBezierPath(roundedRect: chosen, xRadius: 8, yRadius: 8).fill()
            }
            if let covered {
                NSColor.windowBackgroundColor.withAlphaComponent(DropOverlay.wash).setFill()
                pane.fill(using: .sourceOver)
                let edge = NSBezierPath(roundedRect: covered.insetBy(dx: DropOverlay.inset + 1, dy: DropOverlay.inset + 1), xRadius: 10, yRadius: 10)
                edge.lineWidth = 2
                edge.setLineDash([8, 6], count: 2, phase: 0)
                NSColor.controlAccentColor.setStroke()
                edge.stroke()
            }
        }
    }

    /// The sidebar as the app's own view draws it, and where in the window
    /// it goes: the first pane of the split view, under the toolbar.
    static func sidebar(of window: NSWindow, in frame: NSView, staged: Scenarios.Staged, scale: CGFloat) async -> Side? {
        guard let content = window.contentView, let split = first(NSSplitView.self, in: content),
              let pane = split.arrangedSubviews.first, pane.frame.width > 40, !pane.isHidden else { return nil }
        var rect = unflipped(pane.convert(pane.bounds, to: frame), in: frame)
        // The list starts under the toolbar, as it does on screen.
        let top = frame.bounds.height - window.contentLayoutRect.maxY
        rect.size.height -= top
        guard rect.height > 40 else { return nil }
        let kept = rect
        // Taller than the pane by more than the picture is ever moved, so
        // that moving it up leaves no strip bare at the foot.
        rect.origin.y -= 60
        rect.size.height += 60

        let host = NSHostingView(rootView: Sidebar(selection: .constant(nil))
            .environmentObject(staged.store)
            .environmentObject(staged.desk)
            .environment(\.controlActiveState, .key))
        let alone = NSWindow(contentRect: NSRect(origin: .zero, size: rect.size), styleMask: [.borderless], backing: .buffered, defer: false)
        alone.appearance = window.appearance
        alone.contentView = host
        for _ in 0..<2 {
            alone.layoutIfNeeded()
            alone.displayIfNeeded()
            try? await Task.sleep(nanoseconds: 50_000_000)
        }
        guard let picture = NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: Int((rect.width * scale).rounded()), pixelsHigh: Int((rect.height * scale).rounded()),
            bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0
        ) else { return nil }
        picture.size = rect.size
        host.cacheDisplay(in: host.bounds, to: picture)

        // The window's own sidebar has laid its rows out even though it
        // does not draw them. The picture is moved to put its rows exactly
        // on those, and the row of the place that is open is the one that
        // gets the highlight.
        func rows(in view: NSView, of whole: NSView) -> [NSRect] {
            all(NSTableRowView.self, in: view)
                .map { unflipped($0.convert($0.bounds, to: whole), in: whole) }
                .sorted { $0.maxY > $1.maxY }
        }
        let real = rows(in: pane, of: frame)
        // Group headings occupy a row but have no symbol to tint.
        var headings = Set<Int>()
        var toolRows = [PanelApp: Int]()
        var row = Place.allCases.count
        for group in staged.store.toolGroups {
            headings.insert(row)
            row += 1
            for tool in group.tools {
                toolRows[tool] = row
                row += 1
            }
        }
        let drawn = rows(in: host, of: host).enumerated().filter { !headings.contains($0.offset) }.map(\.element)
        (window.appearance ?? NSApp.effectiveAppearance).performAsCurrentDrawingAppearance {
            tint(picture, rows: drawn, scale: scale)
        }
        if let first = real.first, let same = drawn.first {
            rect.origin.y += first.minY - (same.minY + rect.minY)
            rect.origin.x += first.minX - (same.minX + rect.minX)
        }
        var chosen: NSRect?
        let open: Int?
        if let app = staged.store.panel {
            open = toolRows[app]
        } else {
            open = Place.allCases.firstIndex(of: staged.store.place)
        }
        if let index = open, real.indices.contains(index) {
            chosen = real[index].insetBy(dx: 10, dy: 0)
        }
        alone.contentView = nil
        return Side(picture: picture, rect: rect, pane: kept, chosen: chosen, covered: staged.desk.dropping ? NSRect(x: 0, y: 0, width: frame.bounds.width, height: frame.bounds.height - top) : nil)
    }

    /// Gives the symbols in front of the places the accent colour.
    ///
    /// A sidebar's symbols take the accent colour on screen. Drawn to a
    /// file they come out black, in either appearance, whatever tint the
    /// list is given. How dark each dot of a symbol is against the ground
    /// beside it says how much of the dot the symbol covers, and that much
    /// of the accent colour is put there instead.
    private static func tint(_ picture: NSBitmapImageRep, rows: [NSRect], scale: CGFloat) {
        guard let data = picture.bitmapData, picture.bitsPerPixel == 32,
              let accent = NSColor.controlAccentColor.usingColorSpace(.deviceRGB) else { return }
        let ink = [accent.redComponent, accent.greenComponent, accent.blueComponent].map { Double($0) * 255 }
        for row in rows {
            let top = max(Int(((picture.size.height - row.maxY) * scale).rounded()), 0)
            let bottom = min(Int(((picture.size.height - row.minY) * scale).rounded()), picture.pixelsHigh)
            // From the row's leading edge to where its words start.
            let left = max(Int(((row.minX + 14) * scale).rounded()), 0)
            let right = min(Int(((row.minX + 42) * scale).rounded()), picture.pixelsWide)
            guard top < bottom, left < right else { continue }
            let ground = data + top * picture.bytesPerRow + left * 4
            let paper = [Double(ground[0]), Double(ground[1]), Double(ground[2])]
            guard let lightest = paper.max(), lightest > 0 else { continue }
            for y in top..<bottom {
                for x in left..<right {
                    let dot = data + y * picture.bytesPerRow + x * 4
                    let covered = 1 - min(Double(max(dot[0], dot[1], dot[2])) / lightest, 1)
                    guard covered > 0.02 else { continue }
                    for part in 0..<3 {
                        dot[part] = UInt8((paper[part] * (1 - covered) + ink[part] * covered).rounded())
                    }
                }
            }
        }
    }

    /// The word on the chosen segment of a toolbar control, what is typed
    /// in the search field or the symbol on the button it becomes, and the
    /// symbol on the button that hides the sidebar.
    static func restoreToolbar(of window: NSWindow, in frame: NSView, over drawn: NSBitmapImageRep) {
        for control in all(NSSegmentedControl.self, in: frame) where control.segmentCount > 0 {
            let rect = unflipped(control.convert(control.bounds, to: frame), in: frame)
            let each = rect.width / CGFloat(control.segmentCount)
            let font = NSFont.systemFont(ofSize: control.font?.pointSize ?? NSFont.systemFontSize, weight: .semibold)
            // In the light appearance only the chosen segment's word is
            // lost. In the dark one the others come out black on black.
            let dark = NSAppearance.currentDrawing().bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
            for segment in 0..<control.segmentCount where dark || segment == control.selectedSegment {
                guard let label = control.label(forSegment: segment), !label.isEmpty else { continue }
                let words = NSAttributedString(string: label, attributes: [.font: font, .foregroundColor: NSColor.labelColor])
                let size = words.size()
                words.draw(at: NSPoint(
                    x: rect.minX + each * (CGFloat(segment) + 0.5) - size.width / 2,
                    y: rect.midY - size.height / 2
                ))
            }
        }
        // What has been typed into the search field is drawn out of place
        // and, in the dark appearance, black on black. It is painted over
        // with the field's own colour, taken from beside it, and written
        // again where the field shows it on screen.
        for field in all(NSSearchField.self, in: frame) where !field.stringValue.isEmpty && !field.isHidden {
            let whole = unflipped(field.convert(field.bounds, to: frame), in: frame)
            let text = unflipped(field.convert(field.searchTextBounds, to: frame), in: frame)
            let words = NSAttributedString(string: field.stringValue, attributes: [
                .font: field.font ?? NSFont.systemFont(ofSize: NSFont.systemFontSize),
                .foregroundColor: NSColor.labelColor,
            ])
            let size = words.size()
            let scale = CGFloat(drawn.pixelsWide) / max(frame.bounds.width, 1)
            let ground = drawn.colorAt(
                x: Int((text.maxX - 2) * scale),
                y: Int((frame.bounds.height - whole.midY) * scale)
            )
            if let ground {
                ground.setFill()
                NSRect(x: text.minX - 2, y: whole.minY + 4, width: min(size.width + 12, text.width - 6), height: whole.height - 8).fill()
            }
            words.draw(at: NSPoint(x: text.minX + 2, y: whole.midY - size.height / 2))
        }
        let light = NSAppearance.currentDrawing().bestMatch(from: [.aqua, .darkAqua]) != .darkAqua
        // In a narrow window the search field is a button, which fades in
        // after the toolbar is laid out. A drawing made part of the way
        // through shows it faint or not at all, and which it is changes
        // from one run to the next, so the button is drawn here as it
        // stands once it has settled.
        for field in all(NSSearchField.self, in: frame) where field.isHidden {
            guard let button = field.superview, !button.isHidden else { continue }
            let rect = unflipped(button.convert(button.bounds, to: frame), in: frame)
            let scale = CGFloat(drawn.pixelsWide) / max(frame.bounds.width, 1)
            let ground = drawn.colorAt(
                x: Int((rect.midX - 14) * scale),
                y: Int((frame.bounds.height - rect.midY) * scale)
            )
            let symbol = NSImage(systemSymbolName: "magnifyingglass", accessibilityDescription: nil)?
                .withSymbolConfiguration(NSImage.SymbolConfiguration(pointSize: 15, weight: .medium).applying(.init(paletteColors: [light ? Self.resting : .labelColor])))
            guard let ground, let symbol else { continue }
            ground.setFill()
            NSRect(x: rect.midX - 11, y: rect.midY - 11, width: 22, height: 22).fill()
            let size = symbol.size
            symbol.draw(in: NSRect(x: rect.midX - size.width / 2, y: rect.midY - size.height / 2, width: size.width, height: size.height))
        }
        // The dark appearance draws the sidebar's button as it should.
        for item in window.toolbar?.items ?? [] where light && item.itemIdentifier.rawValue.hasSuffix("toggleSidebar") {
            guard let button = item.view, button.window === window else { continue }
            let rect = unflipped(button.convert(button.bounds, to: frame), in: frame)
            let symbol = NSImage(systemSymbolName: "sidebar.left", accessibilityDescription: nil)?
                .withSymbolConfiguration(NSImage.SymbolConfiguration(pointSize: 15, weight: .medium).applying(.init(paletteColors: [Self.resting])))
            guard let symbol else { continue }
            let size = symbol.size
            symbol.draw(in: NSRect(x: rect.midX - size.width / 2, y: rect.midY - size.height / 2, width: size.width, height: size.height))
        }
    }

    /// The grey the toolbar gives its symbols in a light window that is not
    /// in front, which is what every drawing to a file is of.
    private static let resting = NSColor.black.withAlphaComponent(0.62)

    private static func unflipped(_ rect: NSRect, in view: NSView) -> NSRect {
        guard view.isFlipped else { return rect }
        return NSRect(x: rect.minX, y: view.bounds.height - rect.maxY, width: rect.width, height: rect.height)
    }

    private static func first<Kind: NSView>(_ kind: Kind.Type, in view: NSView) -> Kind? {
        all(kind, in: view).first
    }

    private static func all<Kind: NSView>(_ kind: Kind.Type, in view: NSView) -> [Kind] {
        var found: [Kind] = []
        var waiting = [view]
        while !waiting.isEmpty {
            let next = waiting.removeFirst()
            if let match = next as? Kind { found.append(match) }
            waiting.append(contentsOf: next.subviews)
        }
        return found
    }
}
