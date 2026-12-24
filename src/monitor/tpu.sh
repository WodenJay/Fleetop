if command -v tpu-info >/dev/null; then
        collect tpu <<'TPU'
exec python3 -IB - <<'PY'
import json, math, os, re, stat, subprocess
from pathlib import Path

os.environ.update(TERM='dumb', NO_COLOR='1', COLUMNS='240', PYTHONIOENCODING='utf-8', PYTHONDONTWRITEBYTECODE='1')

def query(*args):
    result = subprocess.run(['tpu-info', *args], capture_output=True, encoding='utf-8', check=True)
    if not result.stdout.strip() and 'No TPU chips found' in result.stderr:
        raise SystemExit(0)
    return result.stdout

def number(value, scale=1):
    if type(value) in (int, float) and math.isfinite(value) and value >= 0:
        return round(value * scale)
    return '-'

chips = {}
metrics = {}
handles = {}

def chip(path, model, pids, aliases=()):
    if not re.fullmatch(r'TPU ?[a-zA-Z0-9]+', model):
        raise ValueError(model)
    owners = chips.setdefault(path, (model, set()))[1]
    for node in (path, *aliases):
        if not re.fullmatch(r'/dev/(?:accel|vfio/)[0-9]+', node) or handles.setdefault(node, owners) is not owners:
            raise ValueError(node)
    for pid in pids:
        if not str(pid).strip().isdecimal() or not 0 < int(pid) <= 4294967295:
            raise ValueError(pid)
        owners.add(int(pid))

def reading(path, duty, used, total):
    pct = '-'
    if type(duty) in (int, float) and 0 <= duty <= 100:
        # A fractional positive duty cycle must not round down to idle.
        pct = max(int(duty > 0), round(duty))
    metrics[path] = (pct, used, total)

def dashboard(data):
    match = re.fullmatch(r'\d+x(v?\d+[a-z]*)', data['topology'])
    model = 'TPU ' + match[1] if match else 'TPU unknown'
    for row in data['devices']:
        path = row['device_path']
        process = row.get('process')
        chip(path, model, [process['pid']] if process else [])
        reading(path, row.get('duty_cycle_pct'), number(row.get('memory_used_bytes'), 2**-20),
                number(row.get('memory_total_bytes'), 2**-20))

def table(text):
    section = None
    unresolved = False
    for line in re.sub(r'\x1b\[[0-9;]*m', '', text).splitlines():
        cells = [c.strip() for c in re.split('[|┃│]', line.strip().strip('|┃│'))]
        if cells[:2] == ['Chip', 'Type']:
            section = 'chips'
        elif len(cells) >= 3 and cells[2].lower().startswith('duty cycle'):
            section = 'runtime'
        elif cells[:2] == ['Chip', 'PID']:
            section = 'process'
        elif section == 'chips' and cells[0].startswith('/dev/'):
            path, model, _, pid, *detail = cells
            aliases = re.findall(r'/dev/vfio/\d+', detail[0]) if detail else []
            pids = [] if pid in ('', 'None', 'N/A', '-') else pid.split(',')
            chip(path, model.replace(' chip', ''), pids, aliases)
        elif section == 'process' and cells[0] in chips and cells[1].isdigit():
            chips[cells[0]][1].add(int(cells[1]))
        elif section == 'runtime' and len(cells) == 3:
            key, memory, duty = cells
            # VFIO group numbers, runtime IDs and TensorCore IDs are separate
            # domains. Only Gasket's device index or an explicit path joins.
            path = '/dev/accel' + key if key.isdecimal() else key
            pct = float(duty[:-1]) if re.fullmatch(r'\d+(?:\.\d+)?%', duty) else None
            if path not in chips or chips[path][0] in ('TPU v2', 'TPU v3'):
                if pct and pct <= 100:
                    unresolved = True
                continue
            pair = re.fullmatch(r'([0-9.]+) GiB\s*/\s*([0-9.]+) GiB', memory)
            used, total = [number(float(n), 1024) for n in pair.groups()] if pair else ('-', '-')
            reading(path, pct, used, total)
        elif len(cells) > 1:
            section = None
    if not chips and 'No TPU chips found' not in text:
        raise ValueError('Missing chip table')
    return unresolved

proc = Path('/proc')

def node_id(path):
    try:
        node = os.stat(path)
        if not stat.S_ISCHR(node.st_mode):
            return None
        name = Path(path).name
        if path.startswith('/dev/vfio/'):
            # tpu-info can guess a group number even when the group belongs
            # to another device. Never certify an unverified group as empty.
            group = Path('/sys/kernel/iommu_groups') / name / 'devices'
            members = list(group.iterdir())
            if len(members) != 1:
                return None
            pci = members[0]
            if (pci / 'vendor').read_text().strip() != '0x1ae0':
                return None
            if (pci / 'device').read_text().strip() not in ('0x0062', '0x0063', '0x006f', '0x0076'):
                return None
            if (pci / 'vfio-dev').exists():
                return None
        else:
            dev = (Path('/sys/class/accel') / name / 'dev').read_text().strip()
            if dev != f'{os.major(node.st_rdev)}:{os.minor(node.st_rdev)}':
                return None
        return node.st_rdev
    except OSError:
        pass

def host_visible():
    # Linux's initial PID namespace has a reserved inode number. A container
    # can read every visible fd and still miss jobs outside its namespace.
    try:
        if os.readlink(proc / 'self/ns/pid') != 'pid:[4026531836]':
            return False
        mounts = (proc / 'self/mountinfo').read_text().splitlines()
        return any(line.split()[3:5] == ['/', '/proc'] and ' - proc ' in line
                   and 'hidepid=' not in line for line in mounts)
    except OSError:
        return False

def scan(owners):
    # Keep positive evidence even if another process cannot be inspected.
    complete = host_visible()
    nodes = {}
    for path in owners:
        device = node_id(path)
        if device is not None:
            nodes[device] = path
    try:
        processes = os.listdir(proc)
    except OSError:
        return set()
    for pid in processes:
        if not pid.isdecimal():
            continue
        directory = proc / pid / 'fd'
        try:
            handles = os.listdir(directory)
        except OSError:
            complete = False
            continue
        for fd in handles:
            link = directory / fd
            try:
                target = os.readlink(link)
                if target in owners:
                    owners[target].add(int(pid))
                elif 'vfio-device' in target:
                    complete = False
                elif target.startswith('/'):
                    device = os.stat(link).st_rdev
                    if device in nodes:
                        owners[nodes[device]].add(int(pid))
            except FileNotFoundError:
                # A descriptor may close between listdir and readlink.
                continue
            except OSError:
                complete = False
    if complete and '1' in processes and len(nodes) == len(owners):
        return set(nodes.values())
    return set()

# TPU observations
try:
    output = query('dashboard', '--no-streaming', '--format', 'json')
except subprocess.CalledProcessError as error:
    if error.returncode != 2:
        raise
    output = query()
# Early versions ignore arguments and return a Rich table even on success.
unresolved = False
if output.lstrip().startswith('{'):
    dashboard(json.loads(output))
else:
    unresolved = table(output)
for path, (model, owners) in chips.items():
    print(path, model, *metrics.get(path, ('-', '-', '-')), '-', path, sep=',')
print('@fleetop:process')
visible = scan(handles) if handles else set()
for path, (_, owners) in chips.items():
    if path in visible and not unresolved:
        print('gpu', path)
    for pid in owners:
        print('job', path, pid, '-')
PY
TPU
    fi
