"""Metadata checks inside the offline Apple image. Emit only paths, codes and lines."""
import json
from pathlib import Path
import plistlib
import subprocess
import sys
from xml.parsers import expat


def require(condition):
    if not condition:
        raise SystemExit(2)


class Dictionary(dict):
    def __setitem__(self, key, value):
        require(key not in self)
        super().__setitem__(key, value)


def validate_xml(data):
    # plistlib alone accepts unknown elements and multiple root dictionaries.
    parser = expat.ParserCreate()
    stack = []
    values = {"dict", "array", "true", "false", "integer", "real", "string", "data", "date"}

    def start(name, attrs):
        require(len(stack) < 128)
        if not stack:
            require(name == "plist")
        else:
            parent, count = stack[-1]
            if parent == "plist":
                require(count == 0 and name == "dict")
            elif parent == "dict" and count % 2 == 0:
                require(name == "key")
            else:
                require(parent in {"dict", "array"} and name in values)
            stack[-1][1] += 1
        stack.append([name, 0])

    def end(name):
        _, count = stack.pop()
        if name == "plist":
            require(count == 1)
        if name == "dict":
            require(count % 2 == 0)

    def text(value):
        if stack and stack[-1][0] in {"plist", "dict", "array", "true", "false"}:
            require(not value.strip())

    parser.StartElementHandler = start
    parser.EndElementHandler = end
    parser.CharacterDataHandler = text
    parser.EntityDeclHandler = lambda *args: require(False)
    parser.Parse(data, True)


def read_plist(path):
    return decode_plist(path.read_bytes())


def decode_plist(data):
    if not data.startswith(b"bplist00"):
        validate_xml(data)
    obj = plistlib.loads(data, dict_type=Dictionary)
    require(isinstance(obj, dict))
    return obj


def boolean(obj, key):
    value = obj.get(key, False)
    require(type(value) is bool)
    return value


def strings(obj, key):
    values = obj.get(key, [])
    require(isinstance(values, list) and all(isinstance(v, str) for v in values))
    return any(v.strip() for v in values)


def metadata(path, obj, uses):
    if path.name == "Info.plist":
        ats = obj.get("NSAppTransportSecurity", {})
        require(isinstance(ats, dict))
        overrides = ("NSAllowsLocalNetworking", "NSAllowsArbitraryLoadsForMedia",
                     "NSAllowsArbitraryLoadsInWebContent")
        for key in overrides:
            boolean(ats, key)
        if boolean(ats, "NSAllowsArbitraryLoads") and not any(k in ats for k in overrides):
            yield "arbitrary-loads"
        key = "NSCameraUsageDescription"
        if key in obj:
            require(isinstance(obj[key], str))
            if not obj[key].strip():
                yield "camera-description"
        elif "camera-request" in uses and obj.get("CFBundlePackageType") == "APPL":
            yield "camera-description"
    elif path.suffix == ".entitlements":
        if boolean(obj, "com.apple.security.cs.disable-library-validation"):
            yield "library-validation"
    elif path.suffix == ".xcprivacy":
        domains = strings(obj, "NSPrivacyTrackingDomains")
        if boolean(obj, "NSPrivacyTracking") and not domains:
            yield "tracking-domains"
        collected = obj.get("NSPrivacyCollectedDataTypes", [])
        require(isinstance(collected, list))
        incomplete = False
        for entry in collected:
            require(isinstance(entry, dict))
            name = entry.get("NSPrivacyCollectedDataType", "")
            require(isinstance(name, str))
            purposes = strings(entry, "NSPrivacyCollectedDataTypePurposes")
            if not name.strip() or not purposes:
                incomplete = True
            for key in ("NSPrivacyCollectedDataTypeLinked", "NSPrivacyCollectedDataTypeTracking"):
                boolean(entry, key)
                if key not in entry:
                    incomplete = True
        if incomplete:
            yield "collection-details"
        entries = obj.get("NSPrivacyAccessedAPITypes", [])
        require(isinstance(entries, list))
        categories = set()
        missing = False
        for entry in entries:
            require(isinstance(entry, dict))
            category = entry.get("NSPrivacyAccessedAPIType")
            require(isinstance(category, str) and category.strip())
            categories.add(category)
            if not strings(entry, "NSPrivacyAccessedAPITypeReasons"):
                missing = True
        if missing:
            yield "missing-reasons"
        if "defaults-write" in uses and "NSPrivacyAccessedAPICategoryUserDefaults" not in categories:
            yield "defaults-declaration"


def scan():
    paths = sorted(p for p in Path(".").rglob("*") if p.is_file())
    sources = [p for p in paths if p.suffix == ".swift"]
    results = {path: [] for path in paths}
    uses = {}
    if sources:
        output = subprocess.run(["/usr/local/bin/apple-check"],
                                input=json.dumps(list(map(str, sources))).encode(),
                                capture_output=True, check=True, timeout=40)
        require(not output.stderr)
        for path, signals in zip(sources, json.loads(output.stdout), strict=True):
            for signal in signals:
                if signal["kind"] in {"camera-request", "defaults-write"}:
                    uses.setdefault(path.parent, set()).add(signal["kind"])
                else:
                    results[path].append(signal)
    for path in paths:
        if path.suffix != ".swift":
            for kind in metadata(path, read_plist(path), uses.get(path.parent, set())):
                results[path].append({"kind": kind, "line": 1})
    json.dump([{"file": str(k), "findings": v} for k, v in results.items()], sys.stdout)


if __name__ == "__main__":
    scan()
