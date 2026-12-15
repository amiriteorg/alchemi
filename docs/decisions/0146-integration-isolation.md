# ADR 0146 — Compare one integration setting at a time

## Context

Two environments can exercise the same Python tests and produce
different results. Comparing their totals cannot distinguish an
unavailable fixture from a permission problem or an image dependency.
Operators need an experiment with a fixed revision and collection.

## Worker

Add `--py-isolation` to the [private integration batch](0143-integration-handoffs.md).
Require an explicit `isolation` entry in the pinned batch plan. Keep all
existing permissions separate. The static worker and MCP clients have
no authority to request experiments. An ordinary selection or report
cannot supply the alternate image or any input.

Require a fully passing integration at the approved commit. Select one
approved test file. If the integration names several, require an exact
test path. Each original integration file already ran on its own.
Start each comparison from a fresh copy of the same operator plan.
Change only the image to a second operator-pinned local image, remove
temporary command support, remove the package group or omit one named
fixture. Never add a file. Limit fixture choices to four. Operators
must trust both images with every input in the plan and all enabled
permissions.

Check the private plan and digest before and after the comparisons.
Use the same [integration validator and isolated runner](0142-scheduled-integrations.md)
for each derived plan. Preserve both attempts, minimum count and suite
identity. A different collection, missing observation, inconsistent
report or runner error withholds that comparison and keeps available
siblings. All requests are bounded by seven comparisons per project,
each with a one-minute planning limit and a three-minute execution limit.
Keep existing end-of-batch ID, tip and freshness checks.

## Interpretation and delivery

The separate receipt in `isolation/NAME.json` binds to the original
integration export by digest and to the chosen selection ID. The
summary pins its exact bytes and ordered setting labels. Check all
trial counts, distinct IDs, allowed settings, collection and repeated
outcomes before showing comparisons. Withhold an invalid export without
discarding the original results. Include only the reviewed test path,
counts, failure locations and setting labels in the agent projection.
Fixture numbers follow the private input list. The standalone queue
omits the test path and line details without file review.

An observed trial may expose a failure or skip. The comparison answers
whether the same collection behaved differently under deliberate
changes. It does not contribute to passed test counts, replace any
primary gate or prove a cause outside that experiment. Missing comparisons
keep the batch incomplete with exit 2. A failed or skipped diagnostic
trial that repeated on the expected collection is an observation.
Its underlying verdict remains in the private receipt. No new proof
or execution permissions result from it.

One image can change several tools. An input may mask another failure.
The observations cannot be summed or used to infer which cases skipped.
The operator must protect both the worker and the handoff transport.
Digest checks detect mixed files but cannot authenticate a producer.

## Compatibility and rollback

Use updated readers before enabling isolation. Older readers might omit
the comparisons or refuse new metadata. Existing batches need no changes.
Remove the extra option and plan entries, review the new digest and rerun
to roll back. Exercise the 0143 and 0144 suites with real guests. Include
mixed approvals, reordered settings, changed collections, partial results,
private inputs and agent views without a Docker socket.
