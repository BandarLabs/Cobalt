"""macOS rusage_info_v4 instructions for the spawned page process."""
import ctypes
import sys

values = (ctypes.c_uint64 * 64)()
lib = ctypes.CDLL('/usr/lib/libproc.dylib')
status = lib.proc_pid_rusage(int(sys.argv[1]), 4, ctypes.byref(values))
print(values[31] if status == 0 else 0)
