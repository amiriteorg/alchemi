# 0047. Cite both ends of a specialist finding

Accepted for the local CLI.

## Decision

`inspect` builds an ephemeral graph from the same source selection as
[index](0046-incremental-graph.md). The adapter observes each parsed call
once and keeps syntax annotations in memory. An explicit route handler
reference also gets an edge for this analysis. The CLI links annotations
by file, declaration line and symbol. Unresolved or ambiguous callees
cannot support a finding. Re-reading the sources before writing JSON
catches changes during analysis. No persistent graph format changes.

Every finding has two numbered sites. The first is a call or registration.
The second is a declaration with the relevant expression in that function,
or the handler declaration itself. For a top-level registration the first
symbol is the receiver and method, and its definition line is the registration.
Scope by either site. The diff selects current files and does not compute
introduced findings. Use `review` to compare snapshots.

These are syntax hints. The graph approximates imports, lexical scope,
overloads and target membership. It cannot establish runtime dispatch,
middleware effects, the cost of a call or whether a wrapper is required
for compatibility. A confidence of one describes the syntax match alone.
The passes never mark behavior verified, execute project code or propose patches.

## Optional triage

The CLI accepts one operator-selected Unix socket per active pass.
Use a trusted private directory outside the checkout. The operator owns
the server, model, socket permissions and logs. A local process with
write access there can replace the server. No endpoint comes from
repository configuration, and the CLI does not start a server, load
weights, follow redirects or use TCP.

The pure Rust router uses existing serde dependencies. Its entire input
for a decision is the pass and two flags describing file boundaries and
multiple references. Each invocation memoizes decisions for identical
inputs. The model sees fixed statements with site numbers, two allowed
next steps and an abstention option. Only host-authored text appears
in results. There is no model-driven discovery, severity change or
suppression. The model cannot issue commands or supply edits.

The transport targets [llama-server](https://github.com/ggml-org/llama.cpp/blob/1579b0254/tools/server/README.md)
`POST /completion` with a JSON schema and a 64-token generation limit.
Require an HTTP/1.1 200 response with a single exact content length and
at most 32 KiB including headers. Reject partial completions, more than
768 reported input tokens, unknown actions, extra answer fields and
missing, duplicate or invented citations. Wait up to eight seconds per
request and twenty seconds overall. The per-invocation budget covers
attempts, including failures. No persistent cache or shared billing limit.
An unavailable decision or exhausted budget preserves all findings,
sets `triageIncomplete` and exits 2. Abstention is a complete decision.

## Verification and rollback

Run `cargo test --locked -p alchemi-cli --test inspect --test router --test arena --test index`
and `cargo test --locked -p alchemi-router`. The specialist Arena embeds
six files with eight labeled sites and controls. It compares exact
rule, file and line across 21 timed passes with models off. Integration
tests independently check target symbols and lines. This measures a
small regression corpus only. It does not evaluate model quality.

Omit the model flags to disable all triage. Omitting `inspect` and
`arena run --specialists` leaves prior commands and stored indexes unchanged.
