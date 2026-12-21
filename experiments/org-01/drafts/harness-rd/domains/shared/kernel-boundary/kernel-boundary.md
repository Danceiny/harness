---
name: kernel-boundary
kind: domain
scope: shared
load_when: when adding rules, templates, or org-specific knowledge to any repository
---
# Kernel Boundary

- The universal kernel repository holds only universal playbooks and templates; organization-specific knowledge lives in org packs.
- A change that adds a company name, a team name, a path specific to one repository, or a local exception to the kernel is rejected in review.
- Org packs extend shared domain ids and bind their nouns in `bindings/` files, never by editing shared bodies.
- When a rule seems universal, it is proposed to the kernel in its own change with evidence that at least two organizations need it.
