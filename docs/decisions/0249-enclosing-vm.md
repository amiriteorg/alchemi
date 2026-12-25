# ADR 0249 — Run checks inside the machine around them

Browser journeys, HTTP scenarios and examples run project code. Each of these
stages needed an engine that starts something for it: Docker, Kata through
Docker, or a macOS VM. A pipeline that gives every project a virtual machine and
throws it away afterwards has no engine in there. Mounting a Docker socket into
the machine would hand its host to the code inside, and few hosts offer
virtualization twice. So Alchemi could review such a project but not run it.

## Decision

Add the backend `enclosing-vm`. The machine that Alchemi runs in is the
boundary: it owns the network, and nothing outlives it. Alchemi starts each
stage there as processes of its own. The other backends stay as they are.

**The operator says what the machine is.** `--sandbox-endpoint` names a JSON
file about it, and `--sandbox-image` repeats the digest of its image. No program
can prove from the inside where it runs, so Alchemi never picks this backend by
itself. It only refuses what it can see to be wrong: a root user, another image,
a statement or an interpreter that somebody other than root can change, a
scratch folder outside of memory, a network where there should be none, a kernel
without Landlock, and on x86-64 a processor that does not call itself virtual.
Then nothing runs, and the exit code is 2.

**A supervisor takes everything along.** It is this same program, one process
for each stage. Whatever a stage starts comes back to it, even if it detached
itself. It ends all of that with the stage, at the deadline and when Alchemi is
killed, and it removes the stage's folder. A result only counts if nothing is
left.

**Landlock keeps the answers away from the code.** Alchemi and the code are the
same user in the machine. The kernel lets a stage read the programs of the image
and write to its own folder, and nothing else. It can't open the project, the
contract or the statement, and it can't look into other processes.

**A stage starts with enough room or not at all.** Everybody in the machine
takes places for processes and space for files from the same supply. A program
that gets an error because others took the rest shows nothing about its project.
So a stage needs 160 free places and 96 MB when it starts, as much as Docker
would give it. The kernel counts all threads of a user together. So the limit of
a stage lies above what is there when it starts: by its own 160 and by 1024 that
others may add. A limit of the machine itself, such as `--pids-limit`, has to
lie above that.

**It keeps its room, or it proves nothing.** Each stage writes down how many
threads there may be until it gets no more. A new one waits outside if a running
one would lose its places to it. If others take them anyway, if the space runs
out or if the kernel ends a process for lack of memory, there is no verdict.
Whoever sees that first tells all others. One of them may have got an error, and
there is often enough again by the time that one looks.

**One processor stays free.** A supervisor keeps the one it runs on, and its
stage gets the others. However many processes a program starts, their supervisor
still has time to end them.

**The rules of Docker's stages hold.** The fixed programs, the deadlines and 512
MB of memory are the same. Docker lets a browser journey have 160 threads and
the other stages here 64. In the machine every stage may have 160 processes, and
nobody counts their threads. Node starts a process for each processor when it
runs tests, and a machine can have many. A result carries the scope
`enclosing-vm-npm`. Its snapshot ID also depends on the image, the kind of
network and Landlock, so it can't stand in for a result from elsewhere.

**Stages with needs of their own stay with Docker.** Workspaces, Rust, complete
pytest suites, scanners and generated pages bring mounts, tools or other limits.
They end with an error here.

## Alternatives

- Guess whether this is a virtual machine. On ARM nothing in it says so, and a
  wrong guess would run project code on somebody's computer.
- Use namespaces, as Bubblewrap does. The machine gives its user no capability
  and no new namespaces, and it should stay like that. Landlock needs neither.
- Go without Landlock. A program could read the expected answers and return
  them. An operator with an old kernel can still state `"landlock": false`. The
  results then have an identity of their own.
- Lower the priority of project code, so that a crowd of processes can't slow
  down its supervisor. In a machine where several agents build, the checks would
  then get the least time of all and fail at random.
- Give a stage a lower limit and raise it while others start threads. When
  fourteen checks began together, they were sometimes faster than that, and some
  of them ended without a verdict.
- Only ask whether there is still a free place when a stage ends. A program that
  got an error frees its own by ending, and the crowd that took the rest is gone
  by then. Next to a program that starts threads without end, 37 of 100 checks
  came out as `failed` although nothing was wrong with them.
- Add up the memory of a stage in the same loop that watches it. The kernel
  needs a lock of each process for that. In one crowd out of ten a supervisor
  waited for one between 5 and 22 seconds. Now a thread of its own asks, and
  nobody waits for it.
- End all processes of a stage with one signal. Five hundred that end in the
  same moment block each other in the kernel. This took up to 18 seconds. One
  after the other they need a tenth of a second.

## Limits

The statement and the flag of the processor are no attestation. Whoever starts
the machine vouches for it.

Alchemi sets no rule for the network. An allowlist is enforced outside of the
machine. The browser program stops requests, but a page can still open
connections, for example with `preconnect` or WebRTC. Only the machine's network
keeps those in.

Other processes of the same user can change a stage's folder while it runs. Give
checks a user of their own if an agent works in the machine at the same time.

A stage still sees the command lines of other processes and how many files they
have open. It can change the mode and the times of its user's files, though not
what is in them. It can reach servers on the machine's loopback interface and
use any socket file that is open to its user. Shared memory and message queues
of System V stay until the machine ends. On kernels before Landlock's version 6,
or without Landlock, a stage can also send signals to the user's other
processes.

Memory, places and space are looked at ten times a second and once at the end. A
shortage that comes and goes within a tenth of a second can still change a
result. Nothing limits a stage's share of the processors, except that it leaves
one alone. If somebody kills the supervisor itself, its processes stay until the
machine ends, and its folder until a stage at least a minute later removes it.

While a stage runs, others can add 1024 threads until it ends without a verdict,
and new stages stay out from 864. A browser journey has about 140 threads and a
run of Node's tests about 25. So seven journeys or 40 runs fit together. With
more of them, some may have to run again.

The processes of a crowd can leave their group and take back the free processor.
Then its supervisor needs seconds to end them, and it gets ten. In a container
with a quota for its processors, or on a very busy host, such a crowd can
outlast that. The check has no verdict then, and the rest stays until the
machine ends.

A program that writes to `/tmp` or `/dev/shm` by name fails under Landlock. It
has to use the temporary folder that its platform names. Python's locks between
processes need `/dev/shm`.

## Verification and rollback

Run the suites of [ADR 0048](0048-sandbox-runners.md) and the tests of the
sandbox crate on Linux. Then run `make check-enclosure` with a static Linux
build and an image from [this recipe](../../tools/enclosure.Dockerfile). It
checks every kind of stage, watches a second machine for connections, kills
Alchemi and its supervisor, and starts crowds of processes. By default Docker's
containers with four processors of their own stand in for machines. With
`ALCHEMI_ENCLOSURE_ENGINE=container` on Apple silicon each of them is a virtual
machine. Take away one check at a time and confirm that a test fails.

To roll back, leave the option out. Nothing else uses this code.

## Local measurement

All twelve tests passed on 25 December 2026 on an Apple M5 Pro, in 97 seconds
with Docker 29.10.1 and in 95 seconds with virtual machines of Apple's
`container` 1.7.1. Both ran at the same time, next to other work. The kernel of
these machines is Kata's 6.18.56. In an emulated x86-64 machine with Linux
6.18.71, Python and Node checks came to their results, a wrong answer failed,
and a crowd left nothing behind. A run on Kata with Cloud Hypervisor is still
open.

The 27 suites of the command line that use Docker also ran in the stand-in, with
this backend instead. Of 187 tests 176 passed. Ten of the others check what
happens without an engine, and one needs a stage that stays with Docker.

In a machine without a network, neither a program nor a page reached a second
machine that listened for them. In a machine with a way to that one, the same
code reached it over TCP, UDP and WebRTC.

Eight kinds of crowds ran ten times each, in machines with four processors.
Seven of them multiply, leave their group, sleep, start threads, pass their work
on or raise their limits. The longest of these checks took 0.65 seconds until
nothing was left. The eighth also fights for all processors and needed up to 5.5
seconds. In a container with four processors these two times were 1.3 and 7
seconds, and with a quota of four 4.5 and 11 seconds.

Innocent checks ran next to a program that takes all places, all space or all
memory. Of 1,440 in a real machine none came out as `failed`. They passed or had
no verdict.

Checks of the same kind began together in a machine with four processors and 3
GB: seven browser journeys, 24 runs of Node's tests, 24 small npm projects and
60 runs of Python's tests. Each came to its known verdict. While 150 busy loops
outside of a container came and went, fourteen checks with 50 threads each
passed in 24 of 24 runs. Thirty at once were too many for a machine: 84 of 150
had no verdict, and the others passed.
