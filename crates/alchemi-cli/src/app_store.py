"""Static iOS artifact reader. Embedded after the trusted Apple plist decoder."""
import hashlib
import os
import resource
import stat
import struct
import unicodedata
import zipfile

MB = 1024 * 1024
INFO = "Info.plist"
PRIVACY = "PrivacyInfo.xcprivacy"
CATEGORIES = {
    "ActiveKeyboards": "active-keyboards",
    "DiskSpace": "disk-space",
    "FileTimestamp": "file-timestamp",
    "SystemBootTime": "system-boot-time",
    "UserDefaults": "user-defaults",
}
KEYS = {
    "camera": "NSCameraUsageDescription",
    "microphone": "NSMicrophoneUsageDescription",
    "photos": "NSPhotoLibraryUsageDescription",
    "photos-add": "NSPhotoLibraryAddUsageDescription",
    "location": "NSLocationWhenInUseUsageDescription",
    "location-always": "NSLocationAlwaysAndWhenInUseUsageDescription",
    "contacts": "NSContactsUsageDescription",
    "tracking": "NSUserTrackingUsageDescription",
}


def component(name):
    require(name and name not in {".", ".."} and not any(
        c in name for c in "/\\:\x00") and len(name.encode()) <= 255)


def regular(path, parent, maximum):
    fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW, dir_fd=parent)
    with os.fdopen(fd, "rb") as stream:
        props = os.fstat(fd)
        require(stat.S_ISREG(props.st_mode) and 0 < props.st_size <= maximum)
        value = stream.read(maximum + 1)
        require(len(value) == props.st_size)
        return value


def archive_reader(archive):
    entries = archive.infolist()
    require(0 < len(entries) <= 16384)
    unique, apps = set(), set()
    for entry in entries:
        name = entry.filename
        require(name == entry.orig_filename and len(name) <= 4096)
        mode = stat.S_IFMT(entry.external_attr >> 16)
        require(mode in {0, stat.S_IFDIR if entry.is_dir() else stat.S_IFREG})
        require(not entry.flag_bits & 1)
        parts = name.removesuffix("/").split("/")
        for part in parts:
            component(part)
        key = unicodedata.normalize("NFC", "/".join(parts)).casefold()
        require(key not in unique)
        unique.add(key)
        if len(parts) >= 2 and parts[0] == "Payload" and parts[1].endswith(".app"):
            apps.add(parts[1])
    require(len(apps) == 1)
    prefix = "Payload/" + apps.pop() + "/"

    def read(name, maximum):
        item = archive.getinfo(prefix + name)
        require(0 < item.file_size <= maximum and item.compress_type in {
            zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED})
        with archive.open(item) as stream:
            data = stream.read(maximum + 1)
            require(len(data) == item.file_size)
            return data

    return read, prefix + PRIVACY in archive.namelist()


def signature(blob):
    # Structural evidence only. No certificate, CMS or code hash verification.
    magic, size, count = struct.unpack_from(">III", blob)
    require(magic == 0xFADE0CC0 and 1 <= count <= 64 and 12 + count * 8 <= size <= len(blob))
    slots = {}
    ranges = []
    for i in range(count):
        slot, start = struct.unpack_from(">II", blob, 12 + i * 8)
        kind, length = struct.unpack_from(">II", blob, start)
        require(slot not in slots and start >= 12 + count * 8 and 8 <= length <= size - start)
        require(all(start >= end or start + length <= begin for begin, end in ranges))
        ranges.append((start, start + length))
        slots[slot] = kind, blob[start+8:start+length]
    require(slots[0][0] == 0xFADE0C02)
    flags = struct.unpack_from(">I", slots[0][1], 4)[0]
    entitlements = {}
    # A DER-only claim cannot be compared by this XML reader.
    require(7 not in slots or 5 in slots)
    if 5 in slots:
        kind, xml = slots[5]
        require(kind == 0xFADE7171 and len(xml) <= 2 * MB)
        entitlements = decode_plist(xml)
    cms = slots.get(0x10000)
    if flags & 2:
        return "ad-hoc", entitlements
    require(cms and cms[0] == 0xFADE0B01 and cms[1])
    return "embedded", entitlements


def executable(data):
    # Support thin arm64 device executables. Reject simulator and library inputs.
    magic, cpu, _, kind, count, size = struct.unpack_from("<6I", data)
    require(magic == 0xFEEDFACF and cpu == 0x0100000C and kind == 2)
    require(1 <= count <= 4096 and 32 + size <= len(data))
    offset, platform, main, signed, text_size = 32, None, None, None, None
    for _ in range(count):
        cmd, length = struct.unpack_from("<II", data, offset)
        require(8 <= length <= 32 + size - offset and length % 8 == 0)
        if cmd == 0x19:  # LC_SEGMENT_64
            require(length >= 72)
            segment, _, _, start, span, _, protection, sections, _ = struct.unpack_from(
                "<16s4Q4I", data, offset + 8)
            require(length == 72 + 80 * sections and start + span <= len(data))
            if segment.rstrip(b"\0") == b"__TEXT":
                require(text_size is None and start == 0 and protection & 4)
                text_size = span
        if cmd == 0x32:  # LC_BUILD_VERSION
            require(platform is None and length >= 24)
            platform = struct.unpack_from("<I", data, offset + 8)[0]
        if cmd == 0x80000028:  # LC_MAIN
            require(main is None and length == 24)
            main = struct.unpack_from("<Q", data, offset + 8)[0]
        if cmd == 0x1D:  # LC_CODE_SIGNATURE
            require(signed is None and length == 16)
            start, length_blob = struct.unpack_from("<II", data, offset + 8)
            require(start >= 32 + size and length_blob <= 8 * MB and start + length_blob == len(data))
            signed = signature(data[start:])
            data = data[:start]
        offset += length
    require(offset == 32 + size and platform == 2 and main is not None and text_size is not None)
    require(offset <= main < text_size <= len(data))
    detected = set()
    if b"AVCaptureDevice\0" in data and b"requestAccessForMediaType:completionHandler:\0" in data:
        if b"AVMediaTypeVideo\0" in data:
            detected.add("camera")
        if b"AVMediaTypeAudio\0" in data:
            detected.add("microphone")
    if b"CLLocationManager\0" in data:
        if b"requestWhenInUseAuthorization\0" in data:
            detected.add("location")
        if b"requestAlwaysAuthorization\0" in data:
            detected.update(["location", "location-always"])
    if b"ATTrackingManager\0" in data and b"requestTrackingAuthorizationWithCompletionHandler:\0" in data:
        detected.add("tracking")
    references = {
        "user-defaults": b"NSUserDefaults\0" in data and b"standardUserDefaults\0" in data,
        "active-keyboards": b"UITextInputMode\0" in data and b"activeInputModes\0" in data,
        "disk-space": b"NSURLVolumeAvailableCapacityKey\0" in data,
        "file-timestamp": b"NSURLContentModificationDateKey\0" in data,
        "system-boot-time": b"NSProcessInfo\0" in data and b"systemUptime\0" in data,
    }
    return signed or ("unsigned", {}), sorted(detected), sorted(k for k in references if references[k])


def inspect_app(read, manifest):
    digest = hashlib.sha256()

    def load(name, limit):
        raw = read(name, limit)
        digest.update(hashlib.sha256(raw).digest())
        return raw

    info = decode_plist(load(INFO, 2 * MB))
    require(info.get("CFBundlePackageType") == "APPL")
    name = info["CFBundleExecutable"]
    component(name)
    require(name not in {INFO, PRIVACY})
    identifier = info["CFBundleIdentifier"]
    require(isinstance(identifier, str) and identifier.strip())
    (state, entitlements), detected, references = executable(load(name, 128 * MB))
    signals = set(metadata(Path(INFO), info, set())) - {"camera-description"}
    described, blank = [], []
    for usage, key in KEYS.items():
        if key in info:
            value = info[key]
            require(isinstance(value, str))
            if value.strip() and "$(" not in value and "${" not in value:
                described.append(usage)
            else:
                blank.append(usage)
    declared = set()
    if manifest:
        privacy = decode_plist(load(PRIVACY, 2 * MB))
        signals.update(metadata(Path(PRIVACY), privacy, set()))
        for entry in privacy.get("NSPrivacyAccessedAPITypes", []):
            value = entry["NSPrivacyAccessedAPIType"]
            prefix = "NSPrivacyAccessedAPICategory"
            require(value.startswith(prefix) and value[len(prefix):] in CATEGORIES)
            key = CATEGORIES[value[len(prefix):]]
            require(key not in declared)
            declared.add(key)
    if boolean(entitlements, "get-task-allow"):
        signals.add("debug")
    app_id = entitlements.get("application-identifier", "")
    require(isinstance(app_id, str))
    prefix, _, suffix = app_id.partition(".")
    if state == "embedded" and (not prefix or suffix != identifier or "*" in app_id):
        signals.add("identifier")
    return dict(version=1, digest=digest.hexdigest(), signature=state, manifest=manifest,
                detected=detected, references=references, declared=sorted(declared), described=sorted(described),
                blank=sorted(blank), signals=sorted(signals))


def inspect_path(path):
    if path.endswith(".ipa"):
        fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW)
        with os.fdopen(fd, "rb") as stream:
            props = os.fstat(fd)
            require(stat.S_ISREG(props.st_mode) and 0 < props.st_size <= 512 * MB)
            # Bound the central directory before zipfile materializes any entries.
            # Only ordinary single-volume IPA archives are supported.
            stream.seek(-min(props.st_size, 65557), os.SEEK_END)
            tail = stream.read()
            index = tail.rfind(b"PK\x05\x06")
            require(index >= 0)
            disk, start, here, total, size, offset, comment = struct.unpack_from("<4H2IH", tail, index + 4)
            require(disk == start == 0 and here == total and total <= 16384 and size <= 4 * MB)
            require(offset + size + 22 + comment == props.st_size and index + 22 + comment == len(tail))
            if index >= 20:
                require(tail[index - 20:index - 16] != b"PK\x06\x07")
            with zipfile.ZipFile(stream) as archive:
                require(len(archive.infolist()) == total)
                return inspect_app(*archive_reader(archive))
    require(path.endswith(".app"))
    parent = os.open(path, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        try:
            os.stat(PRIVACY, dir_fd=parent, follow_symlinks=False)
            manifest = True
        except FileNotFoundError:
            manifest = False
        return inspect_app(lambda name, limit: regular(name, parent, limit), manifest)
    finally:
        os.close(parent)


resource.setrlimit(resource.RLIMIT_CPU, (15, 15))
if sys.platform == "linux":
    resource.setrlimit(resource.RLIMIT_AS, (768 * MB, 768 * MB))
result = inspect_path(sys.argv[1])
require(result == inspect_path(sys.argv[1]))
json.dump(result, sys.stdout)
