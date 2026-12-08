import AppKit
import CobaltKit
import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

/// The reader's own settings, the ones its Settings app has that make sense
/// from a computer: how it sleeps and what it shows asleep, how it updates,
/// and its time zone. Each is read from the reader over Wi-Fi and changed
/// with the `kobo` command that changes it.
struct ReaderSettings: View {
    @EnvironmentObject private var store: Companion

    var body: some View {
        Group {
            if store.panelReader == nil {
                Section {
                    Text("No reader is saved on this computer. Install Cobalt from the Reader place to save one.")
                        .foregroundStyle(.secondary)
                }
            } else if let unanswered {
                readerPicker
                Section {
                    Notice(unanswered, kind: .caution) {
                        Button("Try Again") { Task { await load() } }
                    }
                }
            } else {
                readerPicker
                SleepSection()
                if store.panels.sleep.value != nil { WallpaperSection() }
                UpdatesSection()
                TimeZoneSection()
            }
        }
        .task(id: store.link == .connected) { await store.loadSend() }
        .task(id: store.panels.reader) { await load() }
    }

    /// The reason, when the reader answered none of the questions: the
    /// same one for each, so it is said once.
    private var unanswered: String? {
        let panels = store.panels
        guard panels.sleep.value == nil, panels.updates.value == nil, panels.zone.value == nil,
              !panels.sleep.busy, !panels.updates.busy, !panels.zone.busy,
              !panels.sleep.problem.isEmpty else { return nil }
        return panels.sleep.problem
    }

    private func load() async {
        async let sleep: Void = store.loadSleep()
        async let updates: Void = store.loadUpdates()
        async let zone: Void = store.loadZone()
        await store.loadZones()
        _ = await (sleep, updates, zone)
    }

    @ViewBuilder
    private var readerPicker: some View {
        let names = store.send.info?.readers.map(\.name) ?? []
        if names.count > 1 {
            Section {
                Picker("Reader", selection: Binding(get: { store.panelReader ?? "" }, set: { store.sendTo(reader: $0) })) {
                    ForEach(names, id: \.self) { Text($0).tag($0) }
                }
            }
        }
    }
}

private struct SleepSection: View {
    @EnvironmentObject private var store: Companion

    private var sleep: SleepSettings? { store.panels.sleep.value }
    private var changing: Bool { store.panels.changing != nil }

    var body: some View {
        Section("Sleep") {
            if let sleep {
                Toggle(isOn: Binding(
                    get: { sleep.stay },
                    set: { on in Task { await store.changeReader("sleep.stay", to: on ? "on" : "off") } }
                )) {
                    Text("Stay in Cobalt when asleep")
                    Text("Wakes on the same screen.")
                }
                .disabled(changing)
                if sleep.stay {
                    Picker("Sleep after", selection: Binding(
                        get: { sleep.afterMinutes },
                        set: { minutes in Task { await store.changeReader("sleep.after", to: String(minutes)) } }
                    )) {
                        ForEach(sleep.afterChoices, id: \.self) { minutes in
                            Text(minutes == 60 ? "1 hour" : "\(minutes) minutes").tag(minutes)
                        }
                    }
                    .disabled(changing)
                }
            }
            ProblemRow(text: store.panels.sleep.problem)
            ProblemRow(text: store.panels.problem)
            ReadAtRow(reading: store.panels.sleep) { await store.loadSleep() }
        }
    }
}

private struct WallpaperSection: View {
    @EnvironmentObject private var store: Companion
    @State private var photos: [PhotosPickerItem] = []

    private var wallpaper: Wallpapers? { store.panels.sleep.value?.wallpaper }
    private var changing: Bool { store.panels.changing != nil }
    private var busy: Bool { store.panels.job?.running == true }

    private let columns = [GridItem(.adaptive(minimum: 68, maximum: 80), spacing: 10)]

    var body: some View {
        Section("Sleep Wallpaper") {
            if let wallpaper {
                LazyVGrid(columns: columns, alignment: .leading, spacing: 12) {
                    ForEach(wallpaper.pictures) { picture in
                        Tile(picture: picture, data: store.panels.pictures[picture.name]) {
                            Task { await store.changeReader("wallpaper.choose", to: picture.name) }
                        }
                        .disabled(changing)
                        .contextMenu {
                            if picture.sent {
                                Button("Remove from the Reader") {
                                    Task { await store.changeReader("wallpaper.rm", to: picture.name) }
                                }
                            }
                        }
                        .task { await store.loadSleepPicture(picture.name) }
                    }
                }
                .padding(.vertical, 4)
                Picker("Picture", selection: Binding(
                    get: { wallpaper.border },
                    set: { border in Task { await store.changeReader("wallpaper.border", to: border ? "on" : "off") } }
                )) {
                    Text("Fill the Screen").tag(false)
                    Text("With Border").tag(true)
                }
                .pickerStyle(.segmented)
                .disabled(changing)
                Picker("Cobalt logo", selection: Binding(
                    get: { wallpaper.logo },
                    set: { at in Task { await store.changeReader("wallpaper.logo", to: at) } }
                )) {
                    Text("Top").tag("top")
                    Text("Bottom").tag("bottom")
                }
                .pickerStyle(.segmented)
                .disabled(changing)
            }
            HStack(spacing: 8) {
                Spacer(minLength: 0)
                PhotosPicker(selection: $photos, maxSelectionCount: 20, matching: .images, photoLibrary: .shared()) {
                    Text("Add from Photos…")
                }
                Button("Add Picture…") {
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
                        } else if picture.drawn {
                            Image(systemName: "book.closed")
                                .font(.title3)
                                .foregroundStyle(.secondary)
                        } else {
                            ProgressView().controlSize(.small)
                        }
                    }
                    .frame(width: 60, height: 80)
                    .clipShape(RoundedRectangle(cornerRadius: 6))
                    .overlay {
                        RoundedRectangle(cornerRadius: 6)
                            .strokeBorder(picture.chosen ? Color.accentColor : Color.secondary.opacity(0.3), lineWidth: picture.chosen ? 3 : 1)
                    }
                    Text(picture.title)
                        .font(.caption)
                        .lineLimit(2, reservesSpace: true)
                        .multilineTextAlignment(.center)
                        .frame(width: 68)
                }
            }
            .buttonStyle(.plain)
            .accessibilityLabel(picture.title)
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
        Section("Updates") {
            if let updates {
                Toggle("Update Cobalt automatically", isOn: Binding(
                    get: { updates.cobalt },
                    set: { on in Task { await store.changeReader("updates.cobalt", to: on ? "on" : "off") } }
                ))
                .disabled(changing)
                Toggle("Update apps automatically", isOn: Binding(
                    get: { updates.apps },
                    set: { on in Task { await store.changeReader("updates.apps", to: on ? "on" : "off") } }
                ))
                .disabled(changing)
                Picker("Channel", selection: Binding(
                    get: { updates.channel },
                    set: { channel in
                        if channel == "beta" {
                            askingBeta = true
                        } else {
                            Task { await store.changeReader("updates.channel", to: channel) }
                        }
                    }
                )) {
                    Text("Stable").tag("stable")
                    Text("Beta").tag("beta")
                }
                .disabled(changing)
            }
            ProblemRow(text: store.panels.updates.problem)
            ReadAtRow(reading: store.panels.updates) { await store.loadUpdates() }
        }
        .confirmationDialog("Take updates from the beta channel?", isPresented: $askingBeta) {
            Button("Use Beta") { Task { await store.changeReader("updates.channel", to: "beta") } }
        } message: {
            Text("Beta releases arrive first and are tested less. Going back to stable waits for stable to catch up.")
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
        Section("Time Zone") {
            if store.panels.zone.value != nil, !store.panels.zones.isEmpty {
                Picker("City", selection: Binding(
                    get: { zone?.id ?? "" },
                    set: { id in Task { await store.changeReader(id.isEmpty ? "timezone.clear" : "timezone.set", to: id) } }
                )) {
                    Text("Not set").tag("")
                    Divider()
                    ForEach(store.panels.zones) { choice in
                        Text("\(choice.city)  \(choice.offset)").tag(choice.id)
                    }
                }
                .disabled(changing)
                if let here, here.id != zone?.id {
                    HStack {
                        Spacer(minLength: 0)
                        Button("Use This Mac's Time Zone") {
                            Task { await store.changeReader("timezone.set", to: here.id) }
                        }
                        .disabled(changing)
                    }
                }
            }
            ProblemRow(text: store.panels.zone.problem)
            ReadAtRow(reading: store.panels.zone) { await store.loadZone() }
        }
    }
}
