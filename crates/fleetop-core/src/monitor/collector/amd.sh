if command -v amd-smi >/dev/null || command -v rocm-smi >/dev/null; then
        collect amd <<'AMD'
python3 -uB - <<'PY'
import json, re, shutil, subprocess

legacy = not shutil.which("amd-smi")
tool = "rocm-smi" if legacy else "amd-smi"
failed = False

def run(*args):
    global failed
    command = [tool, *args]
    with subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
        output = proc.stdout.read(4 * 1024 * 1024)
        if proc.stdout.read(1):
            proc.kill()
            raise SystemExit(1)
        warning = proc.stderr.read(4096)
    if proc.returncode or warning:
        failed = 'denied' if b'permission denied' in (warning + output).lower() else 'failed'
    if proc.returncode and args[0] in ("list", "--showbus"):
        raise SystemExit(126 if failed == 'denied' else 1)
    return output.decode(errors="replace").strip()

def query(*args):
    global failed
    # A render group warning may precede otherwise usable JSON.
    text = run(*args, "--json")
    while text and not text.startswith(("[", "{")):
        failed = failed or 'malformed'
        text = text.partition("\n")[2].lstrip()
    try:
        rows = json.loads(text)
    except ValueError:
        failed = failed or 'malformed'
        return {}
    if legacy:
        if not isinstance(rows, dict):
            failed = failed or 'malformed'
            return {}
        devices = {}
        for key, row in rows.items():
            if key == "system":
                continue
            if not re.fullmatch(r"card[0-9]+", key) or not isinstance(row, dict):
                failed = failed or 'malformed'
                continue
            devices[int(key[4:])] = row
        return devices
    if isinstance(rows, dict):
        rows = rows.get("gpu_data", [rows])
    if not isinstance(rows, list):
        failed = failed or 'malformed'
        return {}
    devices = {}
    for row in rows:
        if not isinstance(row, dict) or not re.fullmatch(r"[0-9]+", str(row.get("gpu"))):
            failed = failed or 'malformed'
            continue
        devices[int(row["gpu"])] = row
    return devices

def field(row, section, key):
    data = row.get(section)
    return data.get(key) if isinstance(data, dict) else None

def reading(row, section, key, unit, *labels):
    if legacy:
        for label in labels:
            raw = str(row.get(label))
            if re.fullmatch(r"[0-9]{1,20}(?:\.[0-9]+)?", raw):
                value = float(raw) if "." in raw else int(raw)
                break
        else:
            return "N/A" if any(row.get(k) == "N/A" for k in labels) else "-"
    else:
        value = field(row, section, key)
    if isinstance(value, dict):
        if value.get("unit") != unit:
            return "-"
        value = value.get("value")
    if unit != "B" and value in ("N/A", "Not Supported"):
        return "N/A"
    if type(value) in (int, float) and 0 <= value < 2**64:
        if legacy and unit == "MB":
            return int(value) // 1048576
        if unit == "%" and value > 100:
            return "-"
        if unit == "%" and 0 < value < 1:
            return 1
        return value if unit == "W" else int(value)
    return "-"

inventory = query("--showbus", "--showproductname") if legacy else query("list")
if not inventory:
    raise SystemExit(65 if failed else 0)
static = inventory if legacy else query("static", "--asic", "--bus")

# A partition can have its own UUID and PCI function. Preserve real PCI
# functions (including independent dies) unless partitioning is reported.
addresses = {}
partitions = {}
slots = {}
for gpu, device in inventory.items():
    info = static.get(gpu, {})
    for address in (device.get("PCI Bus" if legacy else "bdf"), field(info, "bus", "bdf")):
        if re.fullmatch(r"[0-9a-fA-F]{4,8}:[0-9a-fA-F]{2}:[0-9a-fA-F]{2}\.[0-7]", str(address)):
            addresses[gpu] = address.lower()
            break
    else:
        addresses[gpu] = str(gpu)
    part = str(device.get("partition_id", field(info, "partition", "partition_id")))
    partitions[gpu] = int(part) if part.isdecimal() else None
    slots.setdefault(addresses[gpu].split(".")[0], []).append(gpu)

# Probing can wake a GPU. Zero alone does not distinguish SPX from a primary partition.
metadata = static
if any(len(ids) > 1 and not any(partitions[i] for i in ids) for ids in slots.values()):
    metadata = query("--showcomputepartition") if legacy else query("static", "--partition")

groups = {}
for slot, ids in slots.items():
    modes = [metadata.get(i, {}).get("Compute Partition") if legacy else
             field(metadata.get(i, {}), "partition", "accelerator_partition") for i in ids]
    if any(partitions[i] for i in ids) or any(m in ("DPX", "TPX", "QPX", "CPX") for m in modes):
        groups[slot] = ids
    else:
        for i in ids:
            groups.setdefault(addresses[i], []).append(i)

inventory_error, failed = failed, False
metrics = (query("--showuse", "--showmeminfo", "vram", "--showtemp", "--showpower") if legacy
           else query("metric", "--usage", "--mem-usage", "--temperature", "--power"))
conditions = []
local = {}
for physical, members in groups.items():
    gpu = min(members, key=lambda i: (partitions[i] != 0, addresses[i], i))
    for member in members:
        local[member] = gpu
    info = static.get(gpu, {})
    model = info.get("Card Series") if legacy else field(info, "asic", "market_name")
    model = " ".join(str(model or "-").replace(",", " ").split())
    metric = metrics.get(gpu, {})
    activity = [reading(metrics.get(i, {}), "usage", "gfx_activity", "%", "GPU use (%)") for i in members]
    usage = max((v for v in activity if isinstance(v, int)), default=0)
    if usage == 0 and ("-" in activity or "N/A" in activity or partitions[gpu]):
        usage = "N/A" if all(v == "N/A" for v in activity) else "-"
    # Primary socket readings can overlap the secondary partition readings.
    if partitions[gpu]:
        metric = {}
    used = reading(metric, "mem_usage", "used_vram", "MB", "VRAM Total Used Memory (B)")
    total = reading(metric, "mem_usage", "total_vram", "MB", "VRAM Total Memory (B)")
    print(gpu, model, usage, used, total, "-", physical, sep=",")
    temp = reading(metric, "temperature", "hotspot", "C",
                   "Temperature (Sensor junction) (C)", "Temperature (Sensor edge) (C)")
    power = reading(metric, "power", "socket_power", "W",
                    "Current Socket Graphics Package Power (W)", "Average Graphics Package Power (W)")
    conditions.append((gpu, temp, power))

def job(gpu, pid, size="-"):
    global failed
    if gpu not in local or not re.fullmatch(r"[1-9][0-9]{0,9}", pid) or int(pid) >= 2**32:
        failed = failed or 'malformed'
        return
    print("job", local[gpu], pid, size // 1048576 if size != "-" else "-")

print("@fleetop:conditions")
if inventory_error:
    print("inventory-failed", inventory_error)
if failed:
    print("query-failed", failed)
for row in conditions:
    print(*row, sep=",")

# Neither KFD list proves complete visibility. Only emit positive evidence.
failed = False
print("@fleetop:process")
if legacy:
    links = run("--showpidgpus")
    remaining = 0
    for line in links.splitlines():
        header = re.fullmatch(r"PID ([0-9]+) is using ([0-9]+) DRM device\(s\):?", line.strip())
        if header:
            if remaining:
                failed = failed or 'malformed'
            pid, count = header.groups()
            remaining = int(count)
        elif remaining and re.fullmatch(r"[0-9 \t]+", line):
            for index in line.split():
                if not remaining:
                    failed = failed or 'malformed'
                    break
                job(int(index), pid)
                remaining -= 1
        elif line.startswith("PID ") or "Unable to get list of KFD PIDs" in line:
            failed = failed or 'malformed'
    if remaining:
        failed = failed or 'malformed'
else:
    processes = query("process")
    for gpu in inventory:
        row = processes.get(gpu, {})
        entries = row.get("process_list", row.get("values", [row]))
        if not isinstance(entries, list):
            failed = failed or 'malformed'
            continue
        for entry in entries:
            info = entry.get("process_info") if isinstance(entry, dict) else None
            if isinstance(info, dict):
                job(gpu, str(info.get("pid")), reading(info, "memory_usage", "vram_mem", "B"))
            elif info == "Permission denied":
                failed = 'denied'
            elif info not in ("No running processes detected", "Not Found"):
                failed = failed or 'malformed'
if failed:
    print("query-failed", failed)
PY
AMD
    else
        absent amd
    fi
