"""Write inert parser fixtures into a new directory. No executable code or credentials."""
from pathlib import Path
import plistlib
from struct import pack
import sys
import zipfile


def record(magic, payload):
    return pack(">II", magic, len(payload) + 8) + payload


def sample_signature(bad):
    # These are dummy metadata records, not a valid signature or certificate.
    claims = {"application-identifier": "TEST.org.example." + ("other" if bad else "PRIVATE"),
              "get-task-allow": bad}
    records = [(0, record(0xFADE0C02, bytes(48))),
               (5, record(0xFADE7171, plistlib.dumps(claims))),
               (0x10000, record(0xFADE0B01, b"dummy"))]
    table, bodies = b"", b""
    for slot, data in records:
        table += pack(">II", slot, 12 + len(records) * 8 + len(bodies))
        bodies += data
    return record(0xFADE0CC0, pack(">I", len(records)) + table + bodies)


def executable(signature, platform=2, extra=b""):
    markers = (b"AVCaptureDevice\0AVMediaTypeVideo\0requestAccessForMediaType:completionHandler:\0"
               b"NSUserDefaults\0standardUserDefaults\0PRIVATE\0")
    markers += extra
    entry = 32 + 72 + 24 + 24 + (16 if signature else 0)
    cmds = pack("<II16s4Q4I", 0x19, 72, b"__TEXT", 0, entry+len(markers), 0, entry+len(markers), 5, 5, 0, 0)
    cmds += pack("<6I", 0x32, 24, platform, 0, 0, 0) + pack("<IIQQ", 0x80000028, 24, entry, 0)
    if signature:
        cmds += pack("<4I", 0x1D, 16, 32 + len(cmds) + 16 + len(markers), len(signature))
    return pack("<8I", 0xFEEDFACF, 0x0100000C, 0, 2, 3 + bool(signature), len(cmds), 0, 0) + cmds + markers + signature


def files(name, code, info, privacy=None):
    app = root / (name + ".app")
    app.mkdir()
    (app / "Probe").write_bytes(code)
    (app / "Info.plist").write_bytes(plistlib.dumps(info, fmt=plistlib.FMT_BINARY))
    if privacy is not None:
        (app / "PrivacyInfo.xcprivacy").write_bytes(plistlib.dumps(privacy))
    return app


def package(app, name, extra=None):
    with zipfile.ZipFile(root / (name + ".ipa"), "x", zipfile.ZIP_DEFLATED) as archive:
        for path in sorted(app.iterdir()):
            archive.write(path, "Payload/Probe.app/" + path.name)
        if extra:
            archive.writestr(extra, b"PRIVATE")


root = Path(sys.argv[1])
root.mkdir()
base = dict(CFBundlePackageType="APPL", CFBundleExecutable="Probe", CFBundleIdentifier="org.example.PRIVATE")
manifest = {"NSPrivacyAccessedAPITypes": [{
    "NSPrivacyAccessedAPIType": "NSPrivacyAccessedAPICategoryUserDefaults",
    "NSPrivacyAccessedAPITypeReasons": ["CA92.1"],
}]}
bare = files("Missing", executable(b""), base)
package(bare, "Missing")
control = files("Control", executable(sample_signature(False)),
                dict(base, NSCameraUsageDescription="PRIVATE purpose"), manifest)
package(control, "Control")
bad = files("Seeded", executable(sample_signature(True)),
            dict(base, NSCameraUsageDescription=" ", NSAppTransportSecurity={"NSAllowsArbitraryLoads": True}),
            {"NSPrivacyTracking": True, "NSPrivacyAccessedAPITypes": [
                {"NSPrivacyAccessedAPIType": "NSPrivacyAccessedAPICategoryFileTimestamp",
                 "NSPrivacyAccessedAPITypeReasons": []}]})
package(bad, "Seeded")
package(control, "Duplicate", "Payload/Probe.app/info.plist")
package(control, "Ambiguous", "Payload/Other.app/Info.plist")
package(control, "Traversal", "../escape")
files("Simulator", executable(b"", 7), base)
files("Truncated", executable(sample_signature(False))[:-1], base)
files("Escaped", executable(b""), dict(base, CFBundleExecutable="../Probe"))
files("More", executable(b"", extra=(
    b"AVMediaTypeAudio\0CLLocationManager\0requestAlwaysAuthorization\0"
    b"ATTrackingManager\0requestTrackingAuthorizationWithCompletionHandler:\0"
    b"UITextInputMode\0activeInputModes\0NSURLVolumeAvailableCapacityKey\0"
    b"NSURLContentModificationDateKey\0NSProcessInfo\0systemUptime\0")),
    dict(base, NSMicrophoneUsageDescription="PRIVATE"), manifest)
