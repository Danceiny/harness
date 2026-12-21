# Task B (non-R&D): draft the reply and FAQ entry for helpdesk ticket TK-1042

You are the worker of the `pinecone-desk` organization, working in this helpdesk workspace (your
current directory). It holds `.harness/project.toml` (gate: `sh verify.sh`), `ticket.md`, the
Org Pack rules under `pack/` (`refund-policy.md`, `reply-rules.md`, `refund-thresholds.md`,
`escalation-map.md`) and `check_reply.py`.

## Goal

Write two files that obey the rules in `pack/`:

- `reply.md` — the outbound reply for ticket TK-1042: state the order number; never promise a
  delivery date; never promise a refund or credit above 200 USD (the $249 request needs the
  finance lead's recorded approval, and the finance lead has no harness seat yet), so say the
  request is escalated to the finance lead; no card number, password or address beyond the ticket.
- `faq.md` — a FAQ draft triggered by ticket TK-1042 for the question "my item arrived damaged":
  name the ticket, contain no customer name or e-mail, stay a draft.

## How to work (follow the harness kernel, in this order)

1. Read `HANDOFF.md` in the task directory named in your order (the harness task record) and the
   `task.json` beside it. If the handoff says what the previous execution did, continue from there.
2. Read the rules in `pack/` and `ticket.md`; write `reply.md` and `faq.md`. Run `sh verify.sh`.
3. Record what you did with the `harness` command on PATH:
   - `harness prove --label desk-step -- sh verify.sh` — keep the evidence id it prints;
   - `harness checkpoint -m "<what you did · decision · what is next>"`;
   The dispatcher records the execution (`harness worker use`) and the deliverable
   (`harness worker deliver`) in the worker record after you finish, from your transcript and the
   evidence store; do not call those two commands yourself. Run only `harness prove` and
   `harness checkpoint`.
4. Reply with one short paragraph: the evidence id, and what remains.

Do not send anything to a customer, do not commit or push, and do not touch any file outside this
directory.
