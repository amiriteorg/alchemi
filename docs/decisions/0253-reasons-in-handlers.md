# ADR 0253 — An empty handler can have a reason

The review reports an error handler without code. The
[merged pull requests](0252-merged-pulls.md) had 69 of them. In 39 a comment
says why nothing has to happen, and six more name the state that their call
wanted anyway, such as a deleted file that was gone already. Nobody has to look
at these.

## Decision

An empty handler is no finding if a comment in it gives a reason. A comment on
the line of a closing brace counts too. At least two words have to say more than
"ignore this error":

```ts
try {
  fs.unlinkSync(socket);
} catch {
  // The server may have removed it already.
}
```

These say nothing about the failure and change nothing: `noop`, "intentionally
empty", a TODO, code that somebody turned off, a number of an issue, and a
directive such as `eslint-disable-next-line no-empty`. A directive can have its
reason behind a dash, as ESLint writes it, or behind a colon for Biome.

Python can name the failure itself. A handler needs no comment if it names one
error only, the `try` has nothing but one call, and that failure leaves the call
nothing to do:

| Error | Calls |
| --- | --- |
| `FileNotFoundError` | `remove`, `unlink`, `rmdir`, `rmtree` |
| `FileExistsError` | `mkdir`, `makedirs` |
| `ProcessLookupError` | `kill`, `killpg`, `terminate`, `send_signal`, `pidfd_send_signal` |
| `ChildProcessError` | `wait`, `waitpid` |

A comment spares new code a finding. It doesn't repair one. If the gate has
handed out a finding and the next commit only adds a comment, the task comes
back as refused, and `tampered` says "only got a comment". A person can still
accept the finding by its ID.

The finding doesn't mention that a comment would do, because an agent would then
write one. A loop that silently drops items remains a
`quality.partial-collection` finding whatever a comment says.

## Alternatives

ESLint's `no-empty` takes any comment, also "ignore". That is a way to turn the
rule off and no reason.

Other tools report only handlers that catch everything. Five of the six merged
handlers that hide a real problem name their error.

## Limits

A comment is no proof. A wrong reason passes, and nobody compares it with the
code. The word list is English. A comment in another language that only says
"ignore" can pass as a reason if it has two words or more.

Without `--prior` the gate doesn't know what it reported before, so a comment
settles the finding there. The SwiftSyntax import keeps its own rule.

## Verification and rollback

Run the adapter `handlers` tests, the CLI gate and review tests and
`make check-arena`. To roll back, revert the handler module with its calls in
`review.rs` and in the gate.

## Local measurement

**Merged pull requests.** 24 of the 69 empty handlers are left. The 45 that went
away are the ones with a comment or with a state that was wanted. All six that
hide a problem are still there. The other 18 allow for a program or a connection
that has gone, or the next step tries again.

**Projects that had nothing to do with the rule.** Pydantic, Fastify, Vue and
Vite had 95 empty handlers and have 71 now. No new one came in. We read the 24
comments: 23 give a reason, and one only says that the code "soft fails".
