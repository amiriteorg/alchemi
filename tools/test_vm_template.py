"""Offline controls for the images of virtual machines. Every image here is made up."""
import contextlib
import gzip
import hashlib
import io
import json
from pathlib import Path
import sys
import tarfile
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vm_template
from package_cli import archive, check_static

NAME = "alchemi-1.2.3-x86_64-unknown-linux-musl"
OCI = "application/vnd.oci.image."


def program(machine=62, text=b"the program"):
    """A header without segments, which is all that anybody looks at here."""
    head = bytearray(64)
    head[:6], head[18:20] = b"\x7fELF\x02\x01", machine.to_bytes(2, "little")
    return bytes(head) + text


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def layer(*entries):
    """A layer of (name, content) pairs. A folder has no content, and a dict sets other fields."""
    data = io.BytesIO()
    with tarfile.open(fileobj=data, mode="w") as tar:
        for name, content, *more in entries:
            entry = tarfile.TarInfo(name)
            entry.type = tarfile.DIRTYPE if content is None else tarfile.REGTYPE
            entry.mode = 0o755 if content is None else 0o644
            entry.size = len(content or b"")
            for field, value in (more[0] if more else {}).items():
                setattr(entry, field, value)
            tar.addfile(entry, io.BytesIO(content or b""))
    return data.getvalue()


def save(path, layers, packed=gzip.compress, kind="layer.v1.tar+gzip", path_of=None, others=(), change=None,
         says=None, twice=False, **config):
    """Write an image as Docker saves it, and give back the digests of its index and of the image."""
    blobs = {}

    def add(data, name=None):
        blobs[name or sha256(data)] = data
        return {"digest": "sha256:" + (name or sha256(data)), "size": len(data)}

    def add_json(value):
        return add(json.dumps(value).encode())
    about = {"architecture": "amd64", "os": "linux",
             "config": {"Env": ["PATH=" + (path_of or "/usr/local/sbin:/usr/local/bin:/usr/bin")]},
             "rootfs": {"type": "layers", "diff_ids": ["sha256:" + sha256(data) for data in layers]}, **config}
    manifest = {"schemaVersion": 2, "mediaType": OCI + "manifest.v1+json",
                "config": {"mediaType": OCI + "config.v1+json", **add_json(about)},
                "layers": [{"mediaType": OCI + kind, **add(packed(data))} for data in layers]}
    image = {"mediaType": OCI + "manifest.v1+json",
             "platform": {"os": "linux", "architecture": says or about["architecture"]}, **add_json(manifest)}
    if twice:
        others = [{**image, **add_json({**manifest, "annotations": {"another": "one"}})}]
    index = {"mediaType": OCI + "index.v1+json", **add_json({"schemaVersion": 2, "manifests": [*others, image]})}
    if change:
        change(blobs)
    with tarfile.open(path, "w") as tar:
        for name, data in {"index.json": json.dumps({"schemaVersion": 2, "manifests": [index]}).encode(),
                           **{"blobs/sha256/" + name: data for name, data in blobs.items()}}.items():
            entry = tarfile.TarInfo(name)
            entry.size = len(data)
            tar.addfile(entry, io.BytesIO(data))
    return index["digest"], image["digest"]


SYSTEM = layer(("etc", None), ("etc/os-release", b'NAME="Alpine Linux"\nID=alpine\nVERSION_ID=3.25.0\n'),
               ("usr", None), ("usr/local", None), ("usr/local/bin", None), ("bin/sh", b"a shell"),
               ("lib/apk/db/installed", b"P:busybox\nV:1.37.0-r30\nA:x86_64\nF:bin\nR:sh\n\nP:musl\nV:1.2.5-r21\nA:x86_64\n"))


class Template(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.sums = self.release()
        self.base, _ = save(self.root / "base.tar", [SYSTEM])

    def release(self, folder="release", binary=None, name=NAME, more={}, listed="", **changes):
        """What package_cli.py writes with --static --auditable."""
        binary = binary or program()
        data = archive({"alchemi": binary, "LICENSE-MIT": b"MIT", "LICENSE-APACHE": b"Apache", **more})
        root = {"type": "application", "name": "alchemi-cli", "version": "1.2.3", "bom-ref": "1",
                "hashes": [{"alg": "SHA-256", "content": sha256(binary)}], **changes}
        bom = json.dumps({"bomFormat": "CycloneDX", "specVersion": "1.3", "metadata": {"component": root},
                          "components": [{"type": "library", "name": "serde", "version": "1.0.0", "bom-ref": "0"}],
                          "dependencies": [{"ref": "1", "dependsOn": ["0"]}, {"ref": "0"}]}).encode()
        files = {name + ".tar.gz": data, name + ".cdx.json": bom}
        sums = ("".join(f"{sha256(content)}  {file}\n" for file, content in files.items()) + listed).encode()
        (self.root / folder).mkdir()
        for file, content in {**files, "SHA256SUMS": sums}.items():
            (self.root / folder / file).write_bytes(content)
        return sha256(sums)

    def run_tool(self, *args):
        out, err = io.StringIO(), io.StringIO()
        with mock.patch.object(sys, "argv", ["vm_template.py", *map(str, args)]), \
                contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = vm_template.main()
        return code, out.getvalue(), err.getvalue()

    def build(self, output="template", base=None, base_archive="base.tar", release="release", sums=None, name="project:1"):
        return self.run_tool("build", self.root / base_archive, "--base", base or self.base, "--name", name,
                             "--release", self.root / release, "--sums", sums or self.sums, "--output", self.root / output)

    def check(self, template="template/template.tar", image=None, release="release", sums=None):
        return self.run_tool("check", self.root / template, "--image", image or self.image(), "--bom",
                             self.root / "template/template.cdx.json", "--release", self.root / release,
                             "--sums", sums or self.sums)

    def bom(self, output="template"):
        return json.loads((self.root / output / "template.cdx.json").read_text())

    def image(self):
        return "sha256:" + self.bom()["metadata"]["component"]["hashes"][0]["content"]

    def files(self, archive):
        with tarfile.open(self.root / archive) as saved:
            return vm_template.Image(saved, "amd64").files()

    def refused(self, message, result):
        code, out, err = result
        self.assertEqual((code, out), (2, ""), err)
        self.assertIn(message, err)

    def test_the_inventory_lists_the_program_with_the_digest_of_the_release(self):
        code, out, err = self.build()
        self.assertEqual((code, err), (0, ""))
        self.assertIn(f"image = docker.io/library/project@{self.image()}", out)
        rows = {row["bom-ref"]: row for row in self.bom()["components"]}
        alchemi = rows["alchemi"]
        self.assertEqual(alchemi["hashes"][0]["content"], sha256(program()))
        self.assertEqual(alchemi["hashes"], rows["/usr/local/bin/alchemi"]["hashes"])
        listed = dict(line.split("  ")[::-1] for line in (self.root / "release/SHA256SUMS").read_text().splitlines())
        self.assertEqual({item["url"]: item["hashes"][0]["content"] for item in alchemi["externalReferences"]}, listed)
        self.assertEqual([row["name"] for row in alchemi["components"]], ["serde"])
        self.assertEqual(self.bom()["dependencies"], [{"ref": "alchemi", "dependsOn": ["alchemi/0"]}, {"ref": "alchemi/0", "dependsOn": []}])
        busybox = "pkg:apk/alpine/busybox@1.37.0-r30?arch=x86_64&distro=alpine-3.25.0"
        self.assertEqual((rows[busybox]["name"], rows[busybox]["version"]), ("busybox", "1.37.0-r30"))
        self.assertEqual(rows["system"]["version"], "3.25.0")
        # The package database itself and the name of the system come from nobody.
        self.assertIn("6 files, 2 of them from no known package, and 2 packages", out)
        code, again, err = self.check()
        self.assertEqual((code, again), (0, "".join(out.splitlines(True)[:-1])), err)

    def test_the_same_inputs_give_the_same_image_and_another_program_another_one(self):
        self.build()
        self.build("again")
        for name in ("template.tar", "template.cdx.json"):
            self.assertEqual((self.root / "template" / name).read_bytes(), (self.root / "again" / name).read_bytes())
        sums = self.release("next", program(text=b"the next one"))
        self.build("next-template", release="next", sums=sums)
        self.assertNotEqual(self.bom()["metadata"], self.bom("next-template")["metadata"])

    def test_a_release_that_changed_is_refused(self):
        self.refused("SHA256SUMS is not the file", self.build(sums="0" * 64))
        for file, message in ((NAME + ".tar.gz", ".tar.gz is not the file"), (NAME + ".cdx.json", ".cdx.json is not the file")):
            place = self.root / "release" / file
            before = place.read_bytes()
            place.write_bytes(before[:-9] + bytes([before[-9] ^ 1]) + before[-8:])
            self.refused(message, self.build())
            place.write_bytes(before)
        for number, (message, changes) in enumerate([
            ("describes another program", {"hashes": [{"alg": "SHA-256", "content": "0" * 64}]}),
            ("describes another program", {"hashes": []}),
            ("describes another program", {"version": "1.2.4"}),
            ("is not for x86_64", {"binary": program(183)}),
            ("is not for x86_64", {"binary": b"#!/x" + program()[4:]}),
            ("unexpected files", {"more": {"helper": b"x"}}),
            ("expected a static Linux release", {"name": "alchemi-1.2.3-aarch64-apple-darwin"}),
            ("expected a static Linux release", {"listed": "0" * 64 + "  another\n"}),
        ]):
            self.refused(message, self.build(release=f"bad-{number}", sums=self.release(f"bad-{number}", **changes)))
        self.refused("expected a name", self.build(name="Project"))
        self.assertFalse((self.root / "template").exists())
        self.assertEqual(self.build()[0], 0)
        self.refused("exists already", self.build())

    def test_a_base_that_is_not_what_it_says_is_refused(self):
        self.refused("does not hold the base", self.build(base="sha256:" + "0" * 64))

        def lose(blobs):
            blobs.popitem()

        def swap(start, change):
            def run(blobs):
                name = next(name for name, data in blobs.items() if data.startswith(start))
                blobs[name] = change(blobs[name])
            return run
        for number, (message, changes) in enumerate([
            ("lacks sha256:", {"change": lose}),
            ("has other content", {"change": swap(b"\x1f\x8b", lambda data: gzip.compress(layer(("etc", None))))}),
            ("has other content", {"change": swap(b"\x1f\x8b", lambda data: gzip.compress(gzip.decompress(data), 1))}),
            ("has other content", {"change": swap(b'{"arch', lambda data: data.replace(b"PATH=", b"PATH=/tmp:"))}),
            ("while decompressing", {"change": swap(b"\x1f\x8b", lambda data: data[:10] + b"\xff" * 20 + data[30:])}),
            ("has other content", {"rootfs": {"type": "layers", "diff_ids": ["sha256:" + "0" * 64]}}),
            ("expected an image with layers", {"rootfs": {"type": "layers", "diff_ids": []}}),
            ("cannot read a layer", {"kind": "layer.v1.tar+zstd"}),
            ("expected one image for linux/amd64, found 0", {"architecture": "arm64"}),
            ("expected one image for linux/amd64, found 0", {"architecture": "arm64", "says": "amd64"}),
            ("expected one image for linux/amd64, found 2", {"twice": True}),
        ]):
            pin, _ = save(self.root / f"{number}.tar", [SYSTEM], **changes)
            self.refused(message, self.build(f"out-{number}", pin, f"{number}.tar"))

    def test_an_archive_with_two_answers_is_refused(self):
        with tarfile.open(self.root / "base.tar", "a") as tar:
            entry = tarfile.TarInfo("./index.json")
            entry.size = 2
            tar.addfile(entry, io.BytesIO(b"{}"))
        self.refused("holds a file twice", self.build())

    def test_only_the_wanted_platform_has_to_be_there(self):
        others = [{"mediaType": OCI + "manifest.v1+json", "digest": "sha256:" + "1" * 64, "platform": platform}
                  for platform in ({"os": "linux", "architecture": "arm64"}, {"os": "unknown", "architecture": "unknown"})]
        index, image = save(self.root / "many.tar", [SYSTEM], others=others)
        for number, pin in enumerate((index, image)):
            self.assertEqual(self.build(f"many-{number}", pin, "many.tar")[0], 0)

    def test_nobody_else_can_take_the_place_of_the_program(self):
        for number, (message, more, changes) in enumerate([
            ("comes first on the PATH", ("usr/local/sbin/alchemi", b"another one"), {}),
            ("not on the PATH", ("tmp", None), {"path_of": "/usr/bin:/bin"}),
            ("can change /usr/local", ("usr/local", None, {"mode": 0o777}), {}),
            ("can change /usr/local/bin", ("usr/local/bin", None, {"uid": 1000}), {}),
            ("can change /usr/local/bin", ("usr/local/bin", b"", {"type": tarfile.SYMTYPE, "linkname": "/tmp"}), {}),
        ]):
            pin, _ = save(self.root / f"{number}.tar", [SYSTEM, layer(more)], **changes)
            self.refused(message, self.build(f"out-{number}", pin, f"{number}.tar"))
            self.assertFalse((self.root / f"out-{number}").exists())

    def test_a_check_names_what_changed(self):
        self.build()
        image = self.image()
        own = {"mode": 0o755}
        for number, (expected, entries) in enumerate([
            (["/usr/local/bin/alchemi is not the program of alchemi 1.2.3", "changed: /usr/local/bin/alchemi", "changed: alchemi"],
             [("usr/local/bin/alchemi", program(text=b"tampered"), own)]),
            (["somebody other than root can change /usr/local/bin/alchemi", "changed: /usr/local/bin/alchemi"],
             [("usr/local/bin/alchemi", program(), {"mode": 0o775})]),
            (["changed: /bin/sh"], [("bin/sh", b"another shell")]),
            (["changed: /bin/sh"], [("bin/sh", b"", {"type": tarfile.SYMTYPE, "linkname": "/tmp/sh"})]),
            (["added: /bin/more", "missing: /etc/os-release"], [("bin/more", b"more"), ("etc/.wh.os-release", b"")]),
        ]):
            release = [("alchemi", program()), ("LICENSE-MIT", b"MIT"), ("LICENSE-APACHE", b"Apache")]
            places = [("usr/local/bin/alchemi", release[0][1], own)] + \
                [("usr/share/licenses/alchemi/" + name, data) for name, data in release[1:]]
            save(self.root / f"{number}.tar", [SYSTEM, layer(*places), layer(*entries)])
            code, out, _ = self.check(f"{number}.tar", image)
            lines = out.splitlines()
            self.assertEqual(code, 1)
            self.assertRegex(lines[0], "^this is sha256:[0-9a-f]{64}, and you expect " + image)
            self.assertRegex(lines[1], "^this is sha256:[0-9a-f]{64}, and the inventory is about " + image)
            for line in expected:
                self.assertIn(line, lines)
            self.assertLessEqual({line for line in lines[2:] if "pkg:" not in line and "system" not in line}, set(expected))

    def test_a_long_list_of_differences_is_cut(self):
        self.build()
        save(self.root / "more.tar", [SYSTEM, layer(*((f"more/{number}", b"") for number in range(99)))])
        code, out, _ = self.check("more.tar")
        self.assertEqual((code, len(out.splitlines()), out.splitlines()[-1]), (1, 51, "and 56 more"))

    def test_docker_finds_the_image_under_its_name(self):
        for name, full in (("project:1", "docker.io/library/project:1"), ("team/project:1", "docker.io/team/project:1"),
                           ("localhost/project:1", None), ("registry.example/project:1", None), ("host:5000/project:1", None)):
            code, out, err = self.build(name.replace("/", "-"), name=name)
            self.assertEqual((code, err), (0, ""))
            self.assertIn(f"image = {(full or name)[:-2]}@sha256:", out)
            with tarfile.open(self.root / name.replace("/", "-") / "template.tar") as tar:
                index, older = (json.loads(tar.extractfile(file).read()) for file in ("index.json", "manifest.json"))
                config = json.loads(tar.extractfile(older[0]["Config"]).read())
                self.assertLessEqual(set(older[0]["Layers"]), set(tar.getnames()))
            self.assertEqual(index["manifests"][0]["annotations"]["io.containerd.image.name"], full or name)
            self.assertEqual(older[0]["RepoTags"], [name])
            release = sha256((self.root / "release" / (NAME + ".tar.gz")).read_bytes())
            self.assertEqual(config["history"][-1]["created_by"], f"alchemi 1.2.3 sha256:{release}")

    def test_a_check_wants_the_pinned_image_and_the_program_of_the_release(self):
        self.build()
        code, out, _ = self.check(image="sha256:" + "0" * 64)
        self.assertEqual((code, len(out.splitlines())), (1, 1))
        sums = self.release("next", program(text=b"the next one"))
        code, out, _ = self.check(release="next", sums=sums)
        self.assertEqual(code, 1)
        self.assertIn("the inventory lists another program than alchemi 1.2.3", out)
        self.refused("SHA256SUMS is not the file", self.check(sums="0" * 64))

    def test_a_check_notices_a_second_list_of_images_and_a_changed_inventory(self):
        self.build()
        with tarfile.open(self.root / "template/template.tar") as tar:
            members = [(entry, tar.extractfile(entry).read()) for entry in tar]
        listed = json.loads(next(data for entry, data in members if entry.name == "manifest.json"))
        for number, changes in enumerate([{"Layers": listed[0]["Layers"][:1]}, {"Config": "blobs/sha256/" + "0" * 64}, None]):
            with tarfile.open(self.root / f"{number}.tar", "w") as tar:
                for entry, data in members:
                    if entry.name == "manifest.json":
                        if changes is None:
                            continue
                        data = json.dumps([listed[0], {**listed[0], **changes}]).encode()
                        entry.size = len(data)
                    tar.addfile(entry, io.BytesIO(data))
            code, out, err = self.check(f"{number}.tar")
            self.assertEqual((code, err), (1 if changes else 0, ""))
            self.assertEqual(out.startswith("manifest.json names another image"), bool(changes))
        path, bom = self.root / "template/template.cdx.json", self.bom()
        path.write_text(json.dumps({**bom, "dependencies": []}))
        self.assertEqual(self.check()[:2], (1, "the inventory is not the one that a build writes about this image\n"))
        path.write_text(json.dumps({**bom, "metadata": {**bom["metadata"], "properties": []}}))
        self.refused("StopIteration", self.run_tool("check", self.root / "template/template.tar", "--image", self.image(), "--bom",
                                                    path, "--release", self.root / "release", "--sums", self.sums))

    def test_later_layers_hide_replace_and_link_what_earlier_ones_hold(self):
        def same(name):
            return {"type": tarfile.LNKTYPE, "linkname": name}
        first = layer(("etc", None), ("etc/kept", b"kept"), ("etc/gone", b"gone"), ("etc/old/deep/file", b"deep"),
                      ("etc/os-release", b"ID=x"), ("usr/lib/os-release", b"", same("etc/os-release")),
                      ("opt/one", b"1"), ("opt/two", b"2"), ("var/x/y", b"y"), ("bin", None))
        second = layer(("etc/.wh.gone", b""), ("etc/.wh.old", b""), ("opt/three", b"3"), ("opt/.wh..wh..opq", b""),
                       ("var/x", b"a file now"), ("./etc//new", b"new"), ("linked", b"", same("./etc/kept")),
                       ("etc/.wh.os-release", b""), ("bin/x", b"", {"type": tarfile.FIFOTYPE}))
        save(self.root / "layers.tar", [first, second], packed=bytes, kind="layer.v1.tar")
        files, texts = self.files("layers.tar")
        found = {path: entry[1] for path, entry in files.items() if entry[0] == "file"}
        expected = {"etc/kept": b"kept", "linked": b"kept", "etc/new": b"new", "opt/three": b"3", "var/x": b"a file now",
                    "usr/lib/os-release": b"ID=x"}
        self.assertEqual(found, {path: "sha256:" + sha256(data) for path, data in expected.items()})
        self.assertEqual(texts, {"usr/lib/os-release": b"ID=x"})
        self.assertEqual(files["bin/x"][0], "other")
        for name, more in (("../etc/passwd", {}), ("x", same("nowhere"))):
            save(self.root / "bad.tar", [layer((name, b"", more))])
            with self.assertRaises(vm_template.Refused):
                self.files("bad.tar")

    def test_packages_of_other_kinds_are_listed_with_their_files(self):
        status = "Package: bash\nStatus: install ok installed\nArchitecture: amd64\nVersion: 1:5.2-3+b1\nDescription: a\n Version: 9\n\n" \
                 "Package: old\nStatus: deinstall ok config-files\nArchitecture: amd64\nVersion: 1\n"
        site = "usr/lib/python3/site-packages/"
        system = layer(("usr/lib/os-release", b"ID=debian\nVERSION_ID=\"13\"\n"), ("bin", b"", {"type": tarfile.SYMTYPE, "linkname": "usr/bin"}),
                       ("var/lib/dpkg/status", status.encode()), ("var/lib/dpkg/info/bash.list", b"/.\n/bin\n/bin/bash\n/usr\n"),
                       ("usr/bin/bash", b"bash", {"mode": 0o4755, "uid": 5, "gid": 7}), ("usr/bin/tool", b"tool"), ("usr/local/bin/node", b"node"),
                       (site + "My_Tool-2.0.dist-info/METADATA", b"Name: My_Tool\nVersion: 2.0\nVersion: 3\n\nName: other\n"),
                       (site + "My_Tool-2.0.dist-info/RECORD", b"my_tool.py,sha256=x,1\n../../../bin/tool,,\n"), (site + "my_tool.py", b"x"),
                       ("opt/node_modules/@a/b/package.json", b'{"name":"@a/b","version":"3.0.0"}'), ("opt/node_modules/@a/b/deep/x.js", b"x"),
                       ("opt/node_modules/broken/package.json", b"[]"), ("opt/node_modules/c/package.json", b"{"))
        pin, _ = save(self.root / "debian.tar", [system])
        code, out, err = self.build(base=pin, base_archive="debian.tar")
        self.assertEqual(code, 0, err)
        rows = self.bom()["components"]
        self.assertEqual([row["purl"] for row in rows if row["type"] == "library"], [
            "pkg:deb/debian/bash@1%3A5.2-3%2Bb1?arch=amd64&distro=debian-13", "pkg:npm/%40a/b@3.0.0", "pkg:pypi/my-tool@2.0"])
        notes = {row["name"]: {note["name"][8:]: note["value"] for note in row["properties"]} for row in rows if row["type"] == "file"}
        self.assertEqual(notes["/bin"], {"mode": "0644", "owner": "0:0", "target": "usr/bin"})
        self.assertEqual(notes["/usr/bin/bash"], {"mode": "4755", "owner": "5:7"})
        loose = [name for name, about in notes.items() if about.get("package") == "none"]
        self.assertIn("/usr/local/bin/node", loose)
        for name in ("/usr/bin/bash", "/usr/bin/tool", f"/{site}my_tool.py", "/opt/node_modules/@a/b/deep/x.js", "/usr/local/bin/alchemi"):
            self.assertNotIn(name, loose)

    def test_a_static_program_names_neither_an_interpreter_nor_a_library(self):
        def elf(*segments):
            head = bytearray(program(text=b""))
            head[32:40], head[54:58] = (64).to_bytes(8, "little"), b"\x38\0" + len(segments).to_bytes(2, "little")
            body, tail = b"", b""
            for kind, data in segments:
                at = 64 + 56 * len(segments) + len(tail)
                body += kind.to_bytes(4, "little") + bytes(4) + at.to_bytes(8, "little") + bytes(16) + len(data).to_bytes(8, "little") + bytes(16)
                tail += data
            return bytes(head) + body + tail
        entry = lambda tag: tag.to_bytes(8, "little") + bytes(8)
        check_static(elf((1, entry(1)), (2, entry(30) + entry(0) + entry(1))))
        for bad, message in ((elf((1, b"x"), (3, b"/lib/ld.so")), "interpreter"), (elf((1, b"x"), (2, entry(5) + entry(1))), "library"),
                             (b"\xcf\xfa\xed\xfe" + bytes(60), "64-bit")):
            with self.assertRaisesRegex(SystemExit, message):
                check_static(bad)


if __name__ == "__main__":
    unittest.main()
