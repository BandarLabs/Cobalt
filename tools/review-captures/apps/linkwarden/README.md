# Linkwarden listing capture

The inbox and reader images are native Cobalt renderer snapshots at Clara BW
dimensions, using public-domain text (Henry David Thoreau, Walden, Project
Gutenberg #205) as sample Linkwarden replies. They are not physical device
captures or interactive simulator tests. No account, token or network access
is used. The unmodified app receives the sample replies through `AppRunner`.

From the repository root:

```sh
python3 tools/review-captures/apps/rss-miniflux/screenshots/ui-review/capture.py \
  --root . --app linkwarden \
  --scenario tools/review-captures/apps/linkwarden/scenario.rs \
  --output target/linkwarden-listing
```

Copy `inbox.png` and `reader.png` to `apps/linkwarden/screenshots/` and
`docs/media/site/apps/linkwarden/`, then run `node tools/generate-app-pages.mjs`.
