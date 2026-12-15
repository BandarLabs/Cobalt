import CobaltKit
import SwiftUI

/// The same device and layout stay in place as a scan starts and finishes.
struct ReaderOverview: View {
    @EnvironmentObject private var store: Companion
    @EnvironmentObject private var desk: Desk

    private var nearby: String? { store.wifiAppsReader }
    private var scanning: Bool { store.reader.onWifi.values.contains(.looking) }
    private var single: SavedLink? { store.saved.count == 1 ? store.saved.first : nil }

    var body: some View {
        Page {
            ReaderHeader(screen: nearby == nil ? .asleep : .launcher) {
                Text(single?.name ?? "My readers")
                    .font(Faces.reader(26))
                    .accessibilityAddTraits(.isHeader)
                HStack(spacing: 10) {
                    if let nearby {
                        Label(single == nil ? "\(nearby) on Wi-Fi" : "Connected via Wi-Fi", systemImage: "wifi")
                        if case .at(_, let battery?) = store.reader.onWifi[nearby] {
                            BatteryLevel(battery: battery)
                        }
                    } else if scanning {
                        ProgressView().controlSize(.small)
                        Text("Searching on Wi-Fi…")
                    } else if !store.reader.scanError.isEmpty {
                        Label("Couldn’t check Wi-Fi", systemImage: "wifi.exclamationmark")
                    } else {
                        Label("Offline", systemImage: "wifi.slash")
                    }
                }
                .font(.headline)
                .foregroundStyle(nearby == nil ? Color.secondary : Color.primary)
                if let nearby, case .at(_, let battery?) = store.reader.onWifi[nearby],
                   battery.percent <= 15, !battery.charging {
                    Label("Battery low. Plug in your Kobo to keep it awake during transfers.", systemImage: "bolt.fill")
                        .fixedSize(horizontal: false, vertical: true)
                }
                if nearby == nil {
                    Text("Wake your Kobo and open Cobalt on the same Wi-Fi network as this Mac.")
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                HStack(spacing: 10) {
                    if nearby != nil {
                        sendButton.buttonStyle(.borderedProminent)
                        Button("Browse Apps", action: browse)
                    } else {
                        ScanButton().buttonStyle(.borderedProminent)
                        sendButton
                    }
                }
                .controlSize(.large)
                .padding(.top, 8)
            }
            Sections {
                if !store.reader.notice.isEmpty || !store.reader.error.isEmpty || !store.reader.scanError.isEmpty {
                    Section {
                        if !store.reader.notice.isEmpty { Notice(store.reader.notice, kind: .done) }
                        if !store.reader.error.isEmpty { Notice(store.reader.error, kind: .caution) }
                        if !store.reader.scanError.isEmpty { Notice(store.reader.scanError, kind: .caution) }
                    }
                }
                if let single {
                    Section("Reader Settings") {
                        ForEach(ReaderSettingsTab.allCases) { tab in
                            Button {
                                desk.settingsTab = tab
                                desk.readerSettings = single.name
                            } label: {
                                HStack(spacing: 12) {
                                    Image(systemName: tab.symbol)
                                        .font(.system(size: 18))
                                        .foregroundStyle(.secondary)
                                        .frame(width: 26)
                                    VStack(alignment: .leading, spacing: 3) {
                                        Text(tab.rawValue).font(.headline)
                                        Text(tab.hint).foregroundStyle(.secondary)
                                    }
                                    Spacer()
                                    Image(systemName: "chevron.right").foregroundStyle(.secondary)
                                }
                                .padding(.vertical, 2)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    Section("Connection") {
                        if case .at(let address, _) = store.reader.onWifi[single.name] {
                            LabeledContent("Wi-Fi address") { Text(address).textSelection(.enabled) }
                        }
                        HStack {
                            Menu("More Actions") {
                                ReaderOptions(link: single)
                            }
                            .fixedSize()
                            Spacer()
                            if nearby != nil { ScanButton() }
                        }
                    }
                } else {
                    SavedReaders(showScan: nearby != nil)
                }
                if let info = store.send.info, !info.waiting.isEmpty {
                    Section("Transfers") {
                        LabeledContent {
                            Button("View Queue") { store.place = .send }
                        } label: {
                            Text(info.waiting.count == 1 ? "1 item waiting" : "\(info.waiting.count) items waiting")
                            Text("Open Cobalt on your Kobo to receive queued items over Wi-Fi.")
                        }
                    }
                }
            }
        }
    }

    private var sendButton: some View {
        Button {
            store.place = .send
        } label: {
            Label("Send to Kobo", systemImage: "paperplane.fill")
        }
    }

    private func browse() {
        desk.scope = .all
        store.search("")
        store.closeApp()
        store.place = .apps
    }
}

struct ScanButton: View {
    @EnvironmentObject private var store: Companion

    var body: some View {
        let busy = store.reader.onWifi.values.contains(.looking)
        Button {
            Task { await store.lookForSavedReaders(again: true) }
        } label: {
            Label(busy ? "Scanning…" : "Scan Wi-Fi", systemImage: "arrow.clockwise")
        }
        .disabled(busy)
        .help("Look for saved readers on this Wi-Fi network")
    }
}

struct ReaderOptions: View {
    @EnvironmentObject private var store: Companion
    var link: SavedLink

    var body: some View {
        Button("Rename…") { Questions.askToRename(link.name, store: store) }
        Button("Forget…", role: .destructive) { Questions.askToForget(link.name, store: store) }
    }
}

struct ReaderHeader<Content: View>: View {
    var screen: ReaderShell.Screen
    @ViewBuilder var content: Content

    var body: some View {
        HStack(spacing: 30) {
            ReaderShell(screen: screen, width: 118)
                .shadow(color: .black.opacity(0.18), radius: 4, y: 3)
            VStack(alignment: .leading, spacing: 9) { content }
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, Metrics.margin + 12)
        .padding(.top, 30)
        .padding(.bottom, 8)
    }
}

/// First setup and Add Reader listen for the same USB events. No manual
/// "next" step is needed before the reader actually appears.
struct ConnectReader: View {
    @EnvironmentObject private var store: Companion
    @EnvironmentObject private var desk: Desk
    let tap: Bool
    @State private var help = false

    var body: some View {
        Page {
            ReaderHeader(screen: .connect) {
                Text(tap ? "Tap Connect on your Kobo" : desk.addingReader ? "Add a Kobo" : "Set up your Kobo")
                    .font(Faces.reader(26))
                    .accessibilityAddTraits(.isHeader)
                Text(tap ? "Your Mac detected a Kobo. Tap Connect on its screen to give Cobalt access." :
                     "Connect your Kobo to this Mac with a USB data cable, then tap Connect on your Kobo.")
                    .fixedSize(horizontal: false, vertical: true)
                Label(tap ? "Waiting for access" : "Waiting for a USB connection",
                      systemImage: tap ? "hand.tap" : "cable.connector")
                    .foregroundStyle(.secondary)
                    .padding(.top, 5)
            }
            Sections {
                Section("What happens next") {
                    step("arrow.down.circle", "Check compatibility", "Cobalt checks your model and firmware. You’ll review the changes before anything is installed.")
                    step("wifi", "Open Cobalt on your Kobo", "After installation, unplug when prompted. Open Cobalt from the Kobo menu and join the same Wi-Fi as this Mac.")
                    step("paperplane", "Send books and install apps", "Once paired, you can send files, install apps and change reader settings over Wi-Fi.")
                }
                Section {
                    DisclosureGroup("Kobo not showing up?", isExpanded: $help) {
                        ForEach(FirstRun.connectCauses, id: \.self) { text in
                            Text(text).fixedSize(horizontal: false, vertical: true)
                        }
                        Text("If the Connect prompt disappeared, unplug your Kobo and reconnect it.")
                    }
                    .onChange(of: tap) { _ in help = false }
                    .task(id: tap) {
                        guard tap else { return }
                        if !store.connectStuck { try? await Task.sleep(for: .seconds(20)) }
                        if !Task.isCancelled { help = true }
                    }
                }
                if !store.reader.notice.isEmpty { Notice(store.reader.notice, kind: .done) }
                if !store.reader.error.isEmpty { Notice(store.reader.error, kind: .caution) }
            }
            HStack {
                Spacer()
                if desk.addingReader {
                    Button("Cancel Setup", role: .cancel) { desk.arrival = nil }
                        .keyboardShortcut(.cancelAction)
                } else {
                    Button("Browse Apps While You Wait") { store.place = .apps }
                        .buttonStyle(.link)
                }
            }
            .padding(.horizontal, Metrics.margin + 10)
            .padding(.bottom, 16)
        }
    }

    private func step(_ icon: String, _ title: String, _ detail: String) -> some View {
        HStack(spacing: 12) {
            Image(systemName: icon).font(.title2).foregroundStyle(.secondary).frame(width: 26)
            VStack(alignment: .leading, spacing: 3) {
                Text(title).font(.headline)
                Text(detail).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.vertical, 3)
        .accessibilityElement(children: .combine)
    }
}
