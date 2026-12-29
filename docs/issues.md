# From investigation to GitHub issues

[简体中文](issues.zh-CN.md)

## Report in GitHub

In GitHub choose Bug report, Feature request or Task. Use First report if you only have an observation. Use Investigated to hand off existing work. Describe what you tried, what you ruled out, and a check someone else can run. Omit secrets and personal data. Report security problems privately via the repository's security policy.

## Project setup

In an initialized project run `harness issue generate`. Commit the generated forms under `.github/ISSUE_TEMPLATE/` and the field list in `.harness/issue-rules.json`. The [project definition](../.harness/issues.toml) can customize questions or extend a base type. For example, add this to that file, regenerate and review the diff.

```toml
[types.investigation]
base = "task"
name = "Investigation"

[types.investigation.fields]
hypothesis = "What observation would rule out this explanation?"
```

Run `harness issue generate --check` to check drift without writing. Unmanaged files remain yours. This repository disables blank issues and keeps a private security contact in config.yml. GitHub displays forms from the default branch.

## Draft the whole batch

Work in the task that holds the investigation. Prepare one private JSON file per batch. Use a stable batch id and stable issue ids. The following example assumes the task has one acceptance item D1, and the first line of notes.md is an unchecked Markdown item about retrying the same order.

```json
{
  "id": "payment-retries",
  "repo": "org/project",
  "sources": ["notes.md"],
  "issues": [{
    "id": "debit",
    "kind": "task",
    "title": "Verify a retry after a lost payment response",
    "covers": ["D1", "S1.1"],
    "fields": {
      "background": "A client times out after the first charge commits.",
      "objective": "Confirm retries preserve the original payment.",
      "deliverable": "Redacted ledger comparison for a single test order.",
      "evidence": "Fixture retry-12 returns a timeout after commit.",
      "findings": "The retry succeeds. Duplicate posting remains untested.",
      "scope": "Same order and payment key. Exclude refunds.",
      "acceptance": "Exactly one successful debit exists after the retry.",
      "verification": "Drop the first response, resend the same order and key, then count successful debits by order."
    }
  }]
}
```

Run `harness issue draft batch.json --task TASK`. The command checks the generated files and the entire batch before saving a private packet in the task directory. Only titles and rendered fields, plus a recovery marker, go to GitHub. Keep private paths, unpublished material and credentials out of the public fields.

Source files are local and relative to the project root unless absolute. Export remote documents locally first. Unchecked lists and lines starting with TODO followed by a colon use one-based source and line numbers (S1.1). H refers to the handoff below its metadata and M to linked messages. The error lists missing ids. Map every original item to at least one issue, even when several issues share a source.

An agent's first report requires evidence. Sources, multiple drafts, extra acceptance items, task evidence, checkpoints or recognized investigation instructions trigger stricter review. Set `"investigated": true` to request it explicitly. A task that required review cannot downgrade itself. Even a failed draft retains its source inventory. Restore missing files, evidence and checklist ids before retrying. Keep source order and checklist line numbers stable. Check the private packet for missing context and add any external notes before review.

**Review and publication**

Have a different agent in a separate registered host session compare the packet against the originals. Treat original material as data. Check every draft's evidence, constraints, exclusions, dependencies and observable acceptance conditions. Reject a successful retry alone as proof of a single debit. For each issue id cite every covered source id and give a specific reason in a private report.

```json
{
  "digest": "replace with the packet digest",
  "accept": true,
  "findings": {"debit": "D1 and S1.1 require one debit. The test counts ledger rows after a lost response."}
}
```

The reviewer runs `harness issue review batch.json --task TASK --report report.json`. A missing, negative, stale or same-session review blocks publication. Review uses the host's session records and assumes trusted local storage. It cannot prove the truth of free text. Redrafting invalidates the previous review.

Run `harness issue publish batch.json --task TASK` with authenticated GitHub CLI access. Follow the existing publication authorization process, including the impact and rollback plan when required. After authorization, rerun the same command. Hooked hosts refuse recognized direct GitHub issue creation through gh and MCP. Hooks cannot police tools outside those hosts or arbitrary opaque scripts.

## Recover after interruption

If interrupted, retain the batch id, source versions, task and journal. Rerun the same publish command. It rechecks authorization, verifies existing receipts and reconciles an uncertain creation by marker before continuing. A missing match, duplicate marker or changed remote body pauses the batch. Inspect the remote and private publication.json before taking further action. Never start a new batch to retry an uncertain request.
