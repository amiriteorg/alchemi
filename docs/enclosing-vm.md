# Run checks inside a virtual machine

Some agents work in a virtual machine that is thrown away afterwards. With the
backend `enclosing-vm`, Alchemi can run a project's code right there: browser
journeys, HTTP scenarios, examples, and Node or Python tests. It needs no Docker
inside the machine and no way out of it.

Use this only in a machine that you would throw away. Everywhere else, the
[other backends](../README.md#choose-a-sandbox-backend) start something of their
own for each stage.

## Build the image

Begin with an image that has the programs your checks need: Node, Python, and
Chromium with [the browser recipe](../tools/browser.Dockerfile). Then add a
[static release](release.md#build-the-static-program-for-images) of Alchemi:

```sh
docker save "$BASE" -o base.tar
python3 -I tools/vm_template.py build base.tar --base "${BASE#*@}" \
  --name project:1 --release target/static --sums "$SUMS" --output template
docker load -i template/template.tar
```

`BASE` is a name with its digest, such as `python@sha256:…`. `SUMS` is the
SHA-256 of the release's `SHA256SUMS`, from whoever approved that release. The
last line of the output is the image that your machines start from:

```text
alchemi 0.1.0 sha256:34e64442…
10533 files, 1976 of them from no known package, and 426 packages
image = docker.io/library/project@sha256:1077bb58…
```

**Always start machines with that digest.** Docker then refuses any other
content. It only keeps the digest of a loaded image in its containerd image
store, which new installations use since version 29. With the older store, copy
the archive to a registry and pull it from there:

```sh
skopeo copy --preserve-digests oci-archive:template/template.tar "docker://$REGISTRY/project:1"
```

`template/template.cdx.json` lists every file and package. With it you can check
an image at any time, without a network:

```sh
docker save "$IMAGE" -o now.tar
python3 -I tools/vm_template.py check now.tar --image "${IMAGE#*@}" \
  --bom template/template.cdx.json --release target/static --sums "$SUMS"
```

The exit code is 0 if this is the image with the program of that release. It is
1 if anything differs, and each line then names a file or a package. It is 2 if
an input can't be what you expect.

## Start the machine

Start it with a user without privileges, without capabilities, and with a folder
in memory for the stages. For example, with Kata as a Docker runtime:

```sh
docker run -d --name part-2 --runtime io.containerd.kata.v2 --network none \
  --cpus 4 --memory 4g --user 1000:1000 --cap-drop ALL \
  --security-opt no-new-privileges --init \
  --tmpfs /run/alchemi:rw,nosuid,nodev,size=256m,mode=1777 \
  --mount type=bind,source=/srv/part-2.json,target=/etc/alchemi/enclosure.json,readonly \
  --entrypoint sleep "$IMAGE" infinity
```

`/srv/part-2.json` is your statement about this machine. Root has to own it.

```json
{
  "version": 1,
  "image": "sha256:<the digest of $IMAGE>",
  "node": "/usr/local/bin/node",
  "python": "/usr/bin/python3",
  "scratch": "/run/alchemi",
  "network": "none",
  "landlock": true
}
```

| Field | Meaning |
| --- | --- |
| `image` | The digest that the machine was started from. Alchemi compares it with `--sandbox-image`. |
| `node`, `python` | The interpreters for the stages. Leave one out if the image lacks it. |
| `scratch` | A folder in memory with at least 96 MB. Each stage gets a folder of its own in there and loses it at the end. |
| `network` | `none`, or `allowlist` if something outside of the machine decides where its traffic may go. |
| `landlock` | `true` on Linux 6.2 and later. With `false`, project code can open whatever its user can open. |

## Run a check

Inside the machine, name the statement and the digest that you expect. Start the
program by its path. Whoever works in there could put another one on the PATH.

```sh
/usr/local/bin/alchemi audit . --spec /etc/alchemi/contract.json --format json \
  --sandbox-backend enclosing-vm \
  --sandbox-endpoint /etc/alchemi/enclosure.json \
  --sandbox-image "sha256:<the digest of $IMAGE>"
```

The report and the exit codes are the same as elsewhere. A
[verified patch](decisions/0048-sandbox-runners.md) has the scope
`enclosing-vm-npm`. The MCP server takes the same three options at startup.

Keep the contract out of the project, as always. Project code can't read what
lies next to the statement. The agent can, if it is the same user. So let
another machine from the same image run the checks that an agent must not
foresee.

**Give checks a user of their own** if the agent goes on working at the same
time, for example with `docker exec --user 1001:1001`. Processes of the same
user could change a stage's files while it runs.

**Several checks can run at once.** Each of them needs up to 512 MB of memory,
160 free places for processes, and 96 MB in `scratch` while it starts. The
`size` of that folder is only an upper limit, so it can be generous. A new check
waits up to two seconds for room if a running one would lose its own. One that
can't get its room, or loses it to another program, ends as `incomplete`. It
never blames the project.

## What Alchemi refuses

A machine that does not match its statement runs nothing. The exit code is 2,
and the message says what to change.

| Message | What to do |
| --- | --- |
| `this machine was started from another image` | Compare `image` with the digest you passed. |
| `somebody other than root can change …` | Give the file and every folder above it to root, without write access for others. |
| `requires a user without privileges` | Start the machine or the command with another user. |
| `the statement says no network, but eth0 is up` | Start the machine without a network, or say `allowlist`. |
| `expected a tmpfs`, `expected space for at least 96 MB` | Mount a larger folder in memory at `scratch`. |
| `no room for a stage: too little space` | Something fills `scratch`. Remove it, raise its `size`, or run fewer checks at once. |
| `no room for a stage: too few places for processes` | Let the machine have at least 1184 more processes, for example with a larger `--pids-limit`, or run fewer checks at once. |
| `this user may not start enough processes` | Raise the user's own limit, `ulimit -u`. |
| `this kernel has no Landlock, or an old one` | Use Linux 6.2 or later, or state `"landlock": false`. |
| `this machine is not virtual` | Only on x86-64: the processor does not call itself a guest. |
| `stage requires a Linux container` | Workspaces, Rust tests, scanners and generated pages need another backend. |

## What stays open

Alchemi can't prove that this is a virtual machine. It believes the statement,
and you answer for that. The [decision record](decisions/0249-enclosing-vm.md)
lists what project code can still see and do inside the machine, how it was
tested, and where it was not. `make check-enclosure` repeats those tests with
your own image.
