import os
import pwd
import subprocess
import sys

# UID assignments and login names can change between rounds.
cpu_enabled = os.environ['fleetop_cpu'] == '1'
users = {}
printable = bytes(c if 32 <= c <= 126 else 63 for c in range(256))
out = sys.stdout.buffer
details = bytearray()


def login(uid):
    if uid not in users:
        try:
            name = pwd.getpwuid(uid).pw_name
        except (KeyError, OSError):
            name = str(uid)
        if not name or not all('!' <= c <= '~' for c in name):
            name = str(uid)
        users[uid] = name.encode()
    return users[uid]


def lifetimes(pids):
    # Preserve procps rounding and lifetime semantics, separate from the
    # interval counters below. Older ps versions lack quick selection.
    columns = 'pid=,pcpu=,etimes=' if cpu_enabled else 'pid=,etimes='
    for option in ('-q', '-p'):
        result = subprocess.run(['ps', '-ww', option, b','.join(pids), '-o', columns],
                                stdout=subprocess.PIPE)
        if result.returncode == 0 or result.stdout:
            break
    times = {}
    for line in result.stdout.splitlines():
        fields = line.split()
        if len(fields) == (3 if cpu_enabled else 2) and fields[0].isdigit():
            times[fields[0]] = (fields[1] if cpu_enabled else b'-', fields[-1])
    return times


def read(directory, name):
    with os.fdopen(os.open(name, os.O_RDONLY, dir_fd=directory), 'rb') as stream:
        return stream.read()


def sample(pid, directory, lifetime=None):
    # The directory keeps its effective owner even for non-dumpable tasks.
    uid = os.fstat(directory).st_uid
    comm, _, tail = read(directory, 'stat').rpartition(b') ')
    fields = tail.split()
    if not comm.startswith(pid + b' (') or len(fields) < 20:
        return
    start = fields[19]
    if not start.isdigit():
        return
    owner = login(uid)
    if lifetime is not None:
        try:
            argv = read(directory, 'cmdline')
        except OSError:
            argv = b''
        if os.fstat(directory).st_uid != uid:
            return
        if argv:
            import hashlib
            digest = hashlib.sha256(argv).hexdigest().encode()
            details.extend(b'digest ' + pid + b' ' + digest + b'\n')
        cpu, elapsed = lifetime
        details.extend(b' '.join((b'ps', pid, owner, cpu, elapsed)) + b'\n')
        details.extend(b'args ' + pid + b' ' + start + b' ' + argv.hex().encode() + b'\n')

    # A vendor can also report a thread ID. Only top-level processes
    # contribute CPU counters; their ticks already include the threads.
    if pid not in tasks:
        return
    user, system = fields[11], fields[12]
    if not (user.isdigit() and system.isdigit()):
        return
    name = comm[len(pid) + 2:].translate(printable)
    ticks = str(int(user) + int(system)).encode()
    out.write(b' '.join((b't', pid, owner, start, ticks, name)) + b'\n')


def open_pid(pid):
    return os.open(b'/proc/' + pid, os.O_DIRECTORY | os.O_PATH)


# Pin job directories across ps. If a PID is recycled, relative reads on
# the old descriptor fail rather than attaching a new command to the job.
tasks = dict.fromkeys(pid for pid in os.listdir(b'/proc/') if pid.isdigit()) if cpu_enabled else {}
jobs = os.fdopen(3, 'rb').read().split()
for offset in range(0, len(jobs), 64):
    batch = {}
    try:
        for pid in jobs[offset:offset + 64]:
            try:
                batch[pid] = open_pid(pid)
            except (FileNotFoundError, PermissionError, ProcessLookupError):
                continue
        if batch:
            times = lifetimes(batch)
            for pid, directory in batch.items():
                try:
                    sample(pid, directory, times.get(pid, (b'-', b'-')))
                except OSError:
                    continue
    finally:
        for directory in batch.values():
            os.close(directory)

for pid in jobs:
    tasks.pop(pid, None)
for pid in tasks:
    try:
        directory = open_pid(pid)
        try:
            sample(pid, directory)
        finally:
            os.close(directory)
    except OSError:
        continue

if details:
    out.write(b'@fleetop:process\n')
    out.write(details)
