"""Put a verified Alchemi release into the image of a project's virtual machine.

This reads and writes files only. It starts no container, runs nothing from an
image and needs no network. The same release and the same base always give the
same image, so anybody can repeat a build and compare its digest."""

import argparse
import gzip
import hashlib
import io
import json
from pathlib import Path
from posixpath import normpath
import re
import sys
import tarfile
import tempfile
from urllib.parse import quote

PROGRAM = "usr/local/bin/alchemi"
LICENSES = "usr/share/licenses/alchemi/"
TARGETS = {"x86_64-unknown-linux-musl": ("amd64", 62), "aarch64-unknown-linux-musl": ("arm64", 183)}
MANIFESTS = {"application/vnd.oci.image.manifest.v1+json": "application/vnd.oci.image.layer.v1.tar",
             "application/vnd.docker.distribution.manifest.v2+json": "application/vnd.docker.image.rootfs.diff.tar"}
INDEXES = ("application/vnd.oci.image.index.v1+json", "application/vnd.docker.distribution.manifest.list.v2+json")
# What names the packages of an image. Everything else in there is only counted.
OS_RELEASE = ("etc/os-release", "usr/lib/os-release")
APK = ("lib/apk/db/installed", "usr/lib/apk/db/installed")
TEXTS = re.compile(r"|".join(map(re.escape, OS_RELEASE + APK)) + r"|var/lib/dpkg/(status|status\.d/[^/]+|info/[^/]+\.list)"
                   r"|(.*/)?node_modules/(@[^/]+/)?[^/]+/package\.json|(.*/)?[^/]+\.dist-info/(METADATA|RECORD)")


class Refused(Exception):
    """The input can't be what the operator expects."""


def require(condition, message):
    if not condition:
        raise Refused(message)


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


def encode(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


class Release:
    """The archive and the SBOM that package_cli.py wrote, if they still have the expected digests."""

    def __init__(self, folder, sums):
        listed = (folder / "SHA256SUMS").read_bytes()
        require(hashlib.sha256(listed).hexdigest() == sums, "SHA256SUMS is not the file that you expect")
        entries = [line.split("  ", 1) for line in listed.decode().splitlines()]
        names = [name for _, name in entries]
        found = names and re.fullmatch(r"alchemi-(.+?)-((?:x86_64|aarch64)-unknown-linux-musl)\.tar\.gz", names[0])
        require(found and names == [names[0], names[0].replace(".tar.gz", ".cdx.json")],
                "expected a static Linux release with its SBOM")
        files = [(folder / name).read_bytes() for name in names]
        for (expected, name), data in zip(entries, files):
            require(hashlib.sha256(data).hexdigest() == expected, f"{name} is not the file of this release")
        self.version, self.target = found.groups()
        self.architecture, machine = TARGETS[self.target]
        self.names, self.digests = names, [digest(data) for data in files]
        with tarfile.open(fileobj=io.BytesIO(files[0]), mode="r:gz") as tar:
            require(tar.getnames() == ["alchemi", "LICENSE-MIT", "LICENSE-APACHE"] and all(m.isfile() for m in tar),
                    "unexpected files in the release")
            self.files = {m.name: tar.extractfile(m).read() for m in tar}
        self.program = self.files["alchemi"]
        require(self.program[:4] == b"\x7fELF" and int.from_bytes(self.program[18:20], "little") == machine,
                "the program is not for " + self.target)
        self.bom = json.loads(files[1])
        root = self.bom["metadata"]["component"]
        require((root["name"], root["version"]) == ("alchemi-cli", self.version)
                and root.get("hashes") == hashes(digest(self.program)), "the SBOM describes another program")

    def layer(self, missing):
        """The program and its licenses, without names, times or modes of this host."""
        data = io.BytesIO()
        with tarfile.open(fileobj=data, mode="w", format=tarfile.USTAR_FORMAT) as tar:
            for name in missing:
                folder = tarfile.TarInfo(name)
                folder.type, folder.mode = tarfile.DIRTYPE, 0o755
                tar.addfile(folder)
            for name, content in self.files.items():
                program = name == "alchemi"
                entry = tarfile.TarInfo(PROGRAM if program else LICENSES + name)
                entry.mode, entry.size = 0o755 if program else 0o644, len(content)
                tar.addfile(entry, io.BytesIO(content))
        return data.getvalue()


class Hashed:
    """A stream that remembers the digest of what passed."""

    def __init__(self, file):
        self.file, self.seen = file, hashlib.sha256()

    def read(self, size=-1):
        data = self.file.read(size)
        self.seen.update(data)
        return data

    def finish(self):
        while self.read(1 << 20):
            pass
        return "sha256:" + self.seen.hexdigest()


class Image:
    """One image in a saved OCI layout, such as `docker save` writes it. Every byte is checked against its digest."""

    def __init__(self, tar, architecture):
        files = [member for member in tar if member.isfile()]
        self.tar, self.members = tar, {normpath(member.name): member for member in files}
        # Whoever loads the archive may take the other one.
        require(len(self.members) == len(files), "the archive holds a file twice")
        require("index.json" in self.members, "expected a saved image with an OCI layout")
        found = []
        self.search(json.loads(tar.extractfile(self.members["index.json"]).read())["manifests"], (), architecture, found)
        require(len({at for at, *_ in found}) == 1, f"expected one image for linux/{architecture}, found {len(found)}")
        self.digest, self.above, self.manifest, self.config = found[0]
        self.kind = self.manifest.get("mediaType", next(iter(MANIFESTS)))
        layers, unpacked = self.manifest["layers"], self.config["rootfs"]["diff_ids"]
        require(self.kind in MANIFESTS and len(layers) == len(unpacked), "expected an image with layers")

    def open(self, name):
        member = self.members.get("blobs/" + name.replace(":", "/", 1))
        require(member, f"the archive lacks {name}")
        return self.tar.extractfile(member)

    def blob(self, name):
        data = self.open(name).read(16 << 20)
        require(digest(data) == name, f"{name} has other content")
        return data

    def search(self, descriptors, above, architecture, found):
        for item in descriptors:
            kind, at = item.get("mediaType"), item["digest"]
            platform = item.get("platform") or {"os": "linux", "architecture": architecture}
            if (platform.get("os"), platform.get("architecture")) != ("linux", architecture):
                # Another platform, or the record of a build. The archive may lack it.
                continue
            if kind in INDEXES:
                require(len(above) < 4, "too many levels of indexes")
                self.search(json.loads(self.blob(at))["manifests"], (*above, at), architecture, found)
            elif kind in MANIFESTS:
                manifest = json.loads(self.blob(at))
                config = json.loads(self.blob(manifest["config"]["digest"]))
                if (config.get("os"), config.get("architecture")) == ("linux", architecture):
                    found.append((at, above, manifest, config))

    def is_the_only_one(self):
        """An older Docker reads another list of what to load. Some tools don't write that one."""
        if "manifest.json" not in self.members:
            return True
        listed = json.loads(self.tar.extractfile(self.members["manifest.json"]).read())
        parts = [self.manifest["config"], *self.manifest["layers"]]
        own = ["blobs/" + part["digest"].replace(":", "/") for part in parts]
        return all([item["Config"], *item["Layers"]] == own for item in listed)

    def files(self):
        """What a machine sees in the end: each path with its content, and the texts that name packages."""
        merged, texts = {}, {}
        for item, unpacked in zip(self.manifest["layers"], self.config["rootfs"]["diff_ids"]):
            packed = Hashed(self.open(item["digest"]))
            kind = item["mediaType"]
            require(kind.endswith(("tar", "gzip")), f"cannot read a layer of the type {kind}")
            layer = Hashed(gzip.GzipFile(fileobj=packed) if kind.endswith("gzip") else packed)
            own, gone, emptied = {}, set(), set()
            with tarfile.open(fileobj=layer, mode="r|") as tar:
                for member in tar:
                    path = "/".join(part for part in member.name.split("/") if part not in ("", "."))
                    require(".." not in path.split("/"), "a layer leaves its image")
                    folder, _, name = path.rpartition("/")
                    if name == ".wh..wh..opq":
                        emptied.add(folder)
                    elif name.startswith(".wh."):
                        gone.add((folder + "/" + name[4:]).lstrip("/"))
                    elif path:
                        own[path] = self.entry(tar, member, path, own, merged, texts)
            require(layer.finish() == unpacked and packed.finish() == item["digest"],
                    f"{item['digest']} has other content")
            gone.update(path for path, entry in own.items() if entry[0] != "folder")

            def stays(path):
                parts = path.split("/")
                parents = ["/".join(parts[:n]) for n in range(len(parts))]
                return not (path in gone or gone.intersection(parents) or emptied.intersection(parents))
            merged = {**{path: entry for path, entry in merged.items() if stays(path)}, **own}
            texts = {path: text for path, text in texts.items() if path in merged}
        return merged, texts

    def entry(self, tar, member, path, own, merged, texts):
        about = (member.mode, member.uid, member.gid)
        if member.isdir():
            return ("folder", None, *about)
        if member.issym():
            return ("link", member.linkname, *about)
        if member.islnk():
            target = "/".join(part for part in member.linkname.split("/") if part not in ("", "."))
            require(target in own or target in merged, f"{path} names a file that is not there")
            if target in texts and TEXTS.fullmatch(path):
                texts[path] = texts[target]
            return own.get(target) or merged[target]
        if not member.isfile():
            return ("other", None, *about)
        content = Hashed(tar.extractfile(member))
        if TEXTS.fullmatch(path):
            texts[path] = content.read()
        return ("file", content.finish(), *about)


def hashes(name):
    return [{"alg": "SHA-256", "content": name[len("sha256:"):]}]


def fields(text, separator):
    """The records of a package database: lines such as `Package: name`, with an empty line after each record."""
    for record in text.split("\n\n"):
        pairs = [line.split(separator, 1) for line in record.splitlines() if separator in line]
        if pairs:
            yield {key: value.strip() for key, value in reversed(pairs)}, record


def packages(files, texts):
    """Each package with its address, and whether a path belongs to one."""
    decoded = {path: text.decode("utf-8", "replace") for path, text in texts.items()}
    release = next((decoded[path] for path in OS_RELEASE if path in decoded), "")
    system = {key: value.strip("\"'") for key, value in re.findall(r"^(\w+)=(.*)$", release, re.M)}
    name, version = system.get("ID", "linux"), system.get("VERSION_ID", "")
    found, owned, folders = {}, set(), set()

    def own(path):
        # A database may name /bin/sh where /bin is a link to usr/bin.
        first, _, rest = path.lstrip("/").partition("/")
        if rest and files.get(first, ("nothing",))[0] == "link":
            first = files[first][1].strip("/")
        owned.add(normpath(f"{first}/{rest}") if rest else first)

    def add(kind, title, version, **more):
        if title and version:
            address = f"pkg:{kind}/" + quote(title, safe="/") + "@" + quote(version, safe="")
            address += "?" + "&".join(f"{key}={quote(value, safe='')}" for key, value in more.items()) if more else ""
            found[address] = (title.rpartition("/")[2] if kind in ("apk", "deb") else title, version)
    where = {"distro": f"{name}-{version}" if version else name}
    for path, text in decoded.items():
        if path in APK:
            for package, record in fields(text, ":"):
                add("apk", f"{name}/{package.get('P', '')}", package.get("V", ""), arch=package.get("A", ""), **where)
                folder = ""
                for line in record.splitlines():
                    if line.startswith("F:"):
                        folder = line[2:]
                    elif line.startswith("R:"):
                        own(folder + "/" + line[2:])
        elif path.startswith("var/lib/dpkg/status"):
            for package, _ in fields(text, ":"):
                if "installed" in package.get("Status", "installed").split():
                    add("deb", f"{name}/{package.get('Package', '')}", package.get("Version", ""),
                        arch=package.get("Architecture", ""), **where)
        elif path.endswith(".list"):
            for line in text.splitlines():
                own(line)
        elif path.endswith("/package.json"):
            try:
                package = json.loads(text)
                add("npm", package["name"], package["version"])
                folders.add(path.rpartition("/")[0])
            except (ValueError, KeyError, TypeError, AttributeError):
                continue
        elif path.endswith("/METADATA"):
            head = next(fields(text, ":"), ({},))[0]
            add("pypi", re.sub(r"[-_.]+", "-", head.get("Name", "")).lower(), head.get("Version", ""))
        elif path.endswith("/RECORD"):
            above = path.rpartition("/")[0].rpartition("/")[0]
            for line in text.splitlines():
                own(f"{above}/{line.split(',')[0]}")

    def known(path):
        parts = path.split("/")
        return path in owned or any("/".join(parts[:n]) in folders for n in range(1, len(parts)))
    return (name, version), found, known


def inventory(image, files, texts, name, release, base):
    """A CycloneDX document about everything in the image."""
    system, found, known = packages(files, texts)
    program = files.get(PROGRAM, ("nothing", ""))
    bom = release.bom
    rust = {item["bom-ref"]: "alchemi/" + item["bom-ref"] for item in bom["components"]}
    rust[bom["metadata"]["component"]["bom-ref"]] = "alchemi"
    rows = [{"type": "operating-system", "bom-ref": "system", "name": system[0], "version": system[1]},
            {"type": "application", "bom-ref": "alchemi", "name": "alchemi-cli", "version": release.version,
             "hashes": hashes(program[1]) if program[0] == "file" else [],
             "externalReferences": [{"type": kind, "url": name, "hashes": hashes(at)} for kind, name, at
                                    in zip(("distribution", "bom"), release.names, release.digests)],
             "components": [{**item, "bom-ref": rust[item["bom-ref"]]} for item in bom["components"]]}]
    rows += [{"type": "library", "bom-ref": address, "name": title, "version": version, "purl": address}
             for address, (title, version) in sorted(found.items())]
    for path, (kind, content, mode, user, group) in sorted(files.items()):
        if kind == "folder":
            continue
        notes = {"mode": f"{mode:04o}", "owner": f"{user}:{group}"}
        if kind == "link":
            notes["target"] = content
        elif not known(path) and path != PROGRAM and not path.startswith(LICENSES):
            notes["package"] = "none"
        rows.append({"type": "file", "bom-ref": "/" + path, "name": "/" + path,
                     **({"hashes": hashes(content)} if kind == "file" else {}),
                     "properties": [{"name": "alchemi:" + key, "value": value} for key, value in notes.items()]})
    title, _, tag = name.rpartition(":")
    return {"bomFormat": "CycloneDX", "specVersion": "1.5", "version": 1,
            "metadata": {"component": {"type": "container", "bom-ref": "image", "name": title, "version": tag,
                                       "hashes": hashes(image.digest)},
                         "properties": [{"name": "alchemi:base", "value": base}]},
            "components": rows,
            "dependencies": [{"ref": rust[item["ref"]], "dependsOn": [rust[at] for at in item.get("dependsOn", [])]}
                             for item in bom["dependencies"]]}


def check_program(image, files, release):
    """Whoever types `alchemi` in the machine gets the program of the release, and only root can change that."""
    kind, content, mode, user, group = files.get(PROGRAM, ("nothing", None, 0, 0, 0))
    require(kind == "file" and content == digest(release.program),
            f"/{PROGRAM} is not the program of alchemi {release.version}")
    require((mode, user, group) == (0o755, 0, 0), f"somebody other than root can change /{PROGRAM}")
    parts = PROGRAM.split("/")
    for number in range(1, len(parts)):
        folder = "/".join(parts[:number])
        kind, _, mode, user, _ = files.get(folder, ("folder", None, 0o755, 0, 0))
        require(kind == "folder" and user == 0 and not mode & 0o022, f"somebody other than root can change /{folder}")
    path = next((value[5:] for value in image.config["config"].get("Env") or [] if value.startswith("PATH=")), "")
    folders = [folder.strip("/") for folder in path.split(":")]
    require("usr/local/bin" in folders, "/usr/local/bin is not on the PATH of the image")
    for folder in folders[:folders.index("usr/local/bin")]:
        require(f"{folder}/alchemi" not in files, f"/{folder}/alchemi comes first on the PATH of the image")


def build(args):
    release = Release(args.release, args.sums)
    require(re.fullmatch(r"([a-z0-9.-]+(:[0-9]+)?/)?[a-z0-9][a-z0-9._/-]*:[A-Za-z0-9_][A-Za-z0-9._-]*", args.name),
            "expected a name such as project:1")
    first, _, rest = args.name.partition("/")
    registry = rest and ("." in first or ":" in first or first == "localhost")
    full = args.name if registry else "docker.io/" + ("" if rest else "library/") + args.name
    require(not args.output.exists(), f"{args.output} exists already")
    with tempfile.TemporaryDirectory(prefix=".template-", dir=args.output.absolute().parent) as temporary:
        folder = Path(temporary) / "template"
        folder.mkdir()
        with tarfile.open(args.base_archive, mode="r:") as saved:
            base = Image(saved, release.architecture)
            require(args.base in (base.digest, *base.above), "this archive does not hold the base that you expect")
            write(folder / "template.tar", base, release, args.name, full)
        # From here on only the new file counts, not what this build meant to write.
        with tarfile.open(folder / "template.tar", mode="r:") as saved:
            image = Image(saved, release.architecture)
            files, texts = image.files()
        check_program(image, files, release)
        document = inventory(image, files, texts, args.name, release, args.base)
        (folder / "template.cdx.json").write_text(json.dumps(document, indent=1) + "\n", encoding="utf-8")
        folder.rename(args.output)
    summary(document)
    print(f"image = {full.rpartition(':')[0]}@{image.digest}")
    return 0


def write(path, base, release, name, full):
    """The base with one more layer."""
    before, _ = base.files()
    folders = [(LICENSES + "x").split("/")[:n] for n in range(1, 5)] + [PROGRAM.split("/")[:n] for n in range(1, 4)]
    layer = release.layer(sorted({"/".join(folder) for folder in folders} - set(before)))
    config = {**base.config, "rootfs": {**base.config["rootfs"], "diff_ids": [*base.config["rootfs"]["diff_ids"], digest(layer)]}}
    config["history"] = [*base.config.get("history", []),
                         {"created": "1970-01-01T00:00:00Z", "created_by": f"alchemi {release.version} {release.digests[0]}"}]
    packed = encode(config)
    manifest = {**base.manifest, "config": {**base.manifest["config"], "digest": digest(packed), "size": len(packed)},
                "layers": [*base.manifest["layers"], {"mediaType": MANIFESTS[base.kind], "digest": digest(layer), "size": len(layer)}]}
    own = encode(manifest)
    index = {"schemaVersion": 2, "mediaType": INDEXES[0], "manifests": [{
        "mediaType": base.kind, "digest": digest(own), "size": len(own),
        "platform": {"os": "linux", "architecture": release.architecture},
        "annotations": {"io.containerd.image.name": full, "org.opencontainers.image.ref.name": name.rpartition(":")[2]}}]}
    place = "blobs/{}".format
    older = [{"Config": place(digest(packed).replace(":", "/")), "RepoTags": [name],
              "Layers": [place(item["digest"].replace(":", "/")) for item in manifest["layers"]]}]
    with tarfile.open(path, mode="x", format=tarfile.USTAR_FORMAT) as tar:
        def add(name, file, size):
            entry = tarfile.TarInfo(name)
            entry.mode, entry.size = 0o444, size
            tar.addfile(entry, file)
        for name, data in (("oci-layout", b'{"imageLayoutVersion":"1.0.0"}'), ("index.json", encode(index)),
                           ("manifest.json", encode(older))):
            add(name, io.BytesIO(data), len(data))
        blobs = {digest(data): (io.BytesIO(data), len(data)) for data in (own, packed, layer)}
        for item in base.manifest["layers"]:
            blobs.setdefault(item["digest"], (base.open(item["digest"]), item["size"]))
        for name, (file, size) in sorted(blobs.items()):
            add(place(name.replace(":", "/")), file, size)


def summary(document):
    rows = document["components"]
    files = [row for row in rows if row["type"] == "file"]
    loose = sum(any(note["name"] == "alchemi:package" for note in row["properties"]) for row in files)
    alchemi = next(row for row in rows if row["bom-ref"] == "alchemi")
    print(f"alchemi {alchemi['version']} sha256:{alchemi['hashes'][0]['content']}")
    print(f"{len(files)} files, {loose} of them from no known package, "
          f"and {sum(row['type'] == 'library' for row in rows)} packages")


def differences(before, after):
    """What a reader of the first inventory would not expect in the second one."""
    first, second = ({row["bom-ref"]: row for row in document["components"]} for document in (before, after))
    for name in sorted({*first, *second}):
        if name not in second:
            yield f"missing: {name}"
        elif name not in first:
            yield f"added: {name}"
        elif first[name] != second[name]:
            yield f"changed: {name}"


def check(args):
    release = Release(args.release, args.sums)
    document = json.loads(args.bom.read_bytes())
    about = document["metadata"]
    listed = next(row for row in document["components"] if row["bom-ref"] == "alchemi")
    base = next(note["value"] for note in about["properties"] if note["name"] == "alchemi:base")
    with tarfile.open(args.template, mode="r:") as saved:
        image = Image(saved, release.architecture)
        alone = image.is_the_only_one()
        files, texts = image.files()
    name = f"{about['component']['name']}:{about['component']['version']}"
    now = inventory(image, files, texts, name, release, base)
    found = list(differences(document, now))
    if listed["hashes"] != hashes(digest(release.program)):
        found.insert(0, f"the inventory lists another program than alchemi {release.version}")
    try:
        check_program(image, files, release)
    except Refused as error:
        found.insert(0, str(error))
    if about["component"]["hashes"] != hashes(image.digest):
        found.insert(0, f"this is {image.digest}, and the inventory is about sha256:{about['component']['hashes'][0]['content']}")
    if image.digest != args.image:
        found.insert(0, f"this is {image.digest}, and you expect {args.image}")
    if not alone:
        found.insert(0, "manifest.json names another image, and older versions of Docker load that one")
    if not found and document != now:
        found.append("the inventory is not the one that a build writes about this image")
    for line in found[:50]:
        print(line)
    if len(found) > 50:
        print(f"and {len(found) - 50} more")
    if not found:
        summary(now)
    return 1 if found else 0


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    hexes = r"[0-9a-f]{64}"

    def pin(pattern):
        def read(text):
            if not re.fullmatch(pattern, text):
                raise argparse.ArgumentTypeError("expected a full SHA-256 digest")
            return text
        return read
    one = commands.add_parser("build", help="add a release to a saved base image")
    one.add_argument("base_archive", type=Path, metavar="BASE.tar", help="the base, as `docker save` writes it")
    one.add_argument("--base", required=True, type=pin("sha256:" + hexes), help="the digest of the base")
    one.add_argument("--name", required=True, help="the name of the new image, such as project:1")
    one.add_argument("--output", required=True, type=Path, help="a new folder for template.tar and template.cdx.json")
    two = commands.add_parser("check", help="compare a saved image with its inventory and its release")
    two.add_argument("template", type=Path, metavar="TEMPLATE.tar")
    two.add_argument("--image", required=True, type=pin("sha256:" + hexes), help="the digest that the machines use")
    two.add_argument("--bom", required=True, type=Path, help="the inventory from the build")
    for command in (one, two):
        command.add_argument("--release", required=True, type=Path, help="the folder that package_cli.py wrote with --static")
        command.add_argument("--sums", required=True, type=pin(hexes), help="the SHA-256 of its SHA256SUMS")
    args = parser.parse_args()
    try:
        return (build if args.command == "build" else check)(args)
    except Exception as error:
        # Damaged files can fail anywhere. A traceback would end with 1, and that means a difference.
        print(f"Refused: {str(error) or type(error).__name__}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
