---
name: harness-team
description: Set up a Harness team for any organization, provision an SSH host, enroll an owner, prepare private member invitations, or help a member join. Use for team setup, 团队组网, 建队, 批量邀请 and 入队.
---

Run scripts/team.py with Python 3.9+ from this skill. Keep organization data outside the skill.

1. Read project inventory and scope. Compare authorized hosts by role, CPU count, uptime, available memory, IO pressure and disk. Avoid busy machines and shared production roles when possible. Confirm the public endpoint and service account. Never change firewall policy implicitly.
2. Check local and remote Harness versions and team support. For a missing CLI, review the official Danceiny/harness installer and use --release --no-integrate --no-setup with separate --dir and --bin. Set HARNESS_HOME to the dedicated directory and run the remote binary's setup --name team-hub once if absent. Verify user service persistence and TCP/UDP port availability.
3. Use team.py prepare --org ORG --owner LOGIN --host SSH_ALIAS --endpoint HOST[:PORT] --root .team-home --binary .local/bin/harness --plan PATH --github. Paths for root and binary are relative to remote HOME. Use --members LOGIN ... instead of --github for an explicit list. --direct-ssh selects a verified direct route. Use only the authorized roster. Prepare checks both ends, writes a private plan and a terminal launcher. No invitations are issued yet.
4. Present the launcher to the owner. On macOS open the .command file in Terminal when asked to handle setup. Never supply confirmations, run the owner operation as an agent, capture the terminal, or read invitation files. The person confirms the host, native setup, membership and batch. Existing teams must match the remote team ID. For retries keep the plan and private output directory. Expired invitations require a deliberate reissue.
5. Run team.py check PLAN after confirmation. Report local membership, hub and invitation file count separately. Only the human status output verifies live reachability. Never infer delivery from file creation. Use a verified private channel per recipient with authorization. Never put invitation tokens in a shared prompt, issue, agent context or log.

Member prompt for any organization (replace ORG):

> Help me join ORG using Harness. Reuse my engineer, install the official CLI if missing, check team status, and stop on existing membership. If explicitly unenrolled, have me run the private join command in my own terminal and verify the team ID and endpoint before confirming. Do not ask for my code. Check local enrollment afterwards and help me verify server reachability.
