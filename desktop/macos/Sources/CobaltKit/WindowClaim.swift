import Darwin
import Foundation

/// One interactive Cobalt per user, including direct launches from kobo ui.
/// The kernel releases the lock on exit, even after a crash. Never unlink
/// the file: another launch may already have it open.
public final class WindowClaim {
    private let descriptor: Int32

    public init(file: URL) throws {
        descriptor = open(file.path, O_RDWR | O_CREAT | O_CLOEXEC | O_NOFOLLOW, 0o600)
        guard descriptor >= 0 else { throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO) }
    }

    deinit { close(descriptor) }

    /// Acquire the lock, or return the PID of the copy that has it.
    public func acquire() throws -> pid_t? {
        while true {
            var lock = flock(l_start: 0, l_len: 0, l_pid: 0, l_type: Int16(F_WRLCK), l_whence: Int16(SEEK_SET))
            if fcntl(descriptor, F_SETLK, &lock) == 0 { return nil }
            if errno == EINTR { continue }
            guard errno == EAGAIN || errno == EACCES, fcntl(descriptor, F_GETLK, &lock) == 0 else {
                throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
            }
            // The owner may have quit between F_SETLK and F_GETLK.
            if lock.l_type != F_UNLCK { return lock.l_pid }
        }
    }
}
