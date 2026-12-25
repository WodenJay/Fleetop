import os
import pwd
import subprocess
import sys

# The PID directory keeps its effective owner even for non-dumpable tasks.
# Never cache login mappings across sampling rounds.
users = {}


def login(uid):
    if uid not in users:
        try:
            name = pwd.getpwuid(uid).pw_name
        except KeyError:
            name = str(uid)
        if not name or not all('!' <= c <= '~' for c in name):
            name = str(uid)
        users[uid] = name.encode()
    return users[uid]


def lifetimes(pids):
    # Preserve procps rounding and lifetime semantics, separate from the
    # interval counters below. Older ps versions lack quick selection.
    times = {}
    for start in range(0, len(pids), 1024):
        batch = b','.join(pids[start:start + 1024])
        for option in ('-q', '-p'):
            result = subprocess.run(['ps', '-ww', option, batch, '-o', 'pid=,pcpu=,etimes='],
                                    stdout=subprocess.PIPE)
            if result.returncode == 0 or result.stdout:
                break
        for line in result.stdout.splitlines():
            fields = line.split()
            if len(fields) == 3 and fields[0].isdigit():
                times[fields[0]] = fields[1:]
    return times


def read(directory, name):
    with os.fdopen(os.open(name, os.O_RDONLY, dir_fd=directory), 'rb') as stream:
        return stream.read()


printable = bytes(c if 32 <= c <= 126 else 63 for c in range(256))
pids = os.fdopen(3, 'rb').read().split()
times = lifetimes(pids)
jobs = set(pids)
details = bytearray()
out = sys.stdout.buffer
for pid in os.listdir(b'/proc/'):
    if not pid.isdigit():
        continue
    try:
        # Relative opens on one descriptor cannot follow a recycled PID.
        directory = os.open(b'/proc/' + pid, os.O_DIRECTORY | os.O_PATH)
        try:
            uid = os.fstat(directory).st_uid
            comm, _, tail = read(directory, 'stat').rpartition(b') ')
            fields = tail.split()
            if not comm.startswith(pid + b' (') or len(fields) < 20:
                continue
            start, user, system = fields[19], fields[11], fields[12]
            if not (start.isdigit() and user.isdigit() and system.isdigit()):
                continue
            if pid in jobs:
                try:
                    argv = read(directory, 'cmdline')
                except OSError:
                    argv = b''
                if os.fstat(directory).st_uid != uid:
                    continue
        finally:
            os.close(directory)
    except OSError:
        continue

    owner = login(uid)
    name = comm[len(pid) + 2:].translate(printable)
    out.write(b' '.join((b'task', pid, owner, start, user, system, name)) + b'\n')
    if pid in jobs:
        cpu, elapsed = times.get(pid, (b'-', b'-'))
        details.extend(b' '.join((b'ps', pid, owner, cpu, elapsed)) + b'\n')
        details.extend(b'args ' + pid + b' ' + start + b' ' + argv.hex().encode() + b'\n')

if details:
    out.write(b'@fleetop:process\n')
    out.write(details)
