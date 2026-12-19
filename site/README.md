# Alchemi website

The root and [guide](https://alchemi.sh/guide) are static HTML with local CSS
and two WebP sizes of the supplied Alchemi mark. JavaScript
enables switching examples and copying commands. All examples and commands
remain readable without it. The site has no repository access, upload endpoint,
analytics or runtime dependencies.

From the repository root, use Node 22+ and the pinned Rust toolchain.

```sh
make build
node site/check.mjs
npx --yes wrangler@4.173.1 deploy --config site/wrangler.jsonc --dry-run
```

The check compares each example with the current CLI and fixtures. It also
checks local links, versioned download URLs, guide commands and the list of
public files. Before changing versions, compare the filenames with the published
GitHub Release and update both pages and the assertions in `check.mjs`.
Verify both archives against their signed statements before updating the
[Homebrew formula](https://github.com/amiriteorg/homebrew-tap/blob/main/Formula/alchemi.rb).
Test `brew install amiriteorg/tap/alchemi` and `brew test amiriteorg/tap/alchemi`
in a fresh Homebrew installation before advertising the new version.

Only files under `site/public` are published. To reproduce the shipping
walkthrough use the
[Docker setup](../README.md#run-examples) and the [repair steps](../README.md#verify-a-repair).

Check fragment navigation in WebKit with the cache enabled. In a short
viewport, follow **Guide**, go back and immediately follow **Verify** with Enter. The verification heading should be visible. Scroll
down, navigate away and go back to check that history restores your place.

For an approved production update, select the Cloudflare account that owns
the zone via `CLOUDFLARE_ACCOUNT_ID` and run the same Wrangler command without
`--dry-run`. Wrangler (MIT or Apache-2.0) is an external deployment tool.
No account IDs or credentials belong in the repository. Verify both pages,
the 404 response and the security headers after deployment. To revert content,
redeploy the previously reviewed site revision using its Wrangler config.
