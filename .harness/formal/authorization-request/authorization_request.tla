---- MODULE authorization_request ----
\* The lifecycle of an authorization request in rust/src/auth.rs.
\* States: needs-plan, pending, approved, denied, used, withdrawn, expired, unconfirmed.
\* The model checks that an approval is spent at most once and that terminal states never reopen.
EXTENDS Integers, Sequences

VARIABLE state, spent

States == {"needs-plan", "pending", "approved", "denied", "used", "withdrawn", "expired", "unconfirmed"}
Terminal == {"denied", "used", "withdrawn", "expired", "unconfirmed"}

\* A red line or a remote change starts in needs-plan; an ordinary request starts pending.
Init == state \in {"needs-plan", "pending"} /\ spent = 0

\* auth::plan: needs-plan -> pending
Plan == state = "needs-plan" /\ state' = "pending" /\ spent' = spent
\* auth::decide(approve): pending -> approved (approved is spent when the action runs)
Approve == state = "pending" /\ state' = "approved" /\ spent' = spent
\* auth::decide(native approve) / confirm_native: pending -> used, spending the approval
ApproveNative == state = "pending" /\ state' = "used" /\ spent' = spent + 1
\* auth::decide(deny): pending -> denied
Deny == state = "pending" /\ state' = "denied" /\ spent' = spent
\* auth::spend_request / spend_covered: approved -> used
Spend == state = "approved" /\ state' = "used" /\ spent' = spent + 1
\* auth::withdraw: needs-plan, pending or approved -> withdrawn
Withdraw == state \in {"needs-plan", "pending", "approved"} /\ state' = "withdrawn" /\ spent' = spent
\* auth::normalise: a request past its TTL expires
Expire == state \in {"needs-plan", "pending", "approved"} /\ state' = "expired" /\ spent' = spent
\* auth::settle_native: an unanswered native prompt -> unconfirmed
Unconfirmed == state = "pending" /\ state' = "unconfirmed" /\ spent' = spent
\* Terminal states do not move.
Done == state \in Terminal /\ UNCHANGED <<state, spent>>

Next == Plan \/ Approve \/ ApproveNative \/ Deny \/ Spend \/ Withdraw \/ Expire \/ Unconfirmed \/ Done
Spec == Init /\ [][Next]_<<state, spent>>

TypeOK == state \in States
AtMostOnce == spent <= 1
====
