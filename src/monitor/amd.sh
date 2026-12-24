if command -v amd-smi >/dev/null; then
        collect amd <<'AMD'
python3 -B - <<'PY'
import json, re, subprocess

failed = False

def query(*args):
    global failed
    command = ["amd-smi", *args, "--json"]
    with subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
        output = proc.stdout.read(4 * 1024 * 1024)
        if proc.stdout.read(1):
            proc.kill()
            raise SystemExit(1)
        warning = proc.stderr.read(1)
    if proc.returncode and args[0] == "list":
        raise SystemExit(1)
    if proc.returncode or warning:
        failed = True
    # A render group warning may precede otherwise usable JSON.
    text = output.decode(errors="replace").strip()
    while text and not text.startswith(("[", "{")):
        failed = True
        text = text.partition("\n")[2].lstrip()
    try:
        rows = json.loads(text)
    except ValueError:
        failed = True
        return {}
    if isinstance(rows, dict):
        rows = rows.get("gpu_data", [rows])
    if not isinstance(rows, list):
        failed = True
        return {}
    devices = {}
    for row in rows:
        if not isinstance(row, dict) or not re.fullmatch(r"[0-9]+", str(row.get("gpu"))):
            failed = True
            continue
        devices[int(row["gpu"])] = row
    return devices

def field(row, section, key):
    data = row.get(section)
    return data.get(key) if isinstance(data, dict) else None

def reading(row, section, key, unit):
    value = field(row, section, key)
    if isinstance(value, dict):
        if value.get("unit") != unit:
            return "-"
        value = value.get("value")
    if type(value) in (int, float) and 0 <= value < 2**64:
        if unit == "%" and value > 100:
            return "-"
        if unit == "%" and 0 < value < 1:
            return 1
        return value if unit == "W" else int(value)
    return "-"

inventory = query("list")
if not inventory:
    raise SystemExit(int(failed))
static = query("static", "--asic", "--bus")
metrics = query("metric", "--usage", "--mem-usage", "--temperature", "--power")
processes = query("process")

# A partition can have its own UUID and PCI function. Preserve real PCI
# functions (including independent dies) unless partitioning is reported.
addresses = {}
partitions = {}
slots = {}
for gpu, device in inventory.items():
    info = static.get(gpu, {})
    for address in (device.get("bdf"), field(info, "bus", "bdf")):
        if re.fullmatch(r"[0-9a-fA-F]{4,8}:[0-9a-fA-F]{2}:[0-9a-fA-F]{2}\.[0-7]", str(address)):
            addresses[gpu] = address.lower()
            break
    else:
        addresses[gpu] = str(gpu)
    part = str(device.get("partition_id", field(info, "partition", "partition_id")))
    partitions[gpu] = int(part) if part.isdecimal() else None
    slots.setdefault(addresses[gpu].split(".")[0], []).append(gpu)

# Reading partition registers can wake a GPU. Only probe ambiguous siblings
# on older drivers that don't supply the partition IDs in `list`.
metadata = static
if any(len(ids) > 1 and all(partitions[i] is None for i in ids) for ids in slots.values()):
    metadata = query("static", "--partition")

groups = {}
for slot, ids in slots.items():
    modes = [field(metadata.get(i, {}), "partition", "accelerator_partition") for i in ids]
    if any(partitions[i] for i in ids) or any(m in ("DPX", "TPX", "QPX", "CPX") for m in modes):
        groups[slot] = ids
    else:
        for i in ids:
            groups.setdefault(addresses[i], []).append(i)

conditions = []
local = {}
for physical, members in groups.items():
    gpu = min(members, key=lambda i: (partitions[i] != 0, addresses[i], i))
    for member in members:
        local[member] = gpu
    model = field(static.get(gpu, {}), "asic", "market_name") or "-"
    model = " ".join(str(model).replace(",", " ").split())
    metric = metrics.get(gpu, {})
    activity = [reading(metrics.get(i, {}), "usage", "gfx_activity", "%") for i in members]
    usage = max((v for v in activity if v != "-"), default=0)
    if usage == 0 and ("-" in activity or partitions[gpu]):
        usage = "-"
    # Primary socket readings can overlap the secondary partition readings.
    if partitions[gpu]:
        metric = {}
    used = reading(metric, "mem_usage", "used_vram", "MB")
    total = reading(metric, "mem_usage", "total_vram", "MB")
    print(gpu, model, usage, used, total, "-", physical, sep=",")
    temp = reading(metric, "temperature", "hotspot", "C")
    power = reading(metric, "power", "socket_power", "W")
    conditions.append((gpu, temp, power))

# AMD SMI can return a successful empty KFD list on driver failure.
# Only emit positive evidence; never certify an empty device with `gpu`.
print("@fleetop:process")
for gpu in inventory:
    row = processes.get(gpu, {})
    entries = row.get("process_list", row.get("values", [row]))
    if not isinstance(entries, list):
        failed = True
        continue
    for entry in entries:
        info = entry.get("process_info") if isinstance(entry, dict) else None
        if isinstance(info, str) and info in ("No running processes detected", "Not Found"):
            continue
        pid = str(info.get("pid")) if isinstance(info, dict) else ""
        if not re.fullmatch(r"[1-9][0-9]{0,9}", pid) or int(pid) >= 2**32:
            failed = True
            continue
        size = reading(info, "memory_usage", "vram_mem", "B")
        print("job", local[gpu], pid, size // 1048576 if size != "-" else "-")
if failed:
    print("query-failed")
print("@fleetop:conditions")
for row in conditions:
    print(*row, sep=",")
PY
AMD
    fi
