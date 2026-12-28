import AppKit
import LocalAuthentication

/// Native controls above the page. The page can neither pick an account nor
/// accept a save, even while a sheet or a Keychain operation is pending.
final class LoginBar: NSObject {
    let bar = NSStackView()
    weak var window: NSWindow?
    private let label = NSTextField(labelWithString: "")
    private let accounts = NSPopUpButton()
    private let action = NSButton()
    private let remove = NSButton()
    private static let queue = DispatchQueue(label: "smalt.keychain", qos: .userInitiated)
    private var generation = 0
    private var save: (site: LoginSite, account: String, password: Data, update: Bool)?
    private var fields = [String]()
    private var authentication: LAContext?
    var send: ((LoginSite, [String], String, Data) -> Void)?
    var notice: ((String) -> Void)?
    var site: LoginSite? {
        didSet {
            // A submitted login usually navigates immediately. The save offer
            // still names the submitting origin. A fill can never follow it.
            if save == nil { dismiss() }
        }
    }
    static var enabled: Bool { UserDefaults.standard.object(forKey: "offerPasswords") as? Bool ?? true }

    func controls() -> [NSView] {
        let later = NSButton(title: "Not Now", target: self, action: #selector(dismiss))
        (action.target, action.action) = (self, #selector(accept))
        (remove.title, remove.target, remove.action) = ("Remove…", self, #selector(forget))
        for b in [action, remove, later] { b.bezelStyle = .accessoryBarAction }
        label.lineBreakMode = .byTruncatingMiddle
        label.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        accounts.widthAnchor.constraint(lessThanOrEqualToConstant: 240).isActive = true
        return [NSImageView(image: NSImage(systemSymbolName: "key", accessibilityDescription: "Passwords")!),
                label, NSView(), accounts, remove, later, action]
    }

    @objc func dismiss() {
        generation += 1
        authentication?.invalidate()
        authentication = nil
        bar.isHidden = true
        fields = []
        save = nil
        accounts.removeAllItems()
    }

    /// Security.framework may need to unlock a keychain. Never wait for it
    /// on the main thread, or apply a result after the user has moved on.
    private func perform<T>(_ work: @escaping () throws -> T, then: @escaping (T) -> Void) {
        let ticket = generation
        Self.queue.async { [weak self] in
            let result = Result { try work() }
            DispatchQueue.main.async { [weak self] in
                guard let self, generation == ticket, Self.enabled else { return }
                do { then(try result.get()) }
                catch { dismiss(); notice?("Smalt couldn’t access this login in Keychain.") }
            }
        }
    }

    func hear(_ message: Msg) {
        guard Self.enabled, let site, site.accepts(message), message.fields.count == 5,
              window?.isKeyWindow == true else { return }
        let store = LoginStore(origin: site.origin)
        let saving = message.text(2) == "save"
        if saving {
            let account = message.text(3)
            guard !account.isEmpty, !message.fields[4].isEmpty, !account.unicodeScalars.contains(where: {
                CharacterSet.controlCharacters.contains($0) || CharacterSet.illegalCharacters.contains($0)
            }) else { return }
            dismiss()
            save = (site, account, message.fields[4], false)
        } else {
            guard save == nil, message.text(2) == "offer",
                  UInt32(message.text(3)) != nil, UInt32(message.text(4)) != nil else { return }
            dismiss()
            fields = [message.text(3), message.text(4)]
        }
        let ticket = generation
        DispatchQueue.main.asyncAfter(deadline: .now() + 60) { [weak self] in
            if self?.generation == ticket { self?.dismiss() }
        }
        perform(store.accounts) { [weak self] names in
            guard let self else { return }
            if let pending = save {
                let update = names.contains(pending.account)
                save?.update = update
                label.stringValue = "Password for " + site.origin
                accounts.addItem(withTitle: pending.account)
                action.title = update ? "Update Password" : "Save Password"
            } else {
                guard !names.isEmpty else { return dismiss() }
                label.stringValue = "Sign in to " + site.origin
                accounts.addItems(withTitles: names)
                action.title = "Fill Password"
            }
            label.toolTip = site.origin
            accounts.isEnabled = !saving
            remove.isHidden = saving
            bar.isHidden = false
        }
    }

    @objc private func accept() {
        guard Self.enabled, window?.isKeyWindow == true else { return dismiss() }
        if let pending = save {
            dismiss()
            let store = LoginStore(origin: pending.site.origin)
            perform({
                try store.save(pending.password, for: pending.account, update: pending.update)
            }) { [weak self] in self?.notice?("Password saved in Keychain.") }
            return
        }
        guard let site, let account = accounts.titleOfSelectedItem, fields.count == 2 else { return }
        let selected = fields
        dismiss()
        let ticket = generation
        let context = LAContext()
        authentication = context
        context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: "Fill the password for " + site.origin) { [weak self] ok, _ in
            DispatchQueue.main.async { [weak self] in
                guard let self, generation == ticket, Self.enabled, ok, self.site == site else { return }
                authentication = nil
                perform({ try LoginStore(origin: site.origin).password(for: account) }) { [weak self] password in
                    guard let self, self.site == site, window?.isKeyWindow == true else { return }
                    send?(site, selected, account, password)
                }
            }
        }
    }

    @objc private func forget() {
        guard let site, save == nil, let account = accounts.titleOfSelectedItem, let window else { return }
        let alert = NSAlert()
        alert.messageText = "Remove this saved password?"
        alert.informativeText = account + "\n" + site.origin
        alert.addButton(withTitle: "Cancel")
        alert.addButton(withTitle: "Remove").hasDestructiveAction = true
        let ticket = generation
        alert.asks(window) { [weak self] response in
            guard let self, response == .alertSecondButtonReturn, generation == ticket else { return }
            dismiss()
            perform({ try LoginStore(origin: site.origin).delete(account) }) { [weak self] in
                self?.notice?("Password removed.")
            }
        }
    }
}
