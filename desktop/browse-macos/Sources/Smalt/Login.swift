import Foundation
import Security

/// Only the broker can announce a committed document. A page title, address
/// bar edit or renderer message must never choose the Keychain service.
struct LoginSite: Equatable {
    let document: String
    let origin: String

    init?(_ arrival: Msg, isPrivate: Bool) {
        guard !isPrivate, arrival.kind == "D", arrival.fields.count == 5, arrival.text(2) == "0",
              (200..<300).contains(arrival.number(1)), (UInt64(arrival.text(3)) ?? 0) > 0 else { return nil }
        let origin = arrival.text(4)
        guard let url = URLComponents(string: origin), url.scheme == "https",
              let host = url.host, !host.isEmpty, url.user == nil, url.password == nil,
              url.path.isEmpty, url.query == nil, url.fragment == nil else { return nil }
        self.document = arrival.text(3)
        self.origin = origin
    }

    func accepts(_ m: Msg) -> Bool {
        m.kind == "$" && m.text(0) == document && m.text(1) == origin
    }

    func fill(tab: UInt32, fields: [String], account: String, password: Data) -> Msg {
        var m = Msg("$", tab, [document, origin] + fields + [account])
        m.fields.append(password)
        return m
    }
}

/// Local generic passwords in the user's login keychain. The app is also
/// built ad hoc, without an entitlement for a shared Keychain access group.
struct LoginStore {
    let origin: String
    private static let service = "com.bandarlabs.smalt.login."
    /// "Smlt", by which all of them are found without asking for what other
    /// programs keep there.
    private static let maker = 0x536D_6C74

    struct Login: Equatable { let origin: String, account: String }
    /// Of every site. The passwords are not read.
    static func all() throws -> [Login] {
        let q: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword, kSecAttrCreator as String: maker, kSecAttrSynchronizable as String: false,
            kSecMatchLimit as String: kSecMatchLimitAll, kSecReturnAttributes as String: true,
        ]
        var result: CFTypeRef?
        let status = SecItemCopyMatching(q as CFDictionary, &result)
        if status == errSecItemNotFound { return [] }
        guard status == errSecSuccess, let items = result as? [[String: Any]] else { throw Failure(status: status) }
        return items.compactMap { i in
            guard let of = i[kSecAttrService as String] as? String, of.hasPrefix(service), let account = i[kSecAttrAccount as String] as? String else { return nil }
            return Login(origin: String(of.dropFirst(service.count)), account: account)
        }.sorted { ($0.host, $0.account) < ($1.host, $1.account) }
    }
    /// Sites that the owner wants nothing kept of.
    static var never: [String] {
        get { UserDefaults.standard.stringArray(forKey: "neverPasswords") ?? [] }
        set { UserDefaults.standard.set(newValue, forKey: "neverPasswords") }
    }

    private var query: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: Self.service + origin,
         kSecAttrSynchronizable as String: false]
    }

    private func query(_ account: String) -> [String: Any] {
        var q = query
        q[kSecAttrAccount as String] = account
        return q
    }

    struct Failure: Error {
        let status: OSStatus
    }

    private func check(_ status: OSStatus) throws {
        if status != errSecSuccess { throw Failure(status: status) }
    }

    /// No password data is requested until the user picks Fill.
    func accounts() throws -> [String] {
        var q = query
        q[kSecMatchLimit as String] = kSecMatchLimitAll
        q[kSecReturnAttributes as String] = true
        var result: CFTypeRef?
        let status = SecItemCopyMatching(q as CFDictionary, &result)
        if status == errSecItemNotFound { return [] }
        try check(status)
        guard let items = result as? [[String: Any]] else { throw Failure(status: errSecDecode) }
        return items.compactMap { $0[kSecAttrAccount as String] as? String }.sorted()
    }

    func password(for account: String) throws -> Data {
        var q = query(account)
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: CFTypeRef?
        try check(SecItemCopyMatching(q as CFDictionary, &result))
        guard let data = result as? Data, !data.isEmpty else { throw Failure(status: errSecDecode) }
        return data
    }

    /// A duplicate must not silently turn a Save into an Update.
    func save(_ password: Data, for account: String, update: Bool) throws {
        var q = query(account)
        if update {
            try check(SecItemUpdate(q as CFDictionary, [kSecValueData as String: password] as CFDictionary))
        } else {
            q[kSecAttrLabel as String] = "Smalt: " + (URL(string: origin)?.host ?? origin)
            q[kSecAttrCreator as String] = Self.maker
            q[kSecValueData as String] = password
            try check(SecItemAdd(q as CFDictionary, nil))
        }
    }

    func delete(_ account: String) throws {
        try check(SecItemDelete(query(account) as CFDictionary))
    }
}

extension LoginStore.Login {
    /// The site as it is known, with a port if that is an unusual one.
    var host: String { origin.hasPrefix("https://") ? String(origin.dropFirst(8)) : origin }
}

/// What was sent from a page, until it shows whether it was right.
///
/// A site says no by asking again: in the same form, or on the next page. It
/// says yes by no longer asking. Only then is there something worth keeping.
struct Waiting {
    enum Step { case waits, asked }
    let site: LoginSite, account: String, password: Data
    var update = false, step = Step.waits
}

/// The name typed in the first of two steps, for the password in the second.
/// It is not written anywhere.
struct Named {
    private var last: (origin: String, account: String, at: Date)?
    mutating func note(_ account: String, at origin: String, now: Date = Date()) { last = (origin, account, now) }
    func account(at origin: String, now: Date = Date()) -> String? {
        last.flatMap { $0.origin == origin && now.timeIntervalSince($0.at) < 600 ? $0.account : nil }
    }
}
