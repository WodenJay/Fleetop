"""Package the native Windows executable and check the icon GPUI loads."""

import ctypes
import shutil
import sys
from pathlib import Path

binary, output = map(Path, sys.argv[1:])
shutil.copyfile(binary, output)
with output.open('rb') as pe:
    pe.seek(0x3C)
    header = int.from_bytes(pe.read(4), 'little')
    pe.seek(header)
    if pe.read(6) != b'PE\0\0\x64\x86':
        sys.exit('Expected an AMD64 PE executable')
    pe.seek(header + 24 + 68)
    if int.from_bytes(pe.read(2), 'little') != 2:
        sys.exit('Expected the Windows GUI subsystem')

kernel = ctypes.WinDLL('kernel32', use_last_error=True)
kernel.LoadLibraryExW.restype = ctypes.c_void_p
kernel.FindResourceW.restype = ctypes.c_void_p
module = ctypes.c_void_p(kernel.LoadLibraryExW(str(output), None, 2))  # LOAD_LIBRARY_AS_DATAFILE
if not module:
    raise ctypes.WinError(ctypes.get_last_error())
if not kernel.FindResourceW(module, 1, 14):  # RT_GROUP_ICON, ID 1
    sys.exit('Missing Fleetop icon resource ID 1')
