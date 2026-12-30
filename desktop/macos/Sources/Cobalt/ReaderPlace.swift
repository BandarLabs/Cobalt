import AppKit
import CobaltKit
import SwiftUI

/// The Reader place: the reader that is plugged in, what stands between it
/// and Cobalt, the plan before anything is written, and the work itself.
struct ReaderPlace: View {
    @EnvironmentObject private var store: Companion
    @EnvironmentObject private var desk: Desk

    var body: some View {
        Group {
            if let errand = store.errand.open {
                ErrandPane(errand: errand)
            } else if let job = store.reader.job {
                JobPane(job: job)
            } else if desk.addingReader, let state = store.state, state.blocked.isEmpty {
                ConnectReader(tap: (state.attached ?? 0) > state.readers.count)
            } else if store.state == nil {
                EmptyState("Looking for a reader.") {
                    ProgressView()
                }
            } else if store.awaitingReader, store.chosen == .none {
                // Cobalt was installed from here and the reader has not
                // been found since. The window was closed in between, and
                // this is where it was.
                Flow("Reconnect your Kobo") {
                    ReaderDrawing(model: "", screen: .blank, present: false)
                } content: {
                    LookAgainCauses(stage: .notFound)
                } buttons: {
                    LookAgainButtons(stage: .notFound)
                }
            } else {
                switch store.chosen {
                case .none:
                    NoReader()
                case .several(let readers):
                    SeveralReaders(readers: readers)
                case .one(let reader, _):
                    if let open = store.reader.plan, open.volume == reader.volume {
                        PlanPane(reader: reader, plan: open.plan)
                    } else if let open = store.reader.repair, open.volume == reader.volume {
                        RepairPane(reader: reader, plan: open.plan)
                    } else {
                        OneReader(reader: reader)
                    }
                }
            }
        }
        // A newly connected, writable Kobo goes straight to the read-only
        // review. Closing it must not reopen it on every state refresh.
        .task(id: desk.addingReader ? nil : store.chosen.reader?.volume) {
            guard !desk.rendering, !desk.addingReader else { return }
            await store.prepareFirstInstall()
        }
        .sheet(isPresented: Binding(
            get: { desk.readerSettings != nil && !desk.rendering },
            set: { if !$0 { desk.readerSettings = nil } }
        )) {
            if let name = desk.readerSettings {
                ReaderSettingsSheet(name: name)
                    .environmentObject(store)
                    .environmentObject(desk)
            }
        }
        .onChange(of: store.chosen.reader?.menuCorner) { corner in
            if let corner { UserDefaults.standard.set(corner, forKey: "menuCorner") }
        }
        .toolbar {
            ToolbarItemGroup(placement: .primaryAction) {
                if !store.saved.isEmpty, !desk.addingReader, store.reader.job == nil,
                   store.reader.plan == nil, store.reader.repair == nil, store.errand.open == nil,
                   !store.awaitingReader {
                    Button { desk.startAdding(store) } label: {
                        Label("Add Reader".cobaltText, systemImage: "plus")
                    }
                    .labelStyle(.titleAndIcon)
                    .disabled(store.reader.planning || store.reader.ejecting)
                    .help("Set up another Kobo with this Mac".cobaltText)
                }
                if case .one(_, let among) = store.chosen, !among.isEmpty, store.reader.job == nil {
                    Button {
                        store.chooseAnother()
                    } label: {
                        Label("Choose Another Reader".cobaltText, systemImage: "arrow.left.arrow.right")
                    }
                    .help("Choose a different Kobo".cobaltText)
                }
                if let reader = store.chosen.reader, store.computer?.ejects == true {
                    Button {
                        Task { await store.eject(volume: reader.volume) }
                    } label: {
                        Label("Eject".cobaltText, systemImage: "eject")
                    }
                    .help(InterfaceLanguage.format("Eject the {0} so it can be unplugged", "\(reader.model)"))
                    .disabled(store.reader.ejecting || store.running.contains { $0.kind == .reader })
                }
            }
        }
    }
}

/// What to do when no reader is showing, which depends on why.
private struct NoReader: View {
    @EnvironmentObject private var store: Companion

    var body: some View {
        switch Advice.absence(store.state) {
        case .blocked(let volume):
            let advice = Privacy.blocked(volume: volume, origin: store.origin, language: InterfaceLanguage.presentation)
            EmptyState(advice.headline, message: advice.detail) {
                ReaderShell(screen: .blank)
            } actions: {
                Button(advice.button.cobaltText) { NSWorkspace.shared.open(advice.settings) }
            }
        case .unconnected:
            ConnectReader(tap: true)
        case .none, .present:
            absent

        }
    }

    /// A first connection needs a USB cable. Saved readers can use Wi-Fi.
    @ViewBuilder
    private var absent: some View {
        if store.saved.isEmpty {
            ConnectReader(tap: false)
        } else {
            ReaderOverview()
        }
    }
}

private struct SeveralReaders: View {
    @EnvironmentObject private var store: Companion
    var readers: [Reader]

    var body: some View {
        Page {
            Masthead(InterfaceLanguage.format("{0} readers are connected.", "\(readers.count)")) {
                HStack(alignment: .top, spacing: 20) {
                    ForEach(readers) { reader in
                        ReaderShell(screen: shellScreen(of: reader), width: 104)
                    }
                }
            }
            .padding(.top, 28)
            .padding(.bottom, 4)
            Sections {
                Section {
                    ForEach(readers) { reader in
                        LabeledContent {
                            Button("Choose".cobaltText) { store.choose(volume: reader.volume) }
                                .accessibilityLabel(InterfaceLanguage.format("Choose the {0}, {1}", "\(reader.model)", "\(diskName(of: reader))"))
                        } label: {
                            Text(reader.model)
                            Text(summary(of: reader))
                        }
                    }
                }
            }
        }
    }

    /// What tells two readers apart: what is on each, and the name its disk
    /// has in the Finder. The name and not where it is mounted, which is a
    /// path and means nothing to someone choosing between two readers.
    private func summary(of reader: Reader) -> String {
        "\(Chrome.cobalt(on: reader)) · \(diskName(of: reader))"
    }

    private func diskName(of reader: Reader) -> String {
        URL(fileURLWithPath: reader.volume).lastPathComponent
    }
}

/// One reader: what it is, where it stands, and what can be done with it.
private struct OneReader: View {
    @EnvironmentObject private var store: Companion
    var reader: Reader

    var body: some View {
        let advice = Advice.standing(of: reader, on: store.computer, language: InterfaceLanguage.presentation)
        Page {
            ReaderHeader(screen: shellScreen(of: reader)) {
                Text(reader.model).font(Faces.reader(26)).accessibilityAddTraits(.isHeader)
                Label("Connected via USB".cobaltText, systemImage: "cable.connector")
                    .font(.headline)
                if let name = reader.savedAs {
                    Text(InterfaceLanguage.format("Saved as “{0}”", "\(name)")).foregroundStyle(.secondary)
                }
                if advice.primary == .install, reader.cobalt == nil, !locked {
                    Text("Review what Cobalt will install before making changes.".cobaltText)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if !reader.supported, reader.cobalt == nil {
                    Text("Installation unavailable".cobaltText).font(.headline)
                    if store.computer?.ejects == true {
                        Button("Eject Kobo".cobaltText) { Task { await store.eject(volume: reader.volume) } }
                            .controlSize(.large)
                            .disabled(store.reader.ejecting || !store.running.isEmpty)
                    }
                } else if advice.primary != nil || linking || updatesComputer {
                    primaryActions(advice).controlSize(.large).padding(.top, 6)
                } else if reader.cobalt != nil {
                    Button("Manage Apps".cobaltText) { store.place = .apps }
                        .buttonStyle(.borderedProminent)
                        .controlSize(.large)
                        .padding(.top, 6)
                }
            }
            Sections {
                notices(advice)
                about(advice)
                // The setting is changed over Wi-Fi under the name this
                // computer saved the reader as, so a reader never saved has
                // no switch.
                if reader.cobalt != nil, let name = savedName {
                    Section {
                        KeepWifiOn(name: name)
                    }
                }
                if reader.cobalt != nil, !store.dictionary.unknownToServer {
                    DictionariesSection(target: .cable(reader))
                }
                SavedReaders()
            }
        }
    }

    private var linking: Bool { store.needsLinking(reader) }
    private var locked: Bool { reader.writable == false }

    private var savedName: String? {
        reader.savedAs ?? store.saved.first { $0.volume == reader.volume }?.name
    }

    /// A reader in order is its facts and its buttons. A sentence is added
    /// only when something cannot be done, and it is the reason.
    @ViewBuilder
    private func notices(_ advice: ReaderAdvice) -> some View {
        let attached = store.state?.attached ?? 0
        let another = attached > (store.state?.readers.count ?? 0)
        // What repair found, unless the reader is already described as
        // damaged. One line is enough to say something is wrong; the plan
        // says the rest.
        let finding = reader.cobaltProblem == nil ? (reader.repair.first(where: \.fixable) ?? reader.repair.first) : nil
        let untested = advice.primary != nil ? (reader.untested ?? "") : ""
        if !advice.reason.isEmpty || linking || !untested.isEmpty || locked || another || finding != nil || !store.reader.error.isEmpty {
            Section {
                if !advice.reason.isEmpty {
                    if !reader.supported, reader.cobalt == nil {
                        if reader.refusal?.contains("cannot start Cobalt") == true {
                            Notice("Your Kobo’s firmware can’t open Cobalt from the Kobo menu.".cobaltText,
                                   detail: "Nothing was installed. You can eject your Kobo and keep using it as usual.", kind: .caution)
                        } else {
                            Notice(Said.sentence(reader.refusal), detail: "Nothing was installed. You can safely eject your Kobo.", kind: .caution)
                        }
                    } else {
                        Notice(advice.reason, kind: reader.cobaltProblem == nil ? .plain : .caution)
                    }
                }
                if linking {
                    Notice("Pair this Mac with your Kobo to send files.".cobaltText)
                }
                if !untested.isEmpty {
                    Notice(Said.sentence(untested), kind: .caution)
                }
                if locked {
                    Notice(Storage.readOnly, kind: .caution)
                }
                if another {
                    Notice("Tap Connect on your other Kobo to see it here.".cobaltText)
                }
                if let finding {
                    Notice(finding.said, kind: .caution)
                }
                if !store.reader.error.isEmpty {
                    Notice(store.reader.error, kind: .caution)
                }
            }
        }
    }

    @ViewBuilder
    private func about(_ advice: ReaderAdvice) -> some View {
        Section("About".cobaltText) {
            if let firmware = reader.firmware, !firmware.isEmpty {
                fact("Firmware", firmware)
            }
            fact("Cobalt", cobalt)
            fact("On this Mac", store.computer?.release.map { "Cobalt \($0)" } ?? "No release")
            if reader.cobalt != nil || reader.backup != nil {
                LabeledContent("Last backup".cobaltText) {
                    Text(Advice.lastBackup(reader.backup, language: InterfaceLanguage.presentation))
                        .monospacedDigit()
                    if reader.cobalt != nil {
                        // Reading only, so a reader mounted read-only can
                        // still be backed up.
                        Button("Back Up Now".cobaltText) { Task { await store.backUpReader() } }
                            .controlSize(.small)
                            .disabled(store.reader.planning)
                            .help("The Books and Articles folders on your Kobo drive are outside this backup. Copy them separately.".cobaltText)
                    }
                }
            }
            if let free = reader.freeBytes {
                fact("Free space", Advice.fileSize(free))
            }
            if repairs || advice.removable || (advice.repair && !linking) {
                LabeledContent("Maintenance".cobaltText) {
                    if repairs {
                        Button("Repair…".cobaltText) { Task { await store.openRepairPlan() } }
                    }
                    if advice.removable || (advice.repair && !linking) {
                        Menu("More Actions".cobaltText) {
                            if advice.repair, !linking {
                                Button("Install Again…".cobaltText) { plan(false) }
                            }
                            if advice.removable {
                                Button("Remove Cobalt…".cobaltText, role: .destructive) { plan(true) }
                            }
                        }
                        .fixedSize()
                    }
                }
                .disabled(locked || store.reader.planning)
            }
        }
    }

    private var cobalt: String {
        if let problem = reader.cobaltProblem, !problem.isEmpty { return "Damaged" }
        guard let cobalt = reader.cobalt else { return "Not installed" }
        return "\(cobalt.cobaltVersion)\(cobalt.channel.map { ", \($0) channel" } ?? "")"
    }

    private func fact(_ name: String, _ value: String) -> some View {
        LabeledContent(name) {
            Text(value)
                .monospacedDigit()
                .textSelection(.enabled)
        }
    }

    private var updatesComputer: Bool {
        reader.standing == .ahead && store.computer?.update?.running == true
    }

    private var repairs: Bool { reader.repair.contains(where: \.fixable) }

    private func primaryActions(_ advice: ReaderAdvice) -> some View {
        HStack(spacing: 8) {
            if store.reader.planning {
                ProgressView()
                    .controlSize(.small)
                    .accessibilityLabel("Reading what would change".cobaltText)
            }
            switch advice.primary {
            case .install:
                Button("Review Installation…".cobaltText) { plan(false) }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
                    .disabled(locked)
            case .update:
                Button(InterfaceLanguage.format("Update to {0}…", "\(store.computer?.release ?? "")")) { plan(false) }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
                    .disabled(locked)
            case nil:
                if linking {
                    Button("Pair This Mac…".cobaltText) { plan(false) }
                        .buttonStyle(.borderedProminent)
                        .keyboardShortcut(.defaultAction)
                        .disabled(locked)
                }
            }
            if updatesComputer {
                Button("Update Cobalt on This Mac…".cobaltText) { store.open(errand: .update) }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
            }
        }
        .disabled(store.reader.planning)
    }

    private func plan(_ undo: Bool) {
        Task { await store.openPlan(undo: undo) }
    }
}

/// The readers this computer is linked to, each by the name it sends to.
///
/// Each row ends in the round button with three dots that a row of known
/// networks ends in, with the same two things under it: a new name, and
/// forgetting. The same two are on the row's own menu.
struct SavedReaders: View {
    var showScan = true
    @EnvironmentObject private var store: Companion
    @EnvironmentObject private var desk: Desk

    var body: some View {
        if !store.saved.isEmpty {
            Section("Saved Readers".cobaltText) {
                if store.chosen != .none, !store.reader.scanError.isEmpty {
                    Notice(store.reader.scanError, kind: .caution)
                }
                ForEach(store.saved) { link in
                    LabeledContent {
                        HStack(spacing: 14) {
                            if let battery = battery(of: link) {
                                BatteryLevel(battery: battery)
                            }
                            Button {
                                openSettings(of: link)
                            } label: {
                                Image(systemName: "gearshape")
                            }
                            .buttonStyle(.borderless)
                            .help(InterfaceLanguage.format("Settings for “{0}”", "\(link.name)"))
                            .accessibilityLabel(InterfaceLanguage.format("Settings for {0}", "\(link.name)"))
                            Menu {
                                choices(for: link)
                            } label: {
                                Image(systemName: "ellipsis.circle")
                            }
                            .menuStyle(.borderlessButton)
                            .menuIndicator(.hidden)
                            .fixedSize()
                            .help(InterfaceLanguage.format("Rename or forget “{0}”", "\(link.name)"))
                            .accessibilityLabel(InterfaceLanguage.format("Options for {0}", "\(link.name)"))
                        }
                    } label: {
                        Text(link.name)
                        if let status = status(of: link) {
                            Text(status)
                        }
                    }
                    .contextMenu { choices(for: link) }
                }
                if showScan, store.saved.contains(where: { $0.volume == nil }) {
                    HStack { Spacer(); ScanButton() }
                }
            }
        }
    }

    @ViewBuilder
    private func choices(for link: SavedLink) -> some View {
        Button("Settings…".cobaltText) { openSettings(of: link) }
        Divider()
        ReaderOptions(link: link)
    }

    private func openSettings(of link: SavedLink) {
        desk.settingsTab = .display
        desk.readerSettings = link.name
    }

    /// The battery the last look read, beside the address it read it at.
    /// A reader plugged in is described by its cable, and its reading from
    /// Wi-Fi is not shown, because it is from before the cable.
    private func battery(of link: SavedLink) -> Battery? {
        guard link.volume == nil, case .at(_, let battery, _) = store.reader.onWifi[link.name] else { return nil }
        return battery
    }

    private func status(of link: SavedLink) -> String? {
        if link.volume != nil { return "Connected via USB" }
        switch store.reader.onWifi[link.name] {
        case .looking: return "Looking for your Kobo…"
        case .at(_, _, .cable): return "Connected via USB"
        case .at(let address, _, let route): return InterfaceLanguage.format("On {0} at {1}", "\(route.name)", "\(address)")
        case .missing: return "Offline"
        case nil: return nil
        }
    }
}

/// Whether the Kobo reader keeps Wi-Fi on while the reader is idle in it.
///
/// Setup no longer turns this on, because Cobalt wakes back into itself and
/// sends wait until the reader answers. An owner who wants sends to arrive
/// while the reader sits in the Kobo reader can still choose it here. The
/// state is read from the reader each time the row appears, and the switch
/// only offers a change when that reading succeeded.
struct KeepWifiOn: View {
    @EnvironmentObject private var store: Companion
    var name: String

    private static let title = "Keep Wi-Fi on"

    private var setting: WifiSetting? { store.reader.wifi[name] }

    private var read: ReaderWifi? {
        if case .read(let wifi) = setting { return wifi }
        return nil
    }

    /// Why the switch cannot be changed now, in the words the place already
    /// uses for a reader that does not answer.
    private var reason: String? {
        switch setting {
        case .unread(let sentence): return sentence
        case .read(let wifi) where !wifi.supported: return "This Kobo’s firmware doesn’t support this setting."
        case .read(let wifi) where wifi.on == nil: return "Couldn’t read the Wi-Fi setting. Try again."
        default: return nil
        }
    }

    /// What the switch does, and when a change is still waiting for the
    /// Kobo reader to start, that too.
    private var said: String {
        let what = "Receive files while the Kobo reader is idle. This uses more battery."
        guard read?.pendingRestart == true else { return what }
        return what + " Takes effect the next time the Kobo reader starts."
    }

    var body: some View {
        Group {
            if setting == nil || setting == .reading {
                LabeledContent(Self.title) {
                    ProgressView()
                        .controlSize(.small)
                        .accessibilityLabel("Reading the Wi-Fi setting".cobaltText)
                }
            } else {
                Toggle(isOn: Binding(
                    get: { read?.on ?? false },
                    set: { on in Task { await store.setWifi(on, of: name) } }
                )) {
                    Text(Self.title)
                    Text(reason ?? said)
                }
                .disabled(store.reader.wifiChanging || read?.supported != true || read?.on == nil)
            }
        }
        .task(id: name) { await store.readWifi(of: name) }
    }
}

/// A saved reader's battery as the row shows it: the system's symbol and the
/// level, the way the system lists a device's battery beside its name.
struct BatteryLevel: View {
    var battery: Battery

    var body: some View {
        HStack(spacing: 5) {
            Image(systemName: Chrome.batterySymbol(battery))
                .imageScale(.large)
            Text("\(battery.percent)%")
                .monospacedDigit()
        }
        .foregroundStyle(battery.charging ? Color.green : battery.percent <= 15 ? Color.red : Color.secondary)
        .help(InterfaceLanguage.format("Battery {0}, when last connected", "\(Chrome.battery(battery))"))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(InterfaceLanguage.format("Battery {0}", "\(Chrome.battery(battery))"))
    }
}

extension Companion {
    /// Where the menu is on the reader last seen plugged in, kept for the
    /// steps shown after it has been unplugged.
    var lastMenuCorner: String? {
        UserDefaults.standard.string(forKey: "menuCorner")
    }
}

extension Questions {
    static func renaming(_ name: String) -> (NSAlert, NSTextField) {
        let alert = NSAlert()
        alert.messageText = InterfaceLanguage.format("Rename “{0}”", "\(name)")
        alert.addButton(withTitle: "Rename".cobaltText)
        alert.addButton(withTitle: "Cancel".cobaltText)
        let field = NSTextField(string: name)
        field.frame = NSRect(x: 0, y: 0, width: 228, height: 22)
        field.setAccessibilityLabel("New name")
        alert.accessoryView = field
        alert.window.initialFirstResponder = field
        return (alert, field)
    }

    static func forgetting(_ name: String) -> NSAlert {
        let alert = NSAlert()
        alert.messageText = InterfaceLanguage.format("Forget “{0}”?", "\(name)")
        alert.informativeText = "This Mac will stop sending files to your Kobo. Cobalt will stay installed.".cobaltText
        alert.addButton(withTitle: "Forget".cobaltText)
        alert.addButton(withTitle: "Cancel".cobaltText)
        alert.buttons.first?.hasDestructiveAction = true
        return alert
    }

    static func askToRename(_ name: String, store: Companion) {
        let (alert, field) = renaming(name)
        guard let window = NSApp.keyWindow ?? NSApp.mainWindow else { return }
        alert.beginSheetModal(for: window) { response in
            Task { @MainActor in
                let new = field.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
                guard response == .alertFirstButtonReturn, !new.isEmpty, new != name else { return }
                await store.rename(saved: name, to: new)
            }
        }
    }

    static func askToForget(_ name: String, store: Companion) {
        guard let window = NSApp.keyWindow ?? NSApp.mainWindow else { return }
        forgetting(name).beginSheetModal(for: window) { response in
            guard response == .alertFirstButtonReturn else { return }
            Task { await store.forget(saved: name) }
        }
    }
}
