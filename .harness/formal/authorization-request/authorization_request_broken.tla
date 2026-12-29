---- MODULE authorization_request_broken ----
\* The same model as authorization_request.tla with one seeded fault: Spend also fires from "used",
\* so a used approval can be spent a second time. AtMostOnce must fail on this variant.
EXTENDS Integers, Sequences

VARIABLE state, spent

States == {"needs-plan", "pending", "approved", "denied", "used", "withdrawn", "expired", "unconfirmed"}
Terminal == {"denied", "used", "withdrawn", "expired", "unconfirmed"}

Init == state \in {"needs-plan", "pending"} /\ spent = 0

Plan == state = "needs-plan" /\ state' = "pending" /\ spent' = spent
Approve == state = "pending" /\ state' = "approved" /\ spent' = spent
ApproveNative == state = "pending" /\ state' = "used" /\ spent' = spent + 1
Deny == state = "pending" /\ state' = "denied" /\ spent' = spent
\* Seeded fault: an already used approval can be spent again.
Spend == state \in {"approved", "used"} /\ state' = "used" /\ spent' = spent + 1
Withdraw == state \in {"needs-plan", "pending", "approved"} /\ state' = "withdrawn" /\ spent' = spent
Expire == state \in {"needs-plan", "pending", "approved"} /\ state' = "expired" /\ spent' = spent
Unconfirmed == state = "pending" /\ state' = "unconfirmed" /\ spent' = spent
Done == state \in Terminal /\ UNCHANGED <<state, spent>>

Next == Plan \/ Approve \/ ApproveNative \/ Deny \/ Spend \/ Withdraw \/ Expire \/ Unconfirmed \/ Done
Spec == Init /\ [][Next]_<<state, spent>>

TypeOK == state \in States
AtMostOnce == spent <= 1
====
