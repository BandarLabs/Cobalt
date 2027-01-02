import AppKit
import LocalAuthentication

/// A bar above the page that offers to fill a login in, or to keep one. The
/// page can neither choose an account nor press anything here.
final class LoginBar: NSObject {
    let bar = NSStackView()
    weak var window: NSWindow?
    private let label = NSTextField(labelWithString: "")
    private let accounts = NSPopUpButton()
    private let action = NSButton(), other = NSButton()
    private static let queue = DispatchQueue(label: "smalt.keychain", qos: .userInitiated)
    /// Counts what the bar has been for, so that an answer that comes late is
    /// not taken for one to something else.
    private var generation = 0
    private var waiting: Waiting?
    private var named = Named()
    private var fields = [String]()
    private var authentication: LAContext?
    var send: ((LoginSite, [String], String, Data) -> Void)?
    var notice: ((String) -> Void)?
    /// What to do with a login goes with the page. What to keep outlives it, as
    /// most sites show another page after signing in, and names its own site.
    var site: LoginSite? {
        didSet { if waiting == nil, site != oldValue { dismiss() } }
    }
    static var enabled: Bool { UserDefaults.standard.object(forKey: "offerPasswords") as? Bool ?? true }

    func controls() -> [NSView] {
        let later = NSButton(title: "Not Now", target: self, action: #selector(dismiss))
        (action.target, action.action) = (self, #selector(accept))
        (other.title, other.target, other.action) = ("Never for This Site", self, #selector(refuse))
        for b in [action, other, later] { b.bezelStyle = .accessoryBarAction }
        label.lineBreakMode = .byTruncatingMiddle
        label.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        accounts.widthAnchor.constraint(lessThanOrEqualToConstant: 240).isActive = true
        return [NSImageView(image: NSImage(systemSymbolName: "key", accessibilityDescription: "Passwords")!), label, NSView(), accounts, other, later, action]
    }
    @objc func dismiss() {
        generation += 1
        authentication?.invalidate()
        authentication = nil
        bar.isHidden = true
        fields = []
        waiting = nil
        accounts.removeAllItems()
    }

    /// The system may need to ask for something before it answers. That is not
    /// waited for here, and what comes of it is only used if nothing has
    /// changed since.
    private func perform<T>(_ work: @escaping () throws -> T, then: @escaping (T) -> Void) {
        let ticket = generation
        Self.queue.async { [weak self] in
            let result = Result { try work() }
            DispatchQueue.main.async {
                guard let self, self.generation == ticket, Self.enabled else { return }
                do { then(try result.get()) } catch {
                    self.dismiss()
                    self.notice?("The keychain did not give or take this password")
                }
            }
        }
    }
    private func after(_ seconds: Double, _ then: @escaping () -> Void) {
        let ticket = generation
        DispatchQueue.main.asyncAfter(deadline: .now() + seconds) { [weak self] in if self?.generation == ticket { then() } }
    }

    #if CHECKS
    /// What pages have said, without what was typed.
    private(set) var heard = ""
    #endif
    func hear(_ m: Msg) {
        #if CHECKS
        heard += " " + m.text(2) + (m.text(2) == "offer" ? "(\(m.text(3) != "0" ? "name" : "")\(m.text(4) != "0" ? "+password" : ""))" : "")
        #endif
        guard Self.enabled, let site, site.accepts(m), m.fields.count >= 5 else { return }
        let account = m.text(3)
        switch m.text(2) {
        case "who": named.note(account, at: site.origin)
        case "save":
            let whose = account.isEmpty ? named.account(at: site.origin) ?? "" : account
            let bad = CharacterSet.controlCharacters.union(.illegalCharacters)
            guard !whose.isEmpty, !m.fields[4].isEmpty, whose.rangeOfCharacter(from: bad) == nil, !LoginStore.never.contains(site.origin) else { return }
            dismiss()
            waiting = Waiting(site: site, account: whose, password: m.fields[4])
            after(60, dismiss)
        case "gone": if waiting?.site == site { offerToKeep() }
        case "again": if waiting?.site.origin == site.origin { dismiss() }
        case "offer":
            guard waiting == nil, window?.isKeyWindow == true, UInt32(m.text(3)) != nil, UInt32(m.text(4)) != nil else { return }
            let shown = m.text(5)
            offerToFill([m.text(3), m.text(4)], shown.isEmpty ? named.account(at: site.origin) : shown)
        default: return
        }
    }
    /// Another page is there. If that is one that asks for a password again it
    /// says so soon.
    func arrived(at new: LoginSite?, status: Double) {
        site = new
        guard waiting?.step == .waits else { return }
        if status >= 400 || status == 0 { return dismiss() }
        after(2.5) { [weak self] in self?.offerToKeep() }
    }

    private func offerToKeep() {
        guard let w = waiting, w.step == .waits else { return }
        waiting?.step = .asked
        perform(LoginStore(origin: w.site.origin).accounts) { [weak self] names in
            guard let self else { return }
            waiting?.update = names.contains(w.account)
            show(w.site, "Save the password for", "Never for This Site", waiting?.update == true ? "Update Password" : "Save Password")
            accounts.addItem(withTitle: w.account)
            accounts.isEnabled = false
        }
    }
    private func offerToFill(_ wanted: [String], _ whose: String?) {
        guard let site, fields != wanted else { return }
        dismiss()
        fields = wanted
        after(60, dismiss)
        perform(LoginStore(origin: site.origin).accounts) { [weak self] names in
            guard let self else { return }
            guard !names.isEmpty else { return bar.isHidden = true }
            show(site, "Sign in to", nil, wanted[1] == "0" ? "Fill Username" : "Fill Password")
            accounts.addItems(withTitles: names)
            accounts.isEnabled = true
            if let whose, names.contains(whose) { accounts.selectItem(withTitle: whose) }
        }
    }
    private func show(_ site: LoginSite, _ what: String, _ second: String?, _ first: String) {
        label.stringValue = what + " " + LoginStore.Login(origin: site.origin, account: "").host
        label.toolTip = site.origin
        accounts.removeAllItems()
        (action.title, other.isHidden) = (first, second == nil)
        bar.isHidden = false
    }

    @objc private func accept() {
        guard Self.enabled, window?.isKeyWindow == true else { return dismiss() }
        if let w = waiting {
            dismiss()
            let store = LoginStore(origin: w.site.origin)
            return perform({ try store.save(w.password, for: w.account, update: w.update) }) { [weak self] in
                self?.notice?("Password saved in the keychain")
                NotificationCenter.default.post(name: PasswordsWindow.changed, object: nil)
            }
        }
        guard let site, let account = accounts.titleOfSelectedItem, fields.count == 2 else { return }
        let chosen = fields
        dismiss()
        if chosen[1] == "0" {
            named.note(account, at: site.origin)
            send?(site, chosen, account, Data())
            return
        }
        let ticket = generation
        authentication = LoginBar.owner("fill the password for " + (label.toolTip ?? site.origin)) { [weak self] isOwner in
            guard let self, generation == ticket, Self.enabled, isOwner, self.site == site else { return }
            authentication = nil
            perform({ try LoginStore(origin: site.origin).password(for: account) }) { [weak self] password in
                guard let self, self.site == site, window?.isKeyWindow == true else { return }
                send?(site, chosen, account, password)
            }
        }
    }
    @objc private func refuse() {
        if let w = waiting, !LoginStore.never.contains(w.site.origin) { LoginStore.never.append(w.site.origin) }
        NotificationCenter.default.post(name: PasswordsWindow.changed, object: nil)
        dismiss()
    }
    /// Has whoever is there show that this Mac is theirs, with a finger or the
    /// password of the account.
    static func owner(_ why: String, _ then: @escaping (Bool) -> Void) -> LAContext {
        let c = LAContext()
        #if CHECKS
        if ProcessInfo.processInfo.environment["SMALT_OWNER"] == "1" {
            DispatchQueue.main.async { then(true) }
            return c
        }
        #endif
        c.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: why) { ok, _ in DispatchQueue.main.async { then(ok) } }
        return c
    }
}
