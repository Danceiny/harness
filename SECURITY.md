# Security

[简体中文](SECURITY.zh-CN.md)

## What harness protects against

harness is built for one threat: **a capable agent, acting in good faith, that does something irreversible
without asking** — force-pushes a shared branch, drops a remote table, sends a message to a customer, spends
money, publishes a package — or that reports work as done when it is not.

Against that it provides:

- tripwires that stop recognisable irreversible actions before they run, and file a request to the human;
- an authority (approvals, standing grants, the policy file, the accepted project contract) that agent
  sessions are refused access to — at the command line, in the gate, and when the command is handed to
  something that would run or type it elsewhere;
- a Definition of Done decided by commands and recorded evidence rather than by the agent's own account,
  which a repository cannot weaken without the human's yes;
- a task that leaves the agent's hands only on the human's word;
- a record: every request, approval, grant, verification and stop-gate refusal is journaled.

## What it does not protect against

**harness is not a sandbox, and it is not a defence against a hostile agent or hostile input.**

- Tripwires read the command as it is written. A command built at run time (`$(echo npm publish)`, `eval`
  of a variable), a script file run by name, or a program that calls an API itself is not seen. A model that
  sets out to evade them can.
- harness runs as the same operating-system user as the agent. Anything that user can read or write, the
  agent can read or write, including the engineer home. The refusal to let agent sessions approve requests
  is a gate at the hook and at the command line, not an operating-system boundary.
- Telling the human's shell from an agent's rests on the agent tools' environment markers and on process
  ancestry. It stops an agent that tries the obvious; it is not proof of who is at the keyboard.
- The first time harness sees a repository it accepts the project contract it finds there. Review
  `.harness/project.toml` before you adopt a repository you did not write.
- Where an integration is at the `contract` level, nothing is enforced at all: the agent is only told.
- Prompt injection in files, web pages or tool output can steer an agent. harness narrows one consequence
  (an approval counts only as a message of its own typed by the human in the chat, never as text the agent
  read), and cannot prevent the steering itself.

[docs/authorization.md](docs/authorization.md#what-it-does-not-catch) lists the limits one by one.

For real isolation, combine harness with:

- the agent tool's own sandbox and permission system;
- credentials scoped to what the work needs, short-lived where possible — an agent that holds no production
  credential cannot drop a production table, whatever it types;
- branch protection and required reviews on the remote;
- a separate OS user, container or machine for unattended runs.

## What harness itself does with your data

- It makes one network request of its own: an installed release looks for a newer one while you use it, at most
  once an hour, and installs it (→ [updates](docs/updates.md)). It asks GitHub where the latest release is and
  downloads it; nothing about you, your machine or your work is sent beyond what any download shows (your
  address, and the name of the download tool). `HARNESS_UPDATE=off` or `[update] auto = false` ends that.
- An update is held to the checksum published with the release, over HTTPS. That catches a damaged download. It
  does not protect you from someone who can publish releases of this repository: they are not signed.
- Every other request is one you ask for: your `[notify]` command, an OpenViking server, the LoopX CLI,
  `git push` to your own remote, and `harness self update`.
- `harness peer` talks to machines you paired, on the local network, and only when you run it. `peer serve` and
  `peer pair` open port 47391 (TCP, and UDP for finding); you start them, in your own terminal. All memory and lessons
  go to a paired machine, and what it sends is read by your agents: whoever takes over a paired machine can put text in
  front of them. → [your own machines](docs/concepts.md#your-own-machines)
- `harness team` runs only after you set up or join a team in your own terminal. It downloads EasyTier 2.7.2 from
  EasyTier's releases, held to a SHA-256 compiled into harness, and runs it as a service. Only members on the owner's
  signed roster are admitted. What waits on the server is sealed to its receiver; the server sees who sent to whom.
  A member's asks and announcements are read by your agents. → [team network](docs/team-network.md)
- [Aggregate diagnostics](docs/telemetry.md) default to off. Managed installations may require internal reporting. Official collection is disabled in this build.
- Secrets: harness never prints the contents of agent-tool settings files; the OpenViking key is read from
  an environment variable or OpenViking's own configuration file, and harness neither stores nor logs it.
  Evidence records hold the full output of the commands
  you run through `harness verify` and `harness prove` — if a command prints a secret, the secret is in the
  evidence store. The store is in the engineer home, mode 700, and is never committed.
- `harness session import` reads the past sessions the agent tools keep on this machine and links their transcripts
  into the engineer home, for as long as evidence is kept. They hold whatever was said in them, secrets included.
  An import sends nothing, and `harness session forget` drops them (→ [past sessions](docs/sessions.md)).
- `harness session distill` sends digests of past sessions to a model, by way of your own Claude Code or Codex and only
  after your yes. What looks like a secret is taken out first, by its shape: one that looks like nothing in particular
  goes out. `--dry-run` sends nothing (→ [what is sent](docs/sessions.md#what-they-are-worth-remembering)).
- Task records and handoffs **are** committed. Do not put secrets in them; `harness handoff --check` catches
  machine-specific paths, not credentials.

## Reporting a vulnerability

Please do not open a public issue for a security problem. Use GitHub's private vulnerability reporting on
this repository ("Security" → "Report a vulnerability"). You will get an answer within seven days. Reports
about bypassing tripwires by deliberate evasion are welcome as hardening suggestions, and are handled as
ordinary issues: the design does not claim to resist them.

## Supported versions

The latest release line receives fixes.
