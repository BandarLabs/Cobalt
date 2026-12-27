import AppKit

final class App: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_: Notification) {
        menus()
        let given = CommandLine.arguments.dropFirst().first { !$0.hasPrefix("-") }
        BrowserWindow.show(given.flatMap(address) ?? "https://news.ycombinator.com/")
        NSApp.activate(ignoringOtherApps: true)
    }
    func applicationShouldTerminateAfterLastWindowClosed(_: NSApplication) -> Bool { true }

    @objc func newWindow(_: Any?) { BrowserWindow.show(nil) }
    @objc func switchAds(_ item: NSMenuItem) {
        Engine.shared.leavesOutAds.toggle()
        item.state = Engine.shared.leavesOutAds ? .on : .off
    }
    @objc func clearCookies(_: Any?) { Engine.shared.clearCookies() }

    private func menus() {
        let bar = NSMenu()
        func menu(_ title: String, _ items: [NSMenuItem]) {
            let top = NSMenuItem(), m = NSMenu(title: title)
            items.forEach(m.addItem)
            top.submenu = m
            bar.addItem(top)
        }
        func item(_ title: String, _ what: Selector?, _ key: String = "", _ mods: NSEvent.ModifierFlags = .command, to: AnyObject? = nil) -> NSMenuItem {
            let i = NSMenuItem(title: title, action: what, keyEquivalent: key)
            (i.keyEquivalentModifierMask, i.target) = (mods, to)
            return i
        }
        let ads = item("Leave Out Ads and Tracking", #selector(switchAds), to: self)
        ads.state = .on
        menu("Browse", [
            item("About Browse", #selector(NSApplication.orderFrontStandardAboutPanel(_:))), .separator(),
            item("Hide Browse", #selector(NSApplication.hide(_:)), "h"), .separator(),
            item("Quit Browse", #selector(NSApplication.terminate(_:)), "q"),
        ])
        menu("File", [
            item("New Tab", #selector(NSResponder.newWindowForTab(_:)), "t"),
            item("New Window", #selector(newWindow), "n", to: self),
            item("Open Location…", #selector(BrowserWindow.openLocation), "l"), .separator(),
            item("Close Tab", #selector(NSWindow.performClose(_:)), "w"),
        ])
        menu("Edit", [
            item("Undo", Selector(("undo:")), "z"), .separator(),
            item("Cut", #selector(NSText.cut(_:)), "x"), item("Copy", #selector(NSText.copy(_:)), "c"),
            item("Paste", #selector(NSText.paste(_:)), "v"), item("Select All", #selector(NSText.selectAll(_:)), "a"),
        ])
        menu("View", [
            item("Reload", #selector(BrowserWindow.reloadPage), "r"), .separator(),
            item("Zoom In", #selector(BrowserWindow.zoomIn), "+"), item("Zoom Out", #selector(BrowserWindow.zoomOut), "-"),
            item("Actual Size", #selector(BrowserWindow.zoomReset), "0"), .separator(), ads, .separator(),
            item("Open This Page in Chrome", #selector(BrowserWindow.openInChrome), "k", [.command, .shift]),
        ])
        menu("History", [
            item("Back", #selector(BrowserWindow.goBack), "["), item("Forward", #selector(BrowserWindow.goForward), "]"),
            .separator(), item("Clear Cookies", #selector(clearCookies), to: self),
        ])
        menu("Window", [
            item("Minimize", #selector(NSWindow.performMiniaturize(_:)), "m"), item("Zoom", #selector(NSWindow.performZoom(_:))),
        ])
        NSApp.mainMenu = bar
        NSApp.windowsMenu = bar.items.last?.submenu
    }
}

let app = NSApplication.shared
let delegate = App()
app.delegate = delegate
app.setActivationPolicy(.regular)
app.run()
