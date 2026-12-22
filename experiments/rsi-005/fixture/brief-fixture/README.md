# brief-fixture

A minimal repository used by the offline `harness rsi compare` fixture for RSI-005.

The fixture task's DoD check runs `harness brief --source resume` with the arm binary and
checks that the brief keeps its tail line. The base binary (budget 1500) drops the tail; the
candidate binary (budget 2000) keeps it. No model is called: `scripts/fake_agent.sh` simulates
the engineer deterministically.
