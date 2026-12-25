# Avoid a Python startup and per-function sysfs reads on ordinary Servers.
    tpu_candidate() {
        command -v python3 >/dev/null || return 1
        if [ -r /proc/bus/pci/devices ]; then
            grep -qsE '^[[:xdigit:]]+[[:space:]]+1ae000(27|5e|62|63|6f|76)[[:space:]]' /proc/bus/pci/devices
        else
            grep -qsxE '0x00(27|5e|62|63|6f|76)' /sys/bus/pci/devices/*/device
        fi
    }
    if command -v tpu-info >/dev/null || tpu_candidate; then
        collect tpu <<'TPU'
exec python3 -uIB - <<'PY'
import json, math, os, re, shutil, stat, subprocess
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

inventory = {}
canonical = {}
chips = {}
metrics = {}
physical = {}
incomplete = set()
node_owners = {}
vfio_owners = {}

def chip(path, model, pids):
    if not re.fullmatch(r'TPU ?[a-zA-Z0-9]+', model):
        raise ValueError(model)
    if not re.fullmatch(r'/dev/(?:accel|vfio/)[0-9]+', path):
        raise ValueError(path)
    key = canonical.get(path, path)
    owners = chips.setdefault(key, inventory.get(key, (model, set())))[1]
    for pid in pids:
        if not str(pid).strip().isdecimal() or not 0 < int(pid) <= 4294967295:
            raise ValueError(pid)
        owners.add(int(pid))
    return key

def reading(path, duty, used, total):
    pct = '-'
    if type(duty) in (int, float) and 0 <= duty <= 100:
        # A fractional positive duty cycle must not round down to idle.
        pct = max(int(duty > 0), round(duty))
    if path in metrics or chips[path][0] in ('TPU v2', 'TPU v3'):
        # Per-core memory need not be a disjoint share of chip HBM.
        previous = metrics.get(path, ('-',))[0]
        pct = max((p for p in (pct, previous) if p != '-'), default='-')
        used = total = '-'
    metrics[path] = (pct, used, total)

def dashboard(data):
    match = re.fullmatch(r'\d+x(v?\d+[a-z]*)', data['topology'])
    model = 'TPU ' + match[1] if match else 'TPU unknown'
    matching = {key: info for key, info in inventory.items()
                if info[0].replace(' ', '') == model.replace(' ', '')}
    unresolved = False
    for row in data['devices']:
        path = row['device_path']
        # Dashboard paths can be guessed VFIO groups or individual v2/v3 cores.
        # Unmatched rows cannot identify a chip, its readings or its owners.
        if canonical.get(path) not in matching and (path.startswith('/dev/vfio/') or model in ('TPU v2', 'TPU v3')):
            unresolved = True
            continue
        process = row.get('process')
        key = chip(path, model, [process['pid']] if process else [])
        reading(key, row.get('duty_cycle_pct'), number(row.get('memory_used_bytes'), 2**-20),
                number(row.get('memory_total_bytes'), 2**-20))
    if unresolved:
        chips.update(matching)
        if not chips:
            raise ValueError('Unresolved TPU inventory')
    return unresolved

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
            path, model, count, pid, *detail = cells
            nodes = {path, *re.findall(r'/dev/(?:accel|vfio/)\d+', ' '.join(detail))}
            pids = [] if pid in ('', 'None', 'N/A', '-') else pid.split(',')
            key = chip(path, model.replace(' chip', ''), pids)
            if str(len(nodes)) != count or any(canonical.get(node) != key for node in nodes):
                incomplete.add(physical.get(key, key))
        elif section == 'process' and len(cells) >= 2 and cells[1].isdigit():
            key = canonical.get(cells[0], cells[0])
            if key in chips:
                chips[key][1].add(int(cells[1]))
            else:
                unresolved = True
        elif section == 'runtime' and len(cells) == 3:
            key, memory, duty = cells
            # VFIO group numbers, runtime IDs and TensorCore IDs are separate
            # domains. Only Gasket's device index or an explicit path joins.
            path = '/dev/accel' + key if key.isdecimal() else key
            path = canonical.get(path, path)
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

def character_device(path, entry):
    try:
        node = os.stat(path)
        dev = (entry / 'dev').read_text().strip()
    except OSError:
        return None
    if stat.S_ISCHR(node.st_mode) and dev == f'{os.major(node.st_rdev)}:{os.minor(node.st_rdev)}':
        return node.st_rdev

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

def scan():
    # Keep positive evidence even if another process cannot be inspected.
    complete = host_visible()
    try:
        processes = os.listdir(proc)
    except OSError:
        return False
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
                if target.endswith('[vfio-device]'):
                    # A device FD can outlive the group FD that created it.
                    try:
                        info = (directory.parent / 'fdinfo' / fd).read_text()
                        match = re.search(r'^vfio-device-syspath:\s*(.+)$', info, re.M)
                        device = Path(match[1]).resolve(strict=True) if match else None
                    except (OSError, RuntimeError):
                        device = None
                    if device in vfio_owners:
                        vfio_owners[device].add(int(pid))
                    elif not device:
                        complete = False
                elif target.startswith('/'):
                    node = os.stat(link)
                    if stat.S_ISCHR(node.st_mode) and node.st_rdev in node_owners:
                        node_owners[node.st_rdev].add(int(pid))
            except FileNotFoundError:
                # Only a closed descriptor can safely disappear during the scan.
                if link.is_symlink():
                    complete = False
            except OSError:
                complete = False
    return complete and '1' in processes and len(node_owners) == len(canonical)

sysfs = Path('/sys')
models = {('0x0027', '0x004e'): 'TPU v2', ('0x0027', '0x004f'): 'TPU v3',
          ('0x0063', '0x00af'): 'TPU v5e', ('0x0062', '0x00ad'): 'TPU v5p',
          ('0x006f', '0x00d1'): 'TPU v6e', ('0x0076', '0x00f2'): 'TPU7x'}

def pci_model(pci):
    if (pci / 'vendor').read_text().strip() != '0x1ae0':
        return None
    device = (pci / 'device').read_text().strip()
    if device == '0x005e':
        return 'TPU v4'
    if (pci / 'subsystem_vendor').read_text().strip() == '0x1ae0':
        return models.get((device, (pci / 'subsystem_device').read_text().strip()))

def function_nodes(pci, functions, owners):
    device = pci.resolve(strict=True)
    if not (pci / 'driver').is_symlink() or (pci / 'driver').resolve(strict=True).name != 'vfio-pci':
        for entry in (sysfs / 'class/accel').glob('accel[0-9]*'):
            if device in entry.resolve(strict=True).parents:
                yield '/dev/' + entry.name, entry
        return

    vfio_owners[device] = owners
    # A cdev names one function even when the group also contains other hardware.
    try:
        entries = list((pci / 'vfio-dev').iterdir())
    except FileNotFoundError:
        entries = []
    for entry in entries:
        try:
            (entry / 'dev').stat()
        except FileNotFoundError:
            continue  # Kernels without CONFIG_VFIO_DEVICE_CDEV also expose vfio-dev.
        yield '/dev/vfio/devices/' + entry.name, entry
    group = (pci / 'iommu_group').resolve(strict=True)
    members = {m.resolve(strict=True) for m in (group / 'devices').iterdir()}
    if (group.name.isdecimal() and group.parent == (sysfs / 'kernel/iommu_groups').resolve(strict=True)
            and device in members and members <= {f.resolve(strict=True) for f in functions}):
        yield '/dev/vfio/' + group.name, sysfs / 'class/vfio' / group.name
    else:
        incomplete.add(pci.stem)

def native():
    slots = {}
    for pci in sorted((sysfs / 'bus/pci/devices').glob('*.*')):
        try:
            model = pci_model(pci)
        except OSError:
            incomplete.add(pci.stem)
            continue
        if model:
            slots.setdefault(pci.stem, (model, []))[1].append(pci)
    for slot, (model, functions) in slots.items():
        owners = set()
        nodes = set()
        for pci in functions:
            mapped = False
            try:
                for path, entry in function_nodes(pci, functions, owners):
                    device = character_device(path, entry)
                    if device is None:
                        incomplete.add(slot)
                        continue
                    node_owners[device] = owners
                    nodes.add(path)
                    mapped = True
            except (OSError, RuntimeError):
                incomplete.add(slot)
            if not mapped:
                incomplete.add(slot)
        path = min(nodes, default=slot)
        physical[path] = slot
        inventory[path] = (model, owners)
        for node in nodes:
            canonical[node] = path

# TPU observations
native()
unresolved = False
if shutil.which('tpu-info'):
    try:
        output = query('dashboard', '--no-streaming', '--format', 'json')
    except subprocess.CalledProcessError as error:
        if error.returncode != 2:
            raise SystemExit(126 if 'permission denied' in error.stderr.lower() else 1)
        output = query()
    # Early versions ignore arguments and return a Rich table even on success.
    if output.lstrip().startswith('{'):
        unresolved = dashboard(json.loads(output))
    else:
        unresolved = table(output)
else:
    chips = inventory
for path, (model, owners) in chips.items():
    print(path, model, *metrics.get(path, ('-', '-', '-')), '-', physical.get(path, path), sep=',')
print('@fleetop:process')
visible = scan() if node_owners or vfio_owners else False
for path, (_, owners) in chips.items():
    if visible and path in canonical and physical[path] not in incomplete and not unresolved:
        print('gpu', path)
    for pid in owners:
        print('job', path, pid, '-')
PY
TPU
    else
        absent tpu
    fi
