import AppKit
import CobaltKit
import SwiftUI

/// The Settings window: what is chosen once for the app and not done to a
/// reader.
///
/// Setting up a browser was a place in the sidebar beside Reader and Apps.
/// It is done once per browser and then never looked at, which is what a
/// settings window is for, and leaving it in the sidebar made a quarter of
/// the window's places something nobody visits twice. Sending with the
/// window closed moved here with it for the same reason.
@MainActor
enum SettingsWindow {
    enum Tab: String, CaseIterable {
        case general, browsers

        var title: String {
            switch self {
            case .general: return "General".cobaltText
            case .browsers: return "Browsers".cobaltText
            }
        }

        var symbol: String {
            switch self {
            case .general: return "gearshape"
            case .browsers: return "globe"
            }
        }
    }

    static let width: CGFloat = 540

    /// Builds the window. The app shows the one it gets and the render mode
    /// draws the one it gets to a file, as with the main window.
    static func make(store: Companion, desk: Desk, opening tab: Tab) -> NSWindow {
        let tabs = SettingsTabs()
        tabs.tabStyle = .toolbar
        for tab in Tab.allCases {
            let host = NSHostingController(rootView: pane(tab, store: store, desk: desk) { [weak tabs] height in
                tabs?.pane(tab.rawValue, isTall: height)
            })
            // The window is sized here, from the height each pane says it
            // needs, and not by the hosting controller: left to it, a pane
            // taller than the screen would be a window taller than the
            // screen.
            host.sizingOptions = []
            // The tab controller names the window after the selected
            // pane's own title, so each pane has one.
            host.title = tab.title
            let item = NSTabViewItem(viewController: host)
            item.label = tab.title
            item.identifier = tab.rawValue
            item.image = NSImage(systemSymbolName: tab.symbol, accessibilityDescription: nil)
            tabs.addTabViewItem(item)
        }
        tabs.selectedTabViewItemIndex = Tab.allCases.firstIndex(of: tab) ?? 0
        let window = NSWindow(contentViewController: tabs)
        window.setContentSize(NSSize(width: width, height: 200))
        window.styleMask = [.titled, .closable, .miniaturizable]
        window.toolbarStyle = .preference
        window.title = tab.title
        window.isReleasedWhenClosed = false
        window.tabbingMode = .disallowed
        return window
    }

    static func show(_ tab: Tab, in window: NSWindow) {
        guard let tabs = window.contentViewController as? NSTabViewController else { return }
        tabs.selectedTabViewItemIndex = Tab.allCases.firstIndex(of: tab) ?? 0
        window.title = tab.title
    }

    private static func pane(_ tab: Tab, store: Companion, desk: Desk, tall: @escaping @MainActor (CGFloat) -> Void) -> AnyView {
        let pane: AnyView
        switch tab {
        case .general: pane = AnyView(SettingsPane(tall: tall) { GeneralSettings() })
        case .browsers: pane = AnyView(SettingsPane(tall: tall) { BrowserSettings() })
        }
        let placed = pane
            .frame(width: width)
            .environmentObject(store)
            .environmentObject(desk)
        return desk.rendering ? AnyView(placed.environment(\.controlActiveState, .key)) : AnyView(placed)
    }
}

/// The window's tabs. The system's own controller does everything a
/// settings window does but two things every settings window on the system
/// does: name the window after the pane that is open, and be as tall as
/// that pane.
private final class SettingsTabs: NSTabViewController {
    /// How tall each pane has said its content is.
    private var heights: [String: CGFloat] = [:]

    override func tabView(_ tabView: NSTabView, didSelect tabViewItem: NSTabViewItem?) {
        super.tabView(tabView, didSelect: tabViewItem)
        if let label = tabViewItem?.label { view.window?.title = label }
        fit()
    }

    override func viewWillAppear() {
        super.viewWillAppear()
        // The window is made before it has a pane to name it after, and
        // the controller would otherwise leave it Untitled.
        if let label = tabView.selectedTabViewItem?.label { view.window?.title = label }
        fit()
    }

    func pane(_ name: String, isTall height: CGFloat) {
        guard heights[name] != height else { return }
        heights[name] = height
        fit()
    }

    /// Makes the window as tall as the open pane, from the top down so the
    /// title bar stays where it is. A pane with more in it than the screen
    /// has room for stops short of the screen's height and scrolls.
    private func fit() {
        guard let window = view.window,
              let name = tabViewItems.indices.contains(selectedTabViewItemIndex) ? tabViewItems[selectedTabViewItemIndex].identifier as? String : nil,
              let wanted = heights[name], wanted > 0 else { return }
        let room = (window.screen ?? NSScreen.main)?.visibleFrame.height ?? 800
        let height = min(wanted, max(240, room - 160))
        let framed = window.frameRect(forContentRect: NSRect(x: 0, y: 0, width: SettingsWindow.width, height: height))
        var frame = window.frame
        guard abs(frame.height - framed.height) > 0.5 || abs(frame.width - framed.width) > 0.5 else { return }
        frame.origin.y += frame.height - framed.height
        frame.size = framed.size
        window.setFrame(frame, display: true, animate: window.isVisible && !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion)
    }
}

/// One pane of Settings: a grouped form that says how tall it is, in a
/// scroll view for the day it is taller than the screen.
private struct SettingsPane<Content: View>: View {
    var tall: @MainActor (CGFloat) -> Void
    @ViewBuilder var content: Content

    var body: some View {
        ScrollView {
            Form {
                content
            }
            .formStyle(.grouped)
            .scrollDisabled(true)
            .fixedSize(horizontal: false, vertical: true)
            .background {
                GeometryReader { proxy in
                    Color.clear.preference(key: PaneHeight.self, value: proxy.size.height)
                }
            }
        }
        .onPreferenceChange(PaneHeight.self) { height in
            Task { @MainActor in tall(height) }
        }
    }
}

private struct PaneHeight: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = max(value, nextValue()) }
}

/// The system limits -s to AC power and releases it when the app exits,
/// even after a crash. The display and screen lock keep their own timers.
@MainActor
final class MacAvailability: ObservableObject {
    private static let preference = "stayAwakeOnPower"
    private var assertion: Process?
    @Published private(set) var enabled = false
    @Published private(set) var failed = false

    func restore() {
        if UserDefaults.standard.bool(forKey: Self.preference) { set(true) }
    }

    func set(_ on: Bool) {
        failed = false
        if on && assertion == nil {
            let process = Process()
            process.executableURL = URL(fileURLWithPath: "/usr/bin/caffeinate")
            process.arguments = ["-s", "-w", String(ProcessInfo.processInfo.processIdentifier)]
            process.terminationHandler = { [weak self] ended in
                Task { @MainActor in
                    guard let self, self.assertion === ended else { return }
                    self.assertion = nil
                    self.enabled = false
                    self.failed = true
                }
            }
            do {
                try process.run()
                assertion = process
            } catch {
                failed = true
                return
            }
        } else if !on {
            stop()
        }
        enabled = on
        UserDefaults.standard.set(on, forKey: Self.preference)
    }

    func stop() {
        let process = assertion
        assertion = nil
        if process?.isRunning == true { process?.terminate() }
    }
}

private struct AvailabilitySettings: View {
    @ObservedObject var availability: MacAvailability

    var body: some View {
        Section {
            Toggle("Keep this Mac awake while plugged in".cobaltText, isOn: Binding(
                get: { availability.enabled }, set: { availability.set($0) }
            ))
            if availability.failed {
                Notice("Couldn’t keep this Mac awake. Try turning the setting on again.".cobaltText, kind: .caution)
            }
        } footer: {
            Text("Leave Cobalt open to use your Kobo away from home over Tailscale. Your display can sleep. Keep the lid open on a MacBook.".cobaltText)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

/// What is chosen for the app as a whole: whether it goes on sending with
/// its window closed, and which release of itself this computer has.
struct GeneralSettings: View {
    @AppStorage(InterfaceLanguage.key) private var interfaceLanguage = "en"
    @EnvironmentObject private var desk: Desk
    @EnvironmentObject private var store: Companion

    var body: some View {
        Group {
            Section { LanguageSetting() }
            Section {
                sending
            } footer: {
                if store.send.info?.background?.supported == true {
                    Text("Send queued items when your Kobo reconnects, even if Cobalt is closed.".cobaltText)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            AvailabilitySettings(availability: desk.availability)
            Section("Software on This Mac".cobaltText) {
                LabeledContent("Cobalt on this Mac".cobaltText, value: version)
                if let release = store.computer?.release {
                    LabeledContent("USB installer".cobaltText, value: "Cobalt \(release)")
                }
                macUpdate
            }
        }
        .environment(\.locale, Locale(identifier: interfaceLanguage))
        // Settings can be opened before the kobo command has answered, and
        // stays open while it is started again. A load asked for with no
        // server behind the window comes back with nothing, so it is asked
        // for again each time the window gets one.
        .task(id: store.link == .connected) { await store.loadSend() }
    }

    @ViewBuilder
    private var sending: some View {
        if let background = store.send.info?.background, background.supported {
            Toggle("Send in the background".cobaltText, isOn: Binding(
                get: { background.on },
                set: { on in Task { await store.setBackgroundSending(on) } }
            ))
            .disabled(store.send.settingBackground)
            if !store.send.backgroundProblem.isEmpty {
                Notice(store.send.backgroundProblem, kind: .caution)
            }
        } else if store.send.info != nil {
            // A kobo command from before sending could go on in the
            // background. The switch would do nothing, so it is not drawn
            // as one.
            LabeledContent("Send in the background".cobaltText, value: "Not available".cobaltText)
        } else if let problem = store.send.infoProblem {
            Notice(problem.sentence, kind: .caution) {
                Button("Try Again".cobaltText) { Task { await store.loadSend() } }
            }
        } else {
            LabeledContent("Send in the background".cobaltText) {
                ProgressView().controlSize(.small)
            }
        }
    }

    private var version: String {
        let number = store.appVersion ?? store.computer?.kobo ?? "Unknown".cobaltText
        guard let update = store.computer?.update, update.running, update.installed == number else { return number }
        return "\(number) · \(update.channel.capitalized.cobaltText)"
    }

    @ViewBuilder
    private var macUpdate: some View {
        switch store.macUpdateState {
        case .ready, .updating:
            HStack {
                Spacer(minLength: 0)
                Button(store.macUpdateState == .updating ? "Show Progress…".cobaltText : "Update Cobalt…".cobaltText) {
                    (NSApp.delegate as? AppDelegate)?.updateComputer(nil)
                }
            }
        case .connecting:
            ProgressView("Connecting to the Mac helper…".cobaltText).controlSize(.small)
        case .disconnected(let lost):
            if case .missing = lost.reason {
                installation(lost.headline(in: InterfaceLanguage.presentation))
            } else {
                LabeledContent(lost.headline(in: InterfaceLanguage.presentation)) {
                    Button("Reconnect".cobaltText) { Task { await store.start() } }
                }
            }
        case .busy:
            Text("You can check for updates when the reader check finishes.".cobaltText)
        case .reopen(let update):
            LabeledContent(InterfaceLanguage.format("Cobalt {0} is ready to open.", "\(update.installed)")) {
                if update.app != nil {
                    Button("Restart Cobalt".cobaltText) { Relaunch.open(update) }
                } else {
                    Text("Quit and reopen Cobalt to finish updating.".cobaltText)
                }
            }
        case .unmanaged:
            installation("This copy can’t update itself.")
        case .incompatible:
            installation("This app and its Mac helper are incompatible.")
        }
    }

    private func installation(_ reason: String) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(reason.cobaltText).fontWeight(.medium)
            if let app = desk.installedApp {
                Text("Switch to the installed copy to check for updates. This window will close.".cobaltText)
                    .foregroundStyle(.secondary)
                Button(InterfaceLanguage.format("Open Cobalt {0}", "\(app.version)")) { (NSApp.delegate as? AppDelegate)?.relaunch(app.url) }
            } else {
                Text("Use the Mac installer to get Cobalt and enable updates.".cobaltText)
                    .foregroundStyle(.secondary)
                SwiftUI.Link("Installation Instructions", destination: URL(string: "https://bandarlabs.github.io/Cobalt/#mac")!)
            }
        }
        .fixedSize(horizontal: false, vertical: true)
    }
}

/// Send to Kobo in each browser found, and the one step each still needs.
struct BrowserSettings: View {
    @EnvironmentObject private var store: Companion

    var body: some View {
        Group {
            if store.browser.problem != nil || store.browser.refusal != nil {
                Section {
                    if let problem = store.browser.problem {
                        Notice(problem.sentence, kind: .caution) {
                            Button("Try Again".cobaltText) { Task { await store.loadBrowsers() } }
                        }
                    }
                    if let refusal = store.browser.refusal {
                        Notice(refusal.sentence, kind: .caution)
                    }
                }
            }
            if let list = store.browser.list {
                if list.isEmpty {
                    Section {
                        Text("Install Chrome, Edge, Brave, Chromium or Firefox to use Send to Kobo.".cobaltText)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                } else {
                    ForEach(Array(list.enumerated()), id: \.element.id) { index, browser in
                        BrowserSection(browser: browser, first: index == 0)
                    }
                }
            } else if store.browser.problem == nil {
                Section {
                    HStack(spacing: 8) {
                        ProgressView().controlSize(.small)
                        Text("Looking for browsers.".cobaltText).foregroundStyle(.secondary)
                    }
                }
            }
        }
        // Asked for again each time the window gets a server, for the
        // reason given in the General pane.
        .task(id: store.link == .connected) { await store.loadBrowsers() }
    }
}

/// One browser: whether Send to Kobo is in it, the button that changes
/// that, and whatever is left to do in the browser itself.
private struct BrowserSection: View {
    @EnvironmentObject private var store: Companion
    var browser: Browser
    /// The first browser's section is headed for all of them.
    var first: Bool
    @State private var copied = false

    var body: some View {
        let step = Advice.browserStep(browser.step, title: browser.title)
        let said = store.browser.said[browser.id] ?? ""
        Section {
            LabeledContent {
                if store.browser.busy == browser.id {
                    ProgressView().controlSize(.small)
                }
                Button(browser.setUp ? "Remove".cobaltText : "Set Up".cobaltText) {
                    Task { await store.change(browser: browser, setUp: !browser.setUp) }
                }
                .disabled(store.browser.busy != nil)
                // What is being set up is said here, where it is set up,
                // and nowhere above the list.
                .help(browser.setUp ? InterfaceLanguage.format("Remove Send to Kobo from {0}", "\(browser.title)") : InterfaceLanguage.format("Send pages, links and selected text from {0}’s shortcut menu", "\(browser.title)"))
                .accessibilityLabel(browser.setUp ? InterfaceLanguage.format("Remove Send to Kobo from {0}", "\(browser.title)") : InterfaceLanguage.format("Set up Send to Kobo in {0}", "\(browser.title)"))
            } label: {
                BrowserLabel(browser: browser)
                Text(Chrome.browserState(browser).cobaltText)
            }
            if browser.setUp, !browser.contacted, !step.instruction.isEmpty {
                VStack(alignment: .leading, spacing: 8) {
                    Prose(step.paths.isEmpty ? step.instruction : InterfaceLanguage.format("In {0}, finish setup. {1}", "\(browser.title)", step.instruction.cobaltText))
                    ForEach(step.paths, id: \.self) { path in
                        HStack(alignment: .firstTextBaseline, spacing: 8) {
                            CodeLine(path)
                            Spacer(minLength: 0)
                            Button(copied ? "Copied".cobaltText : "Copy".cobaltText) {
                                NSPasteboard.general.clearContents()
                                NSPasteboard.general.setString(path, forType: .string)
                                copied = true
                                Task {
                                    try? await Task.sleep(nanoseconds: 2_000_000_000)
                                    copied = false
                                }
                            }
                            .controlSize(.small)
                            .accessibilityLabel("Copy the folder’s path".cobaltText)
                            // The folder is under a hidden one, so the
                            // browser's picker does not list it. Finder
                            // shows it once it is selected there.
                            Button("Show in Finder".cobaltText) {
                                NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
                            }
                            .controlSize(.small)
                        }
                    }
                    ForEach(step.notes, id: \.self) { note in
                        Text(note.cobaltText)
                            .font(.callout)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
            if !said.isEmpty {
                Text(said.cobaltText)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        } header: {
            if first {
                Text("Send to Kobo".cobaltText)
            }
        }
    }
}
