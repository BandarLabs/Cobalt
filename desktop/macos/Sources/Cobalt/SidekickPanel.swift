import CobaltKit
import SwiftUI

struct SidekickPanel: View {
    let target: ToolTarget
    @EnvironmentObject private var session: ToolSession
    @EnvironmentObject private var desk: Desk
    @State private var status: SidekickStatus?
    @State private var problem = ""
    @State private var agent = "codex"
    @State private var installing = false
    @State private var stopping = false
    @State private var refreshing = false
    /// The switch as last flipped here, shown until the next status says.
    @State private var rendering: Bool?

    var body: some View {
        Sections {
            Section("Connection".cobaltText) {
                LabeledContent("Mac helper".cobaltText) {
                    if let status {
                        Label(status.running ? "Running".cobaltText : "Stopped".cobaltText, systemImage: status.running ? "checkmark.circle" : "pause.circle")
                        if status.running {
                            if status.managed {
                                Button("Stop…".cobaltText) { stopping = true }
                            } else {
                                Text("Started outside Cobalt".cobaltText).foregroundStyle(.secondary)
                            }
                        } else {
                            Button("Start".cobaltText) { change("run", "Starting Sidekick…", "Sidekick is running.") }
                                .buttonStyle(.borderedProminent)
                        }
                    } else if refreshing { ProgressView().controlSize(.small) }
                }
                if let status, status.running {
                    LabeledContent("Reader connection".cobaltText) {
                        Text((status.watching.map { $0 ? "A reader is connected" : "Waiting for a reader" } ?? "Status unavailable").cobaltText)
                    }
                    if status.watching != true {
                        Text("Open Sidekick on your Kobo. Until it connects, requests stay in Terminal.".cobaltText)
                            .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                    Button("Send Test Question".cobaltText) {
                        session.testSidekick(target)
                    }.disabled(status.watching != true)
                }
                Toggle("Render web pages for Browse".cobaltText, isOn: Binding(
                    get: { rendering ?? status?.browse?.on ?? true },
                    set: { render($0) }
                ))
                .disabled(session.active != nil || status?.browse == nil)
                if rendering ?? true, let needs = status?.browse?.needs {
                    Text(needs).foregroundStyle(.secondary)
                }
                if !problem.isEmpty { Text(problem).foregroundStyle(.secondary) }
                HStack {
                    Button("Refresh".cobaltText) { Task { await refresh() } }
                        .disabled(refreshing)
                    Spacer()
                    PairSidekick(target: target)
                }
            }
            Section("Permission Requests".cobaltText) {
                Picker("Coding tool".cobaltText, selection: $agent) {
                    Text("Codex".cobaltText).tag("codex")
                    Text("Claude Code".cobaltText).tag("claude")
                }
                LabeledContent("Send permission requests to Sidekick".cobaltText) {
                    Button("Connect…".cobaltText) { installing = true }
                }
            }
        }
        .task(id: session.active) {
            if desk.rendering {
                status = try? JSONDecoder().decode(SidekickStatus.self, from: Data(#"{"running":true,"managed":true,"watching":false}"#.utf8))
                return
            }
            guard session.active == nil else { return }
            repeat {
                await refresh()
                do { try await Task.sleep(for: .seconds(8)) } catch { return }
            } while !Task.isCancelled
        }
        .alert(InterfaceLanguage.format("Connect {0} to Sidekick?", "\(agent == "codex" ? "Codex" : "Claude Code")"), isPresented: $installing) {
            Button("Cancel".cobaltText, role: .cancel) {}
            Button("Connect".cobaltText) {
                session.submit(target, "Connecting…", ToolCommand(["sidekick", "setup", agent]),
                               success: "Connected. Start a new session in your coding tool.")
            }
        } message: {
            Text("Cobalt will add a hook to this coding tool’s settings on your Mac so you can answer its requests on your Kobo.".cobaltText)
        }
        .alert("Stop Sidekick on this Mac?", isPresented: $stopping) {
            Button("Cancel".cobaltText, role: .cancel) {}
            Button("Stop".cobaltText, role: .destructive) { change("stop", "Stopping…", "Sidekick is stopped.") }
        } message: {
            Text("Deck and article sync also use this helper. Start it again here when you need them.".cobaltText)
        }
    }

    private func change(_ action: String, _ progress: String, _ success: String) {
        session.submit(target, progress, ToolCommand(["sidekick", action]), success: success)
    }

    /// Turns Browse rendering on or off with the CLI, which pairs the
    /// reader when turning it on and the reader can be found.
    private func render(_ on: Bool) {
        rendering = on
        let command = ToolCommand(["sidekick", "browser", on ? "on" : "off"], reader: on ? target.reader : nil)
        session.perform(target, on ? "Turning on rendering…" : "Turning off rendering…") {
            let output = String(decoding: try await command.run(), as: UTF8.self)
            guard on else { return ("Browse no longer renders web pages through this Mac.", nil) }
            if output.contains("not found just now") {
                return (InterfaceLanguage.format("Rendering is on. {0} is paired for it when it is next found.", "\(target.reader)"), nil)
            }
            var text = "Browse renders web pages through this Mac."
            if output.contains("Close Cobalt") { text += " Reopen Cobalt on your Kobo." }
            return (text, nil)
        }
    }

    private func refresh() async {
        guard !refreshing else { return }
        refreshing = true
        defer { refreshing = false }
        do {
            let result = try await ToolCommand(["sidekick", "status", "--json"]).run()
            status = try ToolCommand.decode(result, for: "sidekick status")
            rendering = nil
            problem = ""
        } catch { status = nil; problem = error.localizedDescription }
    }
}

struct PairSidekick: View {
    let target: ToolTarget
    @EnvironmentObject private var session: ToolSession
    @State private var pairing = false
    @State private var tailnet = false

    var body: some View {
        Button(InterfaceLanguage.format("Pair {0}…", "\(target.reader)")) { pairing = true }
            .sheet(isPresented: $pairing) {
                VStack(alignment: .leading, spacing: 14) {
                    Text(InterfaceLanguage.format("Pair {0} with this Mac?", "\(target.reader)")).font(.title2.bold())
                    Text("This updates the connection for Sidekick, Deck, Books and Paperterm. It replaces any previous Mac pairing for these apps.".cobaltText)
                        .fixedSize(horizontal: false, vertical: true)
                    Toggle("Use Tailscale only".cobaltText, isOn: $tailnet)
                    Text(tailnet ? "Your Kobo will use only Tailscale to reach this Mac. Both devices need to be on your tailnet.".cobaltText : "To use your Kobo away from home, turn on Tailscale on both devices before pairing. Wi-Fi at home still works.".cobaltText)
                        .foregroundStyle(.secondary)
                    HStack {
                        Spacer()
                        Button("Cancel".cobaltText) { pairing = false }.keyboardShortcut(.cancelAction)
                        Button("Pair".cobaltText) {
                            pairing = false
                            let command = ToolCommand(["sidekick", "init"] + (tailnet ? ["--tailnet"] : []), reader: target.reader)
                            session.perform(target, InterfaceLanguage.format("Pairing {0}…", "\(target.reader)")) {
                                let output = String(decoding: try await command.run(), as: UTF8.self)
                                var text = InterfaceLanguage.format("Paired with {0}.", "\(target.reader)")
                                if output.contains("Close Cobalt") { text += " Reopen Cobalt on your Kobo." }
                                if output.contains("earlier certificate") { text += " Stop and restart Sidekick on your Mac." }
                                return (text, nil)
                            }
                        }.keyboardShortcut(.defaultAction)
                    }
                }.padding(22).frame(width: 420)
            }
    }
}
