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

    var body: some View {
        Sections {
            Section("Connection") {
                LabeledContent("Mac helper") {
                    if let status {
                        Label(status.running ? "Running" : "Stopped", systemImage: status.running ? "checkmark.circle" : "pause.circle")
                        if status.running {
                            if status.managed {
                                Button("Stop…") { stopping = true }
                            } else {
                                Text("Started outside Cobalt").foregroundStyle(.secondary)
                            }
                        } else {
                            Button("Start") { change("run", "Starting Sidekick…", "Sidekick is running.") }
                                .buttonStyle(.borderedProminent)
                        }
                    } else if refreshing { ProgressView().controlSize(.small) }
                }
                if let status, status.running {
                    LabeledContent("Reader connection") {
                        Text(status.watching.map { $0 ? "A reader is connected" : "Waiting for a reader" } ?? "Status unavailable")
                    }
                    if status.watching != true {
                        Text("Open Sidekick on your Kobo. Until it connects, requests stay in Terminal.")
                            .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                    Button("Send Test Question") {
                        session.testSidekick(target)
                    }.disabled(status.watching != true)
                }
                if !problem.isEmpty { Text(problem).foregroundStyle(.secondary) }
                HStack {
                    Button("Refresh") { Task { await refresh() } }
                        .disabled(refreshing)
                    Spacer()
                    PairSidekick(target: target)
                }
            }
            Section("Permission Requests") {
                Picker("Coding tool", selection: $agent) {
                    Text("Codex").tag("codex")
                    Text("Claude Code").tag("claude")
                }
                LabeledContent("Send permission requests to Sidekick") {
                    Button("Connect…") { installing = true }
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
        .alert("Connect \(agent == "codex" ? "Codex" : "Claude Code") to Sidekick?", isPresented: $installing) {
            Button("Cancel", role: .cancel) {}
            Button("Connect") {
                session.submit(target, "Connecting…", ToolCommand(["sidekick", "setup", agent]),
                               success: "Connected. Start a new session in your coding tool.")
            }
        } message: {
            Text("Cobalt will add a hook to this coding tool’s settings on your Mac so you can answer its requests on your Kobo.")
        }
        .alert("Stop Sidekick on this Mac?", isPresented: $stopping) {
            Button("Cancel", role: .cancel) {}
            Button("Stop", role: .destructive) { change("stop", "Stopping…", "Sidekick is stopped.") }
        } message: {
            Text("Deck and article sync also use this helper. Start it again here when you need them.")
        }
    }

    private func change(_ action: String, _ progress: String, _ success: String) {
        session.submit(target, progress, ToolCommand(["sidekick", action]), success: success)
    }

    private func refresh() async {
        guard !refreshing else { return }
        refreshing = true
        defer { refreshing = false }
        do {
            let result = try await ToolCommand(["sidekick", "status", "--json"]).run()
            status = try ToolCommand.decode(result, for: "sidekick status")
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
        Button("Pair \(target.reader)…") { pairing = true }
            .sheet(isPresented: $pairing) {
                VStack(alignment: .leading, spacing: 14) {
                    Text("Pair \(target.reader) with this Mac?").font(.title2.bold())
                    Text("This updates the connection for Sidekick, Deck, Books and Paperterm. It replaces any previous Mac pairing for these apps.")
                        .fixedSize(horizontal: false, vertical: true)
                    Toggle("Use Tailscale only", isOn: $tailnet)
                    Text(tailnet ? "Your Kobo will use only Tailscale to reach this Mac. Both devices need to be on your tailnet." : "To use your Kobo away from home, turn on Tailscale on both devices before pairing. Wi-Fi at home still works.")
                        .foregroundStyle(.secondary)
                    HStack {
                        Spacer()
                        Button("Cancel") { pairing = false }.keyboardShortcut(.cancelAction)
                        Button("Pair") {
                            pairing = false
                            let command = ToolCommand(["sidekick", "init"] + (tailnet ? ["--tailnet"] : []), reader: target.reader)
                            session.perform(target, "Pairing \(target.reader)…") {
                                let output = String(decoding: try await command.run(), as: UTF8.self)
                                var text = "Paired with \(target.reader)."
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
