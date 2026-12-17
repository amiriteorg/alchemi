# ADR 0210 — Schedule static reviews of Forgejo pull requests

A self-hosted team can run [one command](../../tools/forgejo-poll.mjs) on
a timer without building a webhook service or handing credentials to CI
scripts in a pull request. The unit of work is one trusted repository.
Each poll rechecks every eligible pull, including unchanged tips.

## Trust and selection

The operator supplies the HTTPS installation URL, exact owner and repository
name, repository ID, bot ID and a dedicated private local directory. Inject
the bot token at runtime. Restrict its repository access and protect the
scheduler, PATH, process environment, state directory and parent directories.
Use one scheduler and serialize all other writers with it. An atomic
`poll.lock` directory prevents overlapping jobs sharing the same state.

Check the authenticated user and unarchived repository before discovery.
Require two matching selections from the open pull list, including skipped
IDs and reasons. Require consistent X-Total-Count, unique numbers and IDs,
at most 100 open pulls and at most 50 entries per page. Fail before Git on
ambiguous or incomplete listings. Skip drafts, bot-authored pulls, forks
and Alchemi repair branches. A deleted source with unknown identity stops
discovery. A newly opened pull after discovery waits for the next poll.

Fetch the selected SHA-1 tips with full ancestry once into a fresh private
repository. Pass authentication only to the API client and the URL-scoped
Git fetch environment. Disallow redirects, prompts, other Git protocols,
templates and recursive submodules. Never check out a tree. Run the trusted
CLI without the token and compare each head to its merge base. No execution
inputs, repair permissions or sandbox access are accepted.

Revalidate the selected pull ID, author, eligibility, branch names, repository
IDs, names and tips around review and before each write. Use the existing
[Forgejo adapter](0061-self-hosted-forge-reviews.md) for comment ownership,
publication limits and status confirmation. Publication is opt-in. A race
remains between the final read and write. An interrupted or uncertain write
may have reached Forgejo. Inspect the bot comment and head status before
retrying. Never infer delivery from a local artifact.

## Consumption and recovery

The version 1 JSON summary contains repositoryId, botId, run, startedAt,
durationMs, code and pulls ordered by number. Each entry identifies the
pull by number and pullId. A skipped entry carries a reason. Other entries
record head, base, code and publication. Completed reviews include verdict,
finding count and unverified behavior. An error identifies the stage that
failed. Publication is off in preview, withheld before a write, unconfirmed
after an attempt without complete confirmation, or confirmed after the
adapter and final checks succeed. A previously confirmed matching summary
can be reused without writing.

The highest code wins. Zero includes empty polls and skipped pulls. One
requires review or indicates a block. Two means incomplete, even if another
pull succeeded. Shared discovery or acquisition failures exit 2 without a
summary. Consume only the current run's atomically renamed report.json.
Keep stdout and all run files private. A numbered folder can contain local
artifacts even when publication fails. Reports do not authorize execution.

Use a disk quota and an operator retention policy. The 15-minute shared
deadline, two-minute fetch limit and bounded API responses do not bound
Git history size. The worker removes temporary Git objects on normal exits
and releases the lock on handled failures. After a hard stop, disable the
timer, verify no worker or Git child is running, secure residual objects
and incomplete directories and remove the abandoned lock before restarting.
To roll back, disable the timer and revoke the token. Existing statuses,
comments and local reports remain.

## Verification

Run `make check-ci check-review check-github-review check-mcp check-forge-runtime`
and `make check-forgejo-live check-forgejo-fix-live` with the fixture images.
The poll tests use real Git and CLI reports with controlled API changes.
The isolated Forgejo 17 test exercises discovery, preview, publication,
deduplication and a changed head over container loopback. It substitutes
the HTTPS transport and does not establish production permissions, TLS,
proxy behavior or scheduler configuration.
