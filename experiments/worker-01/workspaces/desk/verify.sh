#!/bin/sh
# The helpdesk workspace's verification gate: reply.md and faq.md obey the reply rules.
set -e
python3 check_reply.py
