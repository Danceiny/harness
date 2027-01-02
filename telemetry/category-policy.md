# Limiting telemetry categories

An administrator can restrict a device, workspace or private organization profile to a subset of categories. For example, add this field to an existing trusted device rule, workspace rule or private organization release profile.

```json
{ "categories": ["basic", "operations", "mission"] }
```

- Use distinct names from `basic`, `operations`, `mission`, `surfaces`, `business`, `effort`. Include `basic`. Unknown names, duplicates, null and empty lists invalidate the profile. Use the existing deny policy to block all managed uploads.
- Omitting the field preserves the existing ceiling of six categories. A ceiling cannot add to voluntary consent. Keep the same profile when adding metrics within approved categories.
- On managed devices, the most specific matching workspace chooses the route. Device and matching ancestor restrictions accumulate. A denied parent always blocks the child. Changing the managed file creates a separate local scope, so prior pending data cannot follow a new policy.
- Upgrade clients before adding this field. Older clients reject unknown fields. If the private organization profile also has a legacy mirror, apply equivalent restrictions on both routes or revoke the legacy receiver key before relying on narrower restrictions. Check that each member can read the intended configuration. Never grant access to unrelated private files just to provide telemetry.
- Check aggregate delivery after the change. A successful upload says nothing about how many people contributed.

For an already connected organization, run `harness telemetry enable --all` in your own terminal to select the categories currently allowed at that destination. This cannot enroll a disconnected installation or follow an endpoint change. A comma-separated list always replaces the selection. Check the effective count and missing categories after changes.

For DoD and closure diagnosis, `harness telemetry preview` shows local classified results. Only the operation rows op_dod_check and op_done use request_ok for returned verdicts, dod_ok for positive verdicts, denied for refusals or pending authorization, and request_error for other errors. Historical failures remain unclassified. The command exit code and original counters are unchanged.
