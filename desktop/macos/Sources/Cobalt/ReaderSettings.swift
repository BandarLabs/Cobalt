import AppKit
import CobaltKit
import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

enum ReaderSettingsTab: String, CaseIterable, Identifiable {
    case display = "Display & Sleep"
    case general = "General"
    case updates = "Updates"
    case backups = "Backups"

    var id: Self { self }

    var symbol: String {
        switch self {
        case .display: return "moon.stars"
        case .general: return "gearshape"
        case .updates: return "arrow.down.circle"
        case .backups: return "externaldrive"
        }
    }

    var hint: String {
        switch self {
        case .display: return "Sleep timer, wallpaper and screen appearance"
        case .general: return "Wi-Fi, time zone and dictionaries"
        case .updates: return "Stable or beta channel, automatic updates and release notes"
        case .backups: return "Back up, restore or repair your Kobo"
        }
    }
}

/// One Kobo's own settings, the ones its Settings app has that make sense
/// from a computer: Wi-Fi while idle, how it sleeps and what it shows
/// asleep, how it updates, and its time zone. Each is read from the Kobo
/// over Wi-Fi and changed with the `kobo` command that changes it.
///
/// Each saved Kobo has its own, so they open from that Kobo's row in Reader
/// rather than from the app's Settings, which are this Mac's.
struct ReaderSettingsSheet: View {
    @EnvironmentObject private var store: Companion
    @EnvironmentObject private var desk: Desk
    var name: String

    private var unanswered: Bool {
        let panels = store.panels
        return panels.sleep.value == nil && panels.updates.value == nil && panels.zone.value == nil
            && !panels.sleep.busy && !panels.updates.busy && !panels.zone.busy
            && !panels.sleep.problem.isEmpty
    }

    var body: some View {
        VStack(spacing: 0) {
            Text(name)
                .font(.headline)
                .padding(.top, 16)
            if !unanswered {
                Picker("Reader settings".cobaltText, selection: $desk.settingsTab) {
                    ForEach(ReaderSettingsTab.allCases) { tab in Text(tab.rawValue.cobaltText).tag(tab) }
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .padding(.horizontal, 20)
                .padding(.top, 12)
            }
            Form {
                ReaderSettings(tab: desk.settingsTab, name: name)
            }
            .formStyle(.grouped)
            // On the form, which stays, and not inside it: a modifier on a
            // group is given to each view in it, so the load would start
            // once per section and stop whenever the sections changed.
            // The questions go to the Kobo the panels follow, so these
            // settings make it that one first.
            .task(id: name) {
                if store.panelReader != name { store.sendTo(reader: name) }
                store.settlePanels()
                await ReaderSettings.load(store)
            }
            .onChange(of: store.panels.reader) { reader in
                if reader != name { desk.readerSettings = nil }
            }
            .onChange(of: store.wifiAppsReader) { connected in
                guard connected == name, store.panels.reader == name, store.panels.changing == nil else { return }
                Task { await ReaderSettings.load(store) }
            }
            .onChange(of: desk.settingsTab) { _ in
                Task { await refreshVisible() }
            }
            // Limit background traffic to the visible setting while this
            // sheet is active. Never wake a reader after it stops answering.
            .task {
                guard !desk.rendering else { return }
                while !Task.isCancelled {
                    do { try await Task.sleep(for: .seconds(30)) } catch { return }
                    guard NSApp.isActive, !unanswered else { continue }
                    let panels = store.panels
                    switch desk.settingsTab {
                    case .display where !panels.sleep.problem.isEmpty: continue
                    case .updates where !panels.updates.problem.isEmpty: continue
                    case .general where !panels.zone.problem.isEmpty: continue
                    default: break
                    }
                    await refreshVisible()
                }
            }
            .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
                Task { await refreshVisible() }
            }
            Divider()
            HStack {
                if store.panels.changing != nil {
                    ProgressView().controlSize(.small)
                    Text(store.panels.changing == Companion.updateNow ? "Checking for updates…".cobaltText : InterfaceLanguage.format("Saving on {0}…", "\(name)")).foregroundStyle(.secondary)
                } else if !store.panels.problem.isEmpty {
                    ProblemRow(text: store.panels.problem)
                } else if !unanswered, let status = syncStatus {
                    Label(status.text.cobaltText, systemImage: status.symbol)
                        .font(.callout).foregroundStyle(.secondary)
                }
                Spacer()
                Button("Done".cobaltText) { desk.readerSettings = nil }
                    .keyboardShortcut(.defaultAction)
            }
            .padding(12)
        }
        // Only the one notice when the Kobo did not answer, so the sheet
        // is no taller than that.
        .frame(width: 560, height: unanswered ? 260 : min(590, max(360, (NSApp.mainWindow?.contentLayoutRect.height ?? 650) - 32)))
    }

    private var syncStatus: (text: String, symbol: String)? {
        func status<T>(_ reading: Reading<T>) -> (String, String)? {
            if reading.busy { return ("Checking settings…", "arrow.triangle.2.circlepath") }
            if !reading.problem.isEmpty { return ("Couldn’t refresh settings", "wifi.exclamationmark") }
            guard reading.value != nil else { return nil }
            return ("Changes save to your Kobo", "checkmark.circle")
        }
        switch desk.settingsTab {
        case .display: return status(store.panels.sleep)
        case .updates: return status(store.panels.updates)
        case .general: return status(store.panels.zone)
        case .backups: return nil
        }
    }

    private func refreshVisible() async {
        guard store.panels.reader == name, store.panels.changing == nil else { return }
        switch desk.settingsTab {
        case .display: await store.loadSleep()
        case .updates: await store.loadUpdates()
        case .general: await store.loadZone()
        case .backups: break
        }
    }
}

struct ReaderSettings: View {
    @EnvironmentObject private var store: Companion
    var tab: ReaderSettingsTab
    var name: String

    var body: some View {
        Group {
            if let unanswered {
                Section {
                    Notice(unanswered, kind: .caution) {
                        Button("Try Again".cobaltText) { Task { await Self.load(store) } }
                    }
                }
            } else {
                switch tab {
                case .display:
                    if let sleep = store.panels.sleep.value {
                        Section("Screen".cobaltText) {
                            if let mode = sleep.appearance, ["light", "dark", "auto"].contains(mode) {
                                Picker("Appearance".cobaltText, selection: Binding(
                                    get: { mode },
                                    set: { value in Task { await store.changeReader("sleep.appearance", to: value) } }
                                )) {
                                    Text("Light".cobaltText).tag("light")
                                    Text("Dark".cobaltText).tag("dark")
                                    Text("Auto".cobaltText).tag("auto")
                                }
                                .pickerStyle(.segmented)
                                .disabled(store.panels.changing != nil || store.panels.sleep.busy)
                                if mode == "auto" {
                                    Text("Dark from sunset to sunrise.".cobaltText).foregroundStyle(.secondary)
                                }
                            } else {
                                Text("Screen appearance requires Cobalt 0.3.73 or later on your Kobo.".cobaltText)
                                    .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            }
                        }
                    }
                    SleepSection()
                    if store.panels.sleep.value != nil { WallpaperSection() }
                case .general:
                    if case .at = store.reader.onWifi[name] {
                        Section("Wi-Fi".cobaltText) { KeepWifiOn(name: name) }
                    }
                    TimeZoneSection()
                    if store.dictionaryTarget == .wifi(name), !store.dictionary.unknownToServer {
                        DictionariesSection(target: .wifi(name))
                    }
                case .updates:
                    UpdatesSection()
                    SoftwareUpdateSection()
                case .backups:
                    BackupSection()
                }
            }
        }
    }

    /// The reason, when the Kobo answered none of the questions: the same
    /// one for each, so it is said once.
    private var unanswered: String? {
        let panels = store.panels
        guard panels.sleep.value == nil, panels.updates.value == nil, panels.zone.value == nil,
              !panels.sleep.busy, !panels.updates.busy, !panels.zone.busy,
              !panels.sleep.problem.isEmpty else { return nil }
        return panels.sleep.problem
    }

    static func load(_ store: Companion) async {
        async let sleep: Void = store.loadSleep()
        async let updates: Void = store.loadUpdates()
        async let zone: Void = store.loadZone()
        await store.loadZones()
        _ = await (sleep, updates, zone)
    }
}

private struct SleepSection: View {
    @EnvironmentObject private var store: Companion

    private var sleep: SleepSettings? { store.panels.sleep.value }
    private var changing: Bool { store.panels.changing != nil }

    var body: some View {
        Section("Sleep".cobaltText) {
            if let sleep {
                Toggle(isOn: Binding(
                    get: { sleep.stay },
                    set: { on in Task { await store.changeReader("sleep.stay", to: on ? "on" : "off") } }
                )) {
                    Text("Stay in Cobalt when asleep".cobaltText)
                    Text("Wakes up where you left off.".cobaltText)
                }
                .disabled(changing)
                if sleep.stay {
                    Picker("Sleep after".cobaltText, selection: Binding(
                        get: { sleep.afterMinutes },
                        set: { minutes in Task { await store.changeReader("sleep.after", to: String(minutes)) } }
                    )) {
                        ForEach(sleep.afterChoices, id: \.self) { minutes in
                            Text(minutes == 60 ? "1 hour".cobaltText : InterfaceLanguage.format("{0} minutes", "\(minutes)")).tag(minutes)
                        }
                    }
                    .disabled(changing)
                }
            }
            ReadAtRow(reading: store.panels.sleep) { await store.loadSleep() }
        }
    }
}

private struct NewspaperEditor: View {
    @Environment(\.dismiss) private var dismiss
    @State private var country: String
    @State private var selected: [String]
    @State private var preferCoverage: Bool
    let wallpaper: Wallpapers
    let save: (String) -> Void

    init(wallpaper: Wallpapers, save: @escaping (String) -> Void) {
        self.wallpaper = wallpaper
        self.save = save
        let parts = (wallpaper.edition ?? "IN:top").split(separator: ":")
        _country = State(initialValue: parts.first.map(String.init) ?? "IN")
        _selected = State(initialValue: parts.dropFirst().first?.split(separator: ",").map(String.init) ?? [])
        _preferCoverage = State(initialValue: parts.last != "feed")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("The Cobalt Times".cobaltText).font(.title2.bold())
            Picker("English edition".cobaltText, selection: $country) {
                ForEach((wallpaper.countries ?? []).filter { $0.count == 2 }, id: \.self) { pair in
                    Text(pair[1]).tag(pair[0])
                }
            }
            Text("Choose one to three sections in reading order.".cobaltText).font(.headline)
            ForEach(wallpaper.sections ?? [], id: \.self) { topic in
                Toggle(topic.capitalized, isOn: Binding(
                    get: { selected.contains(topic) },
                    set: { on in
                        if on { selected.append(topic) }
                        else { selected.removeAll { $0 == topic } }
                    }
                ))
                .disabled(selected.count >= 3 && !selected.contains(topic))
            }
            Toggle("Prefer stories listed by more publishers".cobaltText, isOn: $preferCoverage)
            Text("Google News receives your country and sections. For personal, non-commercial use only.".cobaltText)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            HStack {
                Spacer()
                Button("Cancel".cobaltText, role: .cancel) { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Use This Edition".cobaltText) {
                    save(country + ":" + selected.joined(separator: ",") + (preferCoverage ? "" : ":feed"))
                    dismiss()
                }
                .disabled(selected.isEmpty || selected.count > 3)
                .keyboardShortcut(.defaultAction)
            }
        }
        .padding(24)
        .frame(width: 400)
    }
}

private struct WallpaperSection: View {
    @EnvironmentObject private var store: Companion
    @State private var photos: [PhotosPickerItem] = []

    @State private var editingPaper = false
    @State private var category: Bool?
    private var wallpaper: Wallpapers? { store.panels.sleep.value?.wallpaper }
    private var changing: Bool { store.panels.changing != nil }
    private var busy: Bool { store.panels.job?.running == true }

    private let columns = [GridItem(.adaptive(minimum: 68, maximum: 80), spacing: 10)]

    var body: some View {
        Section("Sleep Wallpaper".cobaltText) {
            if let wallpaper {
                let selected = wallpaper.pictures.first(where: { $0.chosen })
                let dynamic = category ?? selected?.isDynamic ?? false
                Picker("Collection".cobaltText, selection: Binding(
                    get: { dynamic }, set: { category = $0 }
                )) {
                    Text("Static".cobaltText).tag(false)
                    Text("Dynamic".cobaltText).tag(true)
                }
                .pickerStyle(.segmented)
                Text(dynamic
                     ? "These scenes refresh while your Kobo sleeps in Cobalt. Some use Wi-Fi. Previews show example data.".cobaltText
                     : "One picture per sleep. Random pictures includes photos you sent as wallpapers.".cobaltText)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                if dynamic, wallpaper.mode != nil {
                    Picker("Refresh".cobaltText, selection: Binding(
                        get: { wallpaper.mode ?? "auto" },
                        set: { mode in Task { await store.changeReader("wallpaper.mode", to: mode) } }
                    )) {
                        Text("Desk mode on power".cobaltText).tag("auto")
                        Text("Always save battery".cobaltText).tag("battery")
                    }
                    .disabled(changing)
                }
                if let selected, selected.isDynamic == dynamic, let hint = selected.hint {
                    Text(hint.cobaltText).font(.callout)
                }
                LazyVGrid(columns: columns, alignment: .leading, spacing: 12) {
                    ForEach(wallpaper.pictures.filter { $0.isDynamic == dynamic }) { picture in
                        Tile(picture: picture, data: store.panels.pictures[picture.name]) {
                            if picture.name == "newspaper" {
                                editingPaper = true
                            } else {
                                Task { await store.changeReader("wallpaper.choose", to: picture.name) }
                            }
                        }
                        .disabled(changing)
                        .contextMenu {
                            if picture.sent {
                                Button("Remove from Kobo".cobaltText) {
                                    Task { await store.changeReader("wallpaper.rm", to: picture.name) }
                                }
                            }
                        }
                        .help((picture.hint ?? picture.title).cobaltText)
                        .task { await store.loadSleepPicture(picture.name) }
                    }
                }
                .sheet(isPresented: $editingPaper) {
                    NewspaperEditor(wallpaper: wallpaper) { value in
                        Task { await store.changeReader("wallpaper.edition", to: value) }
                    }
                }
                .padding(.vertical, 4)
                if !dynamic {
                    Picker("Scaling".cobaltText, selection: Binding(
                        get: { wallpaper.border },
                        set: { border in Task { await store.changeReader("wallpaper.border", to: border ? "on" : "off") } }
                    )) {
                        Text("Fill Screen".cobaltText).tag(false)
                        Text("Fit to Screen".cobaltText).tag(true)
                    }
                    .pickerStyle(.segmented)
                    .disabled(changing)
                    Picker("Cobalt logo".cobaltText, selection: Binding(
                        get: { wallpaper.logo },
                        set: { at in Task { await store.changeReader("wallpaper.logo", to: at) } }
                    )) {
                        Text("Top".cobaltText).tag("top")
                        Text("Bottom".cobaltText).tag("bottom")
                    }
                    .pickerStyle(.segmented)
                    .disabled(changing)
                }
            }
            HStack(spacing: 8) {
                Spacer(minLength: 0)
                PhotosPicker(selection: $photos, maxSelectionCount: 20, matching: .images, photoLibrary: .shared()) {
                    Text("Add from Photos…".cobaltText)
                }
                Button("Add Picture…".cobaltText) {
                    let files = chooseFiles([.png, .jpeg, .heic])
                    if !files.isEmpty { send(files: files, photos: []) }
                }
            }
            .disabled(busy)
            PanelJobRow(forSettings: true)
        }
        .onChange(of: photos) { chosen in
            guard !chosen.isEmpty else { return }
            send(files: [], photos: chosen)
            photos = []
        }
    }

    private func send(files: [URL], photos: [PhotosPickerItem]) {
        Task {
            await store.push(nil, server: "wallpaper") { folder in
                try copy(files, into: folder)
                try await PhotoExport.write(photos, into: folder)
            }
        }
    }

    /// One picture to choose, as the reader would show it, with the chosen
    /// one ringed in the accent colour.
    private struct Tile: View {
        var picture: SleepPicture
        var data: Data?
        var choose: () -> Void

        var body: some View {
            Button(action: choose) {
                VStack(spacing: 4) {
                    ZStack {
                        RoundedRectangle(cornerRadius: 6)
                            .fill(Color(nsColor: .controlBackgroundColor))
                        if let data, let image = NSImage(data: data) {
                            Image(nsImage: image)
                                .resizable()
                                .scaledToFill()
                        } else {
                            Image(systemName: picture.drawn ? "book.closed" : picture.name.hasPrefix("moons-") ? "moon.stars" : "photo")
                                .font(.title3)
                                .foregroundStyle(.secondary)
                        }
                    }
                    .frame(width: 60, height: 80)
                    .clipShape(RoundedRectangle(cornerRadius: 6))
                    .animation(.easeOut(duration: 0.2), value: data != nil)
                    .overlay {
                        RoundedRectangle(cornerRadius: 6)
                            .strokeBorder(picture.chosen ? Color.accentColor : Color.secondary.opacity(0.3), lineWidth: picture.chosen ? 3 : 1)
                    }
                    Text(picture.title.cobaltText)
                        .font(.caption)
                        .fixedSize(horizontal: false, vertical: true)
                        .multilineTextAlignment(.center)
                        .frame(width: 68)
                }
            }
            .buttonStyle(.plain)
            .accessibilityLabel(picture.title.cobaltText)
            .accessibilityAddTraits(picture.chosen ? .isSelected : [])
        }
    }
}

private struct UpdatesSection: View {
    @EnvironmentObject private var store: Companion
    @State private var askingBeta = false

    private var updates: UpdateChoices? { store.panels.updates.value }
    private var changing: Bool { store.panels.changing != nil }

    var body: some View {
        Section("Updates".cobaltText) {
            if let updates {
                Toggle("Update Cobalt automatically".cobaltText, isOn: Binding(
                    get: { updates.cobalt },
                    set: { on in Task { await store.changeReader("updates.cobalt", to: on ? "on" : "off") } }
                ))
                .disabled(changing)
                Toggle("Update apps automatically".cobaltText, isOn: Binding(
                    get: { updates.apps },
                    set: { on in Task { await store.changeReader("updates.apps", to: on ? "on" : "off") } }
                ))
                .disabled(changing)
                Picker("Kobo update channel".cobaltText, selection: Binding(
                    get: { updates.channel },
                    set: { channel in
                        if channel == "beta" {
                            askingBeta = true
                        } else {
                            Task { await store.changeReader("updates.channel", to: channel) }
                        }
                    }
                )) {
                    Text("Stable".cobaltText).tag("stable")
                    Text("Beta").tag("beta")
                }
                .pickerStyle(.segmented)
                .disabled(changing || store.panels.updates.busy)
                Text(updates.channel == "beta"
                     ? "Your Kobo gets new features early. Switching to Stable won’t downgrade the installed version.".cobaltText
                     : "Your Kobo gets stable releases. This Mac’s update channel is unchanged.".cobaltText)
                    .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            ReadAtRow(reading: store.panels.updates) { await store.loadUpdates() }
        }
        .confirmationDialog("Switch to beta updates?", isPresented: $askingBeta) {
            Button("Switch to Beta".cobaltText) { Task { await store.changeReader("updates.channel", to: "beta") } }
        } message: {
            Text("Beta releases may have bugs. If you switch back, your Kobo keeps this version until a newer stable release is available.".cobaltText)
        }
    }
}

/// The Cobalt the Kobo runs and, when its channel has newer releases, all
/// that they change, in the words of their release notes. The Kobo's own
/// Settings has room for a few lines of the newest; this has room for all
/// of it, for every release the update would bring.
private struct SoftwareUpdateSection: View {
    @EnvironmentObject private var store: Companion

    @State private var confirmingUpdate = false
    private var reading: Reading<ReleaseNotes> { store.panels.releases }

    var body: some View {
        Section("Software Update".cobaltText) {
            if let updates = store.panels.updates.value {
                if let notes = reading.value, notes.channel == updates.channel {
                    if let installed = notes.installed {
                        LabeledContent(reading.problem.isEmpty ? "Installed on your Kobo".cobaltText : "Last seen on your Kobo".cobaltText,
                                       value: "Cobalt \(installed)")
                    }
                    if reading.problem.isEmpty {
                        if notes.releases.isEmpty && notes.installed != nil && store.panels.updateSaid.isEmpty {
                            Text("Cobalt is up to date.".cobaltText).foregroundStyle(.secondary)
                        }
                        if notes.canUpdateNow == true {
                            updateNow
                        } else if !notes.releases.isEmpty {
                            Text("On your Kobo, open Settings → Software update → Check for updates.".cobaltText)
                                .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    ForEach(notes.releases) { release in
                        ReleaseNotesView(release: release)
                    }
                }
            }
            ReadAtRow(reading: reading) { await store.loadReleases() }
        }
        // The channel decides which releases count, so a change of it asks again.
        .task(id: store.panels.updates.value?.channel) {
            if store.panels.updates.value != nil { await store.loadReleases() }
        }
    }

    @ViewBuilder
    private var updateNow: some View {
        let asking = store.panels.changing == Companion.updateNow
        let channel = store.panels.updates.value?.channel == "beta" ? "Beta" : "Stable"
        HStack(spacing: 8) {
            Spacer(minLength: 0)
            if asking { ProgressView().controlSize(.small) }
            Button("Check and Update…".cobaltText) { confirmingUpdate = true }
                .disabled(reading.busy || store.panels.changing != nil || store.panels.updates.busy || !store.panels.updates.problem.isEmpty)
                .confirmationDialog(InterfaceLanguage.format("Update {0} from the {1} channel?", "\(store.panels.reader)", "\(channel)"), isPresented: $confirmingUpdate) {
                    Button("Check and Update".cobaltText) { Task { await store.askForUpdate() } }
                } message: {
                    Text(InterfaceLanguage.format("If a newer {0} release is available, your Kobo will download it when idle and use it the next time Cobalt starts. This works even if automatic updates are off.", "\(channel)"))
                }
        }
        if !store.panels.updateSaid.isEmpty { Notice(store.panels.updateSaid) }
        ProblemRow(text: store.panels.updateProblem)
    }
}

/// One release's notes, set the way the release page sets them: list items
/// as a list, bold and links kept, headings as headings.
private struct ReleaseNotesView: View {
    var release: ReleaseNotes.Release

    private enum Block: Hashable {
        case heading(String)
        case item(String)
        case paragraph(String)
    }

    /// The description cut into what is drawn: a list item may run on over
    /// several lines, and a blank line ends a paragraph.
    private var blocks: [Block] {
        var blocks: [Block] = []
        var open: Block?
        func close() { if let block = open { blocks.append(block) }; open = nil }
        for raw in release.notes.components(separatedBy: .newlines) {
            let line = raw.trimmingCharacters(in: .whitespaces)
            if line.hasPrefix("Immutable prerelease built from the beta branch at ") { continue }
            if line.isEmpty {
                close()
            } else if line.hasPrefix("#") {
                close()
                blocks.append(.heading(line.drop { $0 == "#" }.trimmingCharacters(in: .whitespaces)))
            } else if line.hasPrefix("- ") || line.hasPrefix("* ") {
                close()
                open = .item(String(line.dropFirst(2)))
            } else {
                switch open {
                case .item(let text): open = .item(text + " " + line)
                case .paragraph(let text): open = .paragraph(text + " " + line)
                default: open = .paragraph(line)
                }
            }
        }
        close()
        return blocks
    }

    private func marked(_ text: String) -> Text {
        let options = AttributedString.MarkdownParsingOptions(interpretedSyntax: .inlineOnlyPreservingWhitespace)
        return Text((try? AttributedString(markdown: text, options: options)) ?? AttributedString(text))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline) {
                Text(InterfaceLanguage.format("Cobalt {0} available", "\(release.version)")).font(.headline)
                Spacer()
                if let url = URL(string: release.url), !release.url.isEmpty {
                    Link("Release Page", destination: url)
                        .font(.callout)
                }
            }
            ForEach(blocks, id: \.self) { block in
                switch block {
                case .heading(let text):
                    marked(text).font(.subheadline.weight(.semibold))
                case .item(let text):
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        Text("•")
                        marked(text)
                    }
                case .paragraph(let text):
                    marked(text).foregroundStyle(.secondary)
                }
            }
            if blocks.isEmpty {
                Text("No notes were published with this release.".cobaltText)
                    .foregroundStyle(.secondary)
            }
        }
        .textSelection(.enabled)
        .padding(.vertical, 4)
    }
}

/// The Kobo's newest backup on this Mac, and the three things done with
/// backups over Wi-Fi. Restore and repair change the Kobo, so each asks
/// first, and each backs the Kobo up before it changes anything.
private struct BackupSection: View {
    @EnvironmentObject private var store: Companion
    @State private var asking: String?

    private var backup: LastBackup? { store.panels.lastBackup.value }
    private var busy: Bool { store.panels.job?.running == true }

    private var lastSaid: String {
        guard let backup, let date = backup.takenDate else { return "Never".cobaltText }
        let when = date.formatted(.relative(presentation: .named).locale(InterfaceLanguage.locale))
        return "\(when), \(ByteCountFormatter.string(fromByteCount: Int64(backup.bytes), countStyle: .file))"
    }

    var body: some View {
        Section("Backup".cobaltText) {
            if store.panels.lastBackup.value != nil {
                LabeledContent("Last backup".cobaltText) {
                    if let folder = backup?.folder {
                        Button(lastSaid) { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: folder)]) }
                            .buttonStyle(.link)
                            .help("Show in Finder".cobaltText)
                    } else {
                        Text(lastSaid)
                    }
                }
            }
            Text("The Books and Articles folders on your Kobo drive are outside this backup. Copy them separately.".cobaltText)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            PanelJobRow(forBackup: true)
            HStack(spacing: 8) {
                Spacer(minLength: 0)
                Button("Repair…".cobaltText) { asking = "repair" }
                Button("Restore…".cobaltText) { asking = "restore" }
                    .disabled(backup?.taken == nil)
                Button("Back Up Now".cobaltText) { Task { await store.readerJob("backup") } }
            }
            .disabled(busy)
            ProblemRow(text: store.panels.lastBackup.problem)
        }
        .task(id: store.panels.reader) { await store.loadLastBackup() }
        .confirmationDialog(
            asking == "restore" ? "Restore the newest backup?" : "Repair Cobalt on this Kobo?",
            isPresented: Binding(get: { asking != nil }, set: { if !$0 { asking = nil } })
        ) {
            if asking == "restore" {
                Button("Restore".cobaltText) { Task { await store.readerJob("restore") } }
            } else {
                Button("Repair".cobaltText) { Task { await store.readerJob("repair") } }
            }
        } message: {
            if asking == "restore" {
                Text(InterfaceLanguage.format("Restore app data from {0}. Close Cobalt on your Kobo and leave Wi-Fi on. Cobalt will back up the current data before restoring.", backup?.takenDate.map { InterfaceLanguage.timestamp($0) } ?? "Last backup".cobaltText))
            } else {
                Text("Repair restores the Cobalt shortcut in the Kobo menu. Cobalt backs up your data first and leaves app data intact.".cobaltText)
            }
        }
    }
}

private struct TimeZoneSection: View {
    @EnvironmentObject private var store: Companion

    private var zone: TimeZoneChoice? { store.panels.zone.value?.zone }
    private var changing: Bool { store.panels.changing != nil }

    /// This Mac's zone, when the reader offers it.
    private var here: TimeZoneChoice? {
        let id = TimeZone.current.identifier
        return store.panels.zones.first { $0.id == id }
    }

    var body: some View {
        Section("Time Zone".cobaltText) {
            if store.panels.zone.value != nil, !store.panels.zones.isEmpty {
                Picker("City".cobaltText, selection: Binding(
                    get: { zone?.id ?? "" },
                    set: { id in Task { await store.changeReader(id.isEmpty ? "timezone.clear" : "timezone.set", to: id) } }
                )) {
                    Text("Not set".cobaltText).tag("")
                    Divider()
                    ForEach(store.panels.zones) { choice in
                        Text("\(choice.city)  \(choice.offset)").tag(choice.id)
                    }
                }
                .disabled(changing)
                if let here, here.id != zone?.id {
                    HStack {
                        Spacer(minLength: 0)
                        Button("Use This Mac's Time Zone".cobaltText) {
                            Task { await store.changeReader("timezone.set", to: here.id) }
                        }
                        .disabled(changing)
                    }
                }
            }
            ReadAtRow(reading: store.panels.zone) { await store.loadZone() }
        }
    }
}
