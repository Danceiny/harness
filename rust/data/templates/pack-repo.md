# Pack repository bootstrap

Printed with `harness template pack-repo`, filled in by hand. A creator command is planned for 0.5.
For **non-universal** (org) packs only — not for universal playbooks (those stay in
Danceiny/harness `src/harness/data/`). Org bodies live in this git repo; harness **manages**
`pack sync`, `manifest.toml`, checkouts under `$HARNESS_HOME/packs/org/…`. Not in product repos.

## manifest.toml (org root)

```toml
[org]
id = "<org-id>"
# packs_repo is this repository's remote URL once published

[[pack]]
id = "<first-pack-id>"
kind = "domain"   # craft | stack | domain
scope = "custom"  # domain only: shared | custom
path = "domains/custom/<name>"
# extends = ["payments"]   # when scope = custom
```

## Layout (layered, MECE)

```text
<pack-repo>/
  manifest.toml          # 5–9 pack ids per org level where possible
  craft/
  stacks/<stack-id>/
  domains/shared/<domain-id>/
  domains/custom/<line-id>/
    bindings/            # product/partner nouns only
  README.md
```

See docs/org-layers.md — products pin a **subset** of domain ids in project.toml.

## Product pin (reference)

```toml
# .harness/project.toml in a product repo
[packs]
remote = "git@example.com:<org>/<pack-repo>.git"
rev = "<tag-or-commit>"

[domains]
ids = ["<pack-ids>"]

[stacks]
ids = ["go"]
```

Replace placeholders; commit the new repo; never commit pack bodies into Danceiny/harness.