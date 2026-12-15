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
            } else if desk.addingReader, store.state != nil {
                AddReader()
            } else if store.state == nil {
                EmptyState("Looking for a reader.") {
                    ProgressView()
                }
            } else if store.awaitingReader, store.chosen == .none {
                // Cobalt was installed from here and the reader has not
                // been found since. The window was closed in between, and
                // this is where it was.
                Flow("The reader has not been found on Wi-Fi yet.") {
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
                if case .one(_, let among) = store.chosen, !among.isEmpty, store.reader.job == nil {
                    Button {
                        store.chooseAnother()
                    } label: {
                        Label("Choose Another Reader", systemImage: "arrow.left.arrow.right")
                    }
                    .help("Choose another of the readers that are connected")
                }
                if let reader = store.chosen.reader, store.computer?.ejects == true {
                    Button {
                        Task { await store.eject(volume: reader.volume) }
                    } label: {
                        Label("Eject", systemImage: "eject")
                    }
                    .help("Eject the \(reader.model) so it can be unplugged")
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
            let advice = Privacy.blocked(volume: volume, origin: store.origin)
            EmptyState(advice.headline, message: advice.detail) {
                ReaderShell(screen: .blank)
            } actions: {
                Button(advice.button) { NSWorkspace.shared.open(advice.settings) }
            }
        case .unconnected:
            Centred {
                Masthead("The reader is plugged in but has not connected.", message: "Tap Connect on its screen, or unplug the cable and plug it in again if the question has gone.") {
                    ReaderShell(screen: .connect)
                }
                TimelineView(.periodic(from: .now, by: 2)) { _ in
                    if store.connectStuck {
                        SaidView(blocks: FirstRun.connectCauses.map { .item($0) })
                            .frame(maxWidth: 440, alignment: .leading)
                            .padding(.horizontal, Metrics.margin)
                    }
                }
            }
        case .none, .present:
            absent
                .task { await store.lookForSavedReaders() }
        }
    }

    /// With nothing saved there is nothing but the picture and what to do,
    /// in the middle of the pane. With readers saved the same picture heads
    /// the list of them.
    @ViewBuilder
    private var absent: some View {
        let near = onWifi
        let title = near.map { $0.cable ? "\($0.name) is on the cable." : "\($0.name) is on Wi-Fi." } ?? "No reader is connected."
        let message = switch near?.cable {
        case nil: "Plug in your Kobo with a cable that carries data and tap Connect on its screen."
        case true?: "Send and apps reach it over the cable while it is plugged in."
        case false?: "Send and Cobalt updates reach it over Wi-Fi. Only a first install of Cobalt needs a cable that carries data."
        }
        if store.saved.isEmpty {
            Centred {
                Masthead(title, message: message) {
                    shell(near: near?.name)
                }
                if !store.reader.notice.isEmpty {
                    Notice(store.reader.notice, kind: .done)
                        .frame(maxWidth: 440)
                        .padding(.horizontal, Metrics.margin)
                }
            }
        } else {
            Page {
                Masthead(title, message: message) {
                    shell(near: near?.name)
                }
                .padding(.top, 28)
                .padding(.bottom, 4)
                Sections {
                    if !store.reader.notice.isEmpty || !store.reader.error.isEmpty {
                        Section {
                            if !store.reader.notice.isEmpty {
                                Notice(store.reader.notice, kind: .done)
                            }
                            if !store.reader.error.isEmpty {
                                Notice(store.reader.error, kind: .caution)
                            }
                        }
                    }
                    SavedReaders()
                }
            }
        }
    }

    /// A saved reader found on Wi-Fi is there, with Cobalt on it, so it is
    /// drawn as a plugged-in one is, showing the launcher. The dashed
    /// outline is for when no reader can be reached at all.
    @ViewBuilder
    private func shell(near: String?) -> some View {
        if near != nil {
            ReaderShell(screen: .launcher)
        } else {
            ReaderShell(screen: .blank, present: false, width: ReaderShell.absent)
        }
    }

    /// The first saved reader that answered, by name, and whether it
    /// answered down its cable.
    private var onWifi: (name: String, cable: Bool)? {
        for link in store.saved {
            if case .at(_, _, let cable) = store.reader.onWifi[link.name] { return (link.name, cable) }
        }
        return nil
    }
}

/// Two readers or more: nothing is done until one is chosen.
private struct SeveralReaders: View {
    @EnvironmentObject private var store: Companion
    var readers: [Reader]

    var body: some View {
        Page {
            Masthead("\(readers.count) readers are connected.") {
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
                            Button("Choose") { store.choose(volume: reader.volume) }
                                .accessibilityLabel("Choose the \(reader.model), \(diskName(of: reader))")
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
        let advice = Advice.standing(of: reader, on: store.computer)
        Page {
            Masthead(reader.model, message: Chrome.connection(of: reader)) {
                ReaderShell(screen: shellScreen(of: reader))
            }
            .padding(.top, 28)
            .padding(.bottom, 4)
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
                    Notice(advice.reason, kind: reader.cobaltProblem == nil ? .plain : .caution)
                }
                if linking {
                    Notice("This computer has not been linked to this reader, so it cannot send to it.")
                }
                if !untested.isEmpty {
                    Notice(Said.sentence(untested))
                }
                if locked {
                    Notice(Storage.readOnly, kind: .caution)
                }
                if another {
                    Notice("Another Kobo is plugged in and has not connected. Tap Connect on its screen to see it here.")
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
        Section("About") {
            if let firmware = reader.firmware, !firmware.isEmpty {
                fact("Firmware", firmware)
            }
            fact("Cobalt", cobalt)
            fact("This computer has", store.computer?.release.map { "Cobalt \($0)" } ?? "No release")
            if reader.cobalt != nil || reader.backup != nil {
                LabeledContent("Last backup") {
                    Text(Advice.lastBackup(reader.backup))
                        .monospacedDigit()
                    if reader.cobalt != nil {
                        // Reading only, so a reader mounted read-only can
                        // still be backed up.
                        Button("Back Up Now") { Task { await store.backUpReader() } }
                            .controlSize(.small)
                            .disabled(store.reader.planning)
                    }
                }
            }
            if let free = reader.freeBytes {
                fact("Free space", Advice.fileSize(free))
            }
            if hasActions(advice) {
                actions(advice)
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

    private func hasActions(_ advice: ReaderAdvice) -> Bool {
        advice.primary != nil || linking || advice.repair || updatesComputer || advice.removable || repairs
    }

    /// What can be done to the reader, in one row at the foot of its facts.
    /// The thing an owner most likely came to do is last and filled in, as
    /// the button that carries on is in a sheet. Taking Cobalt off is first
    /// and furthest from it.
    private func actions(_ advice: ReaderAdvice) -> some View {
        HStack(spacing: 8) {
            if store.reader.planning {
                ProgressView()
                    .controlSize(.small)
                    .accessibilityLabel("Reading what would change")
            }
            Spacer(minLength: 0)
            if advice.removable {
                Button("Remove Cobalt…", role: .destructive) { plan(true) }
                    .disabled(locked)
            }
            if repairs {
                Button("Repair…") { Task { await store.openRepairPlan() } }
                    .disabled(locked)
            }
            if advice.repair, !linking {
                Button("Install Again…") { plan(false) }
                    .disabled(locked)
            }
            switch advice.primary {
            case .install:
                Button("Install Cobalt…") { plan(false) }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
                    .disabled(locked)
            case .update:
                Button("Update to \(store.computer?.release ?? "")…") { plan(false) }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
                    .disabled(locked)
            case nil:
                if linking {
                    Button("Link This Computer…") { plan(false) }
                        .buttonStyle(.borderedProminent)
                        .keyboardShortcut(.defaultAction)
                        .disabled(locked)
                }
            }
            if updatesComputer {
                Button("Update This Computer…") { store.open(errand: .update) }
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
    @EnvironmentObject private var store: Companion
    @EnvironmentObject private var desk: Desk

    var body: some View {
        if !store.saved.isEmpty {
            Section("Saved Readers") {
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
                            .help("Settings for “\(link.name)”")
                            .accessibilityLabel("Settings for \(link.name)")
                            Menu {
                                choices(for: link)
                            } label: {
                                Image(systemName: "ellipsis.circle")
                            }
                            .menuStyle(.borderlessButton)
                            .menuIndicator(.hidden)
                            .fixedSize()
                            .help("Rename or forget “\(link.name)”")
                            .accessibilityLabel("Options for \(link.name)")
                        }
                    } label: {
                        Text(link.name)
                        if let status = status(of: link) {
                            Text(status)
                        }
                    }
                    .contextMenu { choices(for: link) }
                }
                HStack(spacing: 8) {
                    Spacer(minLength: 0)
                    if store.saved.contains(where: { $0.volume == nil }) {
                        Button("Scan for Devices") { Task { await store.lookForSavedReaders(again: true) } }
                            .disabled(store.reader.onWifi.values.contains(.looking))
                            .help("Scan this Wi-Fi for the saved Kobos")
                    }
                    Button("Add Another Reader…") { desk.addingReader = true }
                }
            }
        }
    }

    @ViewBuilder
    private func choices(for link: SavedLink) -> some View {
        Button("Settings…") { openSettings(of: link) }
        Divider()
        Button("Rename…") { Questions.askToRename(link.name, store: store) }
        Button("Forget…", role: .destructive) { Questions.askToForget(link.name, store: store) }
    }

    private func openSettings(of link: SavedLink) {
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
        if link.volume != nil { return "Connected" }
        switch store.reader.onWifi[link.name] {
        case .looking: return "Scanning Wi-Fi…"
        case .at(_, _, true): return "On the cable"
        case .at(let address, _, false): return "On Wi-Fi at \(address)"
        case .missing: return "Not found on this Wi-Fi"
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
        case .read(let wifi) where !wifi.supported: return "This reader's firmware has no such setting."
        case .read(let wifi) where wifi.on == nil: return "The reader answered, and the setting could not be read."
        default: return nil
        }
    }

    /// What the switch does, and when a change is still waiting for the
    /// Kobo reader to start, that too.
    private var said: String {
        let what = "Lets sends arrive while the reader is idle in the Kobo reader. Uses more battery."
        guard read?.pendingRestart == true else { return what }
        return what + " Takes effect the next time the Kobo reader starts."
    }

    var body: some View {
        Group {
            if setting == nil || setting == .reading {
                LabeledContent(Self.title) {
                    ProgressView()
                        .controlSize(.small)
                        .accessibilityLabel("Reading the Wi-Fi setting")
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
private struct BatteryLevel: View {
    var battery: Battery

    var body: some View {
        HStack(spacing: 5) {
            Image(systemName: Chrome.batterySymbol(battery))
                .imageScale(.large)
            Text("\(battery.percent)%")
                .monospacedDigit()
        }
        .foregroundStyle(.secondary)
        .help("Battery \(Chrome.battery(battery)), when it was found on Wi-Fi")
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Battery \(Chrome.battery(battery))")
    }
}

/// The first step of the path, shown to an owner who has asked to add a
/// reader while another is plugged in or saved. It gives way by itself
/// when a new reader appears.
struct AddReader: View {
    @EnvironmentObject private var store: Companion
    @EnvironmentObject private var desk: Desk

    var body: some View {
        EmptyState("Add another reader", message: "Plug in the Kobo with a cable that carries data and tap Connect on its screen.") {
            ReaderShell(screen: .blank, present: false, width: ReaderShell.absent)
        } actions: {
            Button("Back") { desk.addingReader = false }
                .keyboardShortcut(.cancelAction)
        }
        .onChange(of: store.state?.readers.count ?? 0) { _ in desk.addingReader = false }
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
        alert.messageText = "Rename “\(name)”"
        alert.addButton(withTitle: "Rename")
        alert.addButton(withTitle: "Cancel")
        let field = NSTextField(string: name)
        field.frame = NSRect(x: 0, y: 0, width: 228, height: 22)
        field.setAccessibilityLabel("New name")
        alert.accessoryView = field
        alert.window.initialFirstResponder = field
        return (alert, field)
    }

    static func forgetting(_ name: String) -> NSAlert {
        let alert = NSAlert()
        alert.messageText = "Forget “\(name)”?"
        alert.informativeText = "Cobalt stays on the reader. This computer stops sending to it."
        alert.addButton(withTitle: "Forget")
        alert.addButton(withTitle: "Cancel")
        alert.buttons.first?.hasDestructiveAction = true
        return alert
    }

    static func askToRename(_ name: String, store: Companion) {
        let (alert, field) = renaming(name)
        guard let window = NSApp.keyWindow ?? NSApp.mainWindow else { return }
        alert.beginSheetModal(for: window) { response in
            let new = field.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
            guard response == .alertFirstButtonReturn, !new.isEmpty, new != name else { return }
            Task { await store.rename(saved: name, to: new) }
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
