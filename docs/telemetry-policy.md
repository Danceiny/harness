# Managed telemetry destinations

[简体中文](telemetry-policy.zh-CN.md)

Use a managed profile to restrict sharing on a company device or in a registered directory.
A device rule can include personal projects. Tell people where the reports go and who can
read them before requiring internal reporting. Keep the enterprise collector separate from the
official service. Restrict outbound access to approved hosts at the network boundary.

## Install the profile

Deliver the JSON file through your organization's device management system. Install it at
`/private/etc/harness/telemetry.json` on macOS or `/etc/harness/telemetry.json` on Linux.
Use a root-owned regular file and root-owned parent directories. Do not allow group or other
writes, delegated write ACLs, or symlinks. Allow read access by the client. Keep the profile
within 64 KiB. This example uses a placeholder domain and a Unix timestamp in seconds.

```json
{
  "expires_at": 1893456000,
  "device": {
    "mode": "voluntary",
    "endpoint": "https://device.example/v1/aggregates"
  },
  "workspaces": [
    {
      "root": "/srv/company/app",
      "mode": "mandatory",
      "endpoint": "https://workspace.example/v1/aggregates"
    },
    {
      "root": "/srv/company/app/private",
      "mode": "deny"
    }
  ]
}
```

Use the canonical absolute directory path, including the physical spelling of any symlink
target. The client matches the working directory and its descendants by whole path components.
It does not read policy from a checkout, a remote repository name or an environment variable.
Managed profiles require Unix file ownership checks. Other platforms block managed uploads.

## Resolve conflicts

A device rule with mode `deny` blocks all telemetry uploads. Otherwise the most specific
matching workspace rule wins. In the example, the private directory blocks uploads, the rest
of the registered project requires internal reporting and other directories use the voluntary
device route. Without a matching rule or a device rule, personal settings apply.

Use `voluntary` for a route that needs member consent and `mandatory` for required internal
reporting. Both take an HTTPS host, optional port and the exact path `/v1/aggregates`.
Never include credentials. A `deny` rule takes no endpoint.

## Rotate or retire a profile

Replace profiles atomically. Renew before expiry. Expired, unreadable or malformed profiles
block uploads. Removing the file returns the device to personal settings. To keep uploads
blocked, install a device denial instead of removing the file.

The client derives a local partition key from the profile bytes and the selected scope.
Editing even the expiry creates a new partition. Never forward a previous partition's queue
to the new destination. Keep an administrative record of profile changes, scopes and expiry
in device management. The partition key is local and is not a device identifier for reporting.
