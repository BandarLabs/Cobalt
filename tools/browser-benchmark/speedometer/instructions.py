"""macOS rusage_info_v4 instructions for the spawned page process."""
import ctypes
import sys

# The comparison omits an unavailable instruction counter. Linux reports
# CPU time through the engine, but has no proc_pid_rusage equivalent.
if sys.platform != "darwin":
    print(0)
    sys.exit(0)

values = (ctypes.c_uint64 * 64)()
lib = ctypes.CDLL('/usr/lib/libproc.dylib')
status = lib.proc_pid_rusage(int(sys.argv[1]), 4, ctypes.byref(values))
print(values[31] if status == 0 else 0)
