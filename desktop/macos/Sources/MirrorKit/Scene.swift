import AppKit
import CoreGraphics
import Foundation

/// The windows on the screen, front to back, without the ones that are never
/// to be shown.
public struct Scene: Equatable, Sendable {
    public var windows: [Standing] = []
    public var screen: CGRect = .zero
    /// Every window there is, front to back, without the name of one that is
    /// not to be shown.
    var order: [Mark] = []

    struct Mark: Equatable, Sendable {
        var frame: CGRect
        var pid: Int32
        var id: UInt32?
    }

    /// Programs that hold secrets, by the names the system knows them by.
    /// Never read and never in a picture of the desktop, whatever is chosen.
    public static let secret: Set<String> = [
        "com.apple.Passwords", "com.apple.keychainaccess", "com.1password.1password",
        "com.agilebits.onepassword7", "com.bitwarden.desktop", "org.keepassxc.keepassxc",
        "com.dashlane.dashlanephonefinal", "com.lastpass.LastPass", "com.apple.systempreferences",
        "org.whispersystems.signal-desktop", "in.sinew.Enpass-Desktop", "me.proton.pass.electron",
    ]

    /// Whether anybody can see the screen. Behind a lock there is nothing on
    /// it to follow, and what was being read stays on the reader.
    public static var isLocked: Bool {
        let session = CGSessionCopyCurrentDictionary() as? [String: Any] ?? [:]
        return session["CGSSessionScreenIsLocked"] as? Bool == true
            || CGDisplayIsAsleep(CGMainDisplayID()) != 0
    }

    /// `only` limits the scene to some programs, for trying it out without
    /// looking at anything else on the screen.
    public static func now(never: Set<String> = [], only: Set<Int32> = []) -> Scene {
        var scene = Scene()
        let options: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
        let listed =
            CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]] ?? []
        var shown: [Standing] = []
        for window in listed {
            guard (window[kCGWindowLayer as String] as? Int) == 0,
                (window[kCGWindowAlpha as String] as? Double ?? 1) > 0.05,
                let id = window[kCGWindowNumber as String] as? UInt32,
                let pid = window[kCGWindowOwnerPID as String] as? Int32,
                let bounds = window[kCGWindowBounds as String] as? NSDictionary,
                let frame = CGRect(dictionaryRepresentation: bounds as CFDictionary),
                frame.width > 80, frame.height > 80
            else { continue }
            if !only.isEmpty && !only.contains(pid) { continue }
            let bundle = NSRunningApplication(processIdentifier: pid)?.bundleIdentifier ?? ""
            if pid == getpid() || secret.contains(bundle) || never.contains(bundle) {
                scene.order.append(Mark(frame: frame, pid: pid, id: nil))
                continue
            }
            scene.order.append(Mark(frame: frame, pid: pid, id: id))
            shown.append(
                Standing(
                    id: id, pid: pid, app: window[kCGWindowOwnerName as String] as? String ?? "",
                    title: window[kCGWindowName as String] as? String ?? "", frame: frame,
                    share: 0))
        }
        // The screen the front window is on. With two screens the owner is
        // looking at that one, and the other's windows are not in its way.
        scene.screen = screen(holding: shown.first?.frame ?? .zero)
        shown = shown.filter { $0.frame.intersects(scene.screen) }
        scene.windows = shown
        scene.joinPalettes()
        shown = scene.windows
        // A window that is not to be shown still covers what is behind it.
        let shares = Occlusion.shares(scene.order.map(\.frame), in: scene.screen)
        for index in shown.indices {
            shown[index].share = zip(scene.order, shares).reduce(0) { all, next in
                next.0.id == shown[index].id ? all + next.1 : all
            }
        }
        scene.windows = shown
        return scene
    }

    /// Makes the small windows a program puts over its own into parts of the
    /// one they are over. An offer to translate the page, or the list under a
    /// field, is a window to the system and a part of the page to the owner:
    /// a click in it chooses the page.
    mutating func joinPalettes() {
        let small = Policy.least * screen.width * screen.height
        for index in order.indices {
            let palette = order[index]
            guard palette.id != nil, palette.frame.width * palette.frame.height < small,
                let under = order[(index + 1)...].first(where: {
                    $0.pid == palette.pid && $0.frame.intersects(palette.frame)
                        && $0.frame.width * $0.frame.height >= small
                })
            else { continue }
            windows.removeAll { $0.id == palette.id }
            order[index].id = under.id
        }
    }

    /// The window in front at a point, or nothing when that is one that is
    /// not to be shown.
    func window(at point: CGPoint) -> UInt32? {
        order.first { $0.frame.contains(point) }?.id
    }

    /// The scene without some of its windows, which go on covering what is
    /// behind them.
    func without(_ ids: Set<UInt32>) -> Scene {
        var scene = self
        scene.windows.removeAll { ids.contains($0.id) }
        for index in scene.order.indices {
            if let id = scene.order[index].id, ids.contains(id) { scene.order[index].id = nil }
        }
        return scene
    }

    private static func screen(holding frame: CGRect) -> CGRect {
        var count: UInt32 = 0
        var displays = [CGDirectDisplayID](repeating: 0, count: 8)
        CGGetActiveDisplayList(8, &displays, &count)
        let screens = displays.prefix(Int(count)).map { CGDisplayBounds($0) }
        let centre = CGPoint(x: frame.midX, y: frame.midY)
        return screens.first { $0.contains(centre) } ?? screens.first ?? .zero
    }
}
