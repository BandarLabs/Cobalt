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
        m.kind == "@" && m.text(0) == document && m.text(1) == origin
    }

    func fill(tab: UInt32, fields: [String], account: String, password: Data) -> Msg {
        var m = Msg("@", tab, [document, origin] + fields + [account])
        m.fields.append(password)
        return m
    }
}

/// Local generic passwords in the user's login keychain. The app is also
/// built ad hoc, without an entitlement for a shared Keychain access group.
struct LoginStore {
    let origin: String

    private var query: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: "com.bandarlabs.smalt.login." + origin,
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
            q[kSecAttrLabel as String] = "Smalt — " + origin
            q[kSecValueData as String] = password
            try check(SecItemAdd(q as CFDictionary, nil))
        }
    }

    func delete(_ account: String) throws {
        try check(SecItemDelete(query(account) as CFDictionary))
    }
}
