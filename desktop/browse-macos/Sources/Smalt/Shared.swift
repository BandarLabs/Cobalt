import Foundation
import SmaltC

/// What the windows of Smalt share, whatever they are written in. It is Rust,
/// in desktop/smalt-host, and is asked as the engine is: by a message that is
/// answered with another one. desktop/smalt-c says which there are.
enum Shared {
    static func asks(_ m: Msg) -> Msg? {
        let bytes = [UInt8](m.bytes)
        var size = 0
        guard let said = smalt_ask(bytes, bytes.count, &size) else { return nil }
        defer { smalt_free(said, size) }
        // The length comes first, and is known already.
        return Msg(body: Data(bytes: said + 4, count: size - 4))
    }
    static func asks(_ kind: Character, _ fields: String...) -> String? {
        asks(Msg(kind, 0, fields)).flatMap { $0.fields.isEmpty ? nil : $0.text(0) }
    }
}
