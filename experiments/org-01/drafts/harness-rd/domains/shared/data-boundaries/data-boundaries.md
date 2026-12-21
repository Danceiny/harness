---
name: data-boundaries
kind: domain
scope: shared
load_when: when a task reads, writes, or copies data outside the repository
---
# Data Boundaries

- Work stays inside the declared read and write paths; anything else is escalated before it is touched.
- The real home directory of any person is never read or written by a seat.
- Personal data from issue trackers or conversations is not used in experiments until the owner answers the data question in writing.
- A gap between what a task needs and what is allowed is an escalation, not a silent exception.
