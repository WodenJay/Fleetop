"""Package the native Windows executable and check the icon GPUI loads."""

import ctypes
import filecmp
import sys
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile

binary, cli, output = map(Path, sys.argv[1:])
with ZipFile(output, 'w', ZIP_DEFLATED) as archive:
    archive.write(binary, 'fleetop-gui.exe')
    archive.write(cli, 'fleetop.exe')

with ZipFile(output) as archive:
    if archive.namelist() != ['fleetop-gui.exe', 'fleetop.exe']:
        sys.exit('Unexpected Windows ZIP contents')
    for source, subsystem in [(cli, 3), (binary, 2)]:  # Console, Windows GUI
        exe = archive.extract(source.name, output.parent)
        if not filecmp.cmp(source, exe, shallow=False):
            sys.exit(f'{source.name} differs from build')
        with open(exe, 'rb') as pe:
            pe.seek(0x3C)
            header = int.from_bytes(pe.read(4), 'little')
            pe.seek(header)
            if pe.read(6) != b'PE\0\0\x64\x86':
                sys.exit('Expected an AMD64 PE executable')
            pe.seek(header + 24 + 68)
            if int.from_bytes(pe.read(2), 'little') != subsystem:
                sys.exit(f'Wrong PE subsystem for {source.name}')

exe = str(output.parent / 'fleetop-gui.exe')

kernel = ctypes.WinDLL('kernel32', use_last_error=True)
kernel.LoadLibraryExW.restype = ctypes.c_void_p
kernel.FindResourceW.restype = ctypes.c_void_p
module = ctypes.c_void_p(kernel.LoadLibraryExW(exe, None, 2))  # LOAD_LIBRARY_AS_DATAFILE
if not module:
    raise ctypes.WinError(ctypes.get_last_error())
if not kernel.FindResourceW(module, 1, 14):  # RT_GROUP_ICON, ID 1
    sys.exit('Missing Fleetop icon resource ID 1')
