# Security

## What harness protects against

harness is built for one threat: **a capable agent, acting in good faith, that does something irreversible
without asking** — force-pushes a shared branch, drops a remote table, sends a message to a customer, spends
money, publishes a package — or that reports work as done when it is not.

Against that it provides:

- tripwires that stop recognisable irreversible actions before they run, and file a request to the human;
- an authority (approvals, standing grants, the policy file) that agent sessions are refused access to;
- a Definition of Done decided by commands and recorded evidence rather than by the agent's own account;
- a record: every request, approval, grant, verification and stop-gate refusal is journaled.

## What it does not protect against

**harness is not a sandbox, and it is not a defence against a hostile agent or hostile input.**

- Tripwires are patterns over commands, paths and tool names. A model that sets out to evade them —
  through an interpreter, an encoded command, a script it writes and then runs — can.
- harness runs as the same operating-system user as the agent. Anything that user can read or write, the
  agent can read or write, including the engineer home. The refusal to let agent sessions approve requests
  is a gate at the hook and at the command line, not an operating-system boundary.
- Where an integration is at the `contract` level, nothing is enforced at all: the agent is only told.
- Prompt injection in files, web pages or tool output can steer an agent. harness narrows one consequence
  (an approval counts only as a line typed by the human in the chat, never as text the agent read), and
  cannot prevent the steering itself.

For real isolation, combine harness with:

- the agent tool's own sandbox and permission system;
- credentials scoped to what the work needs, short-lived where possible — an agent that holds no production
  credential cannot drop a production table, whatever it types;
- branch protection and required reviews on the remote;
- a separate OS user, container or machine for unattended runs.

## What harness itself does with your data

- It makes no network request of its own. The exceptions are the ones you ask for: your `[notify]`
  command, an OpenViking server, the LoopX CLI, `git push` to your own remote, and `harness self update`,
  which pulls this repository.
- No telemetry.
- Secrets: harness never prints the contents of agent-tool settings files; the OpenViking key is read from
  an environment variable or OpenViking's own configuration file, and harness neither stores nor logs it.
  Evidence records hold the full output of the commands
  you run through `harness verify` and `harness prove` — if a command prints a secret, the secret is in the
  evidence store. The store is in the engineer home, mode 700, and is never committed.
- Task records and handoffs **are** committed. Do not put secrets in them; `harness handoff --check` catches
  machine-specific paths, not credentials.

## Reporting a vulnerability

Please do not open a public issue for a security problem. Use GitHub's private vulnerability reporting on
this repository ("Security" → "Report a vulnerability"). You will get an answer within seven days. Reports
about bypassing tripwires by deliberate evasion are welcome as hardening suggestions, and are handled as
ordinary issues: the design does not claim to resist them.

## Supported versions

The latest release line receives fixes.
