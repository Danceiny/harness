//! Reconcile an ambiguous booking result from independent read-only records.
//! The journal retains the original tenant, account and client reference.
use super::*;

const RECONCILE: &str = r#"
case "$HARNESS_CAPABILITY" in
    journal.read)
        read -r key lookup local_state < ../journal
        printf 'HARNESS_RESULT={"original":"%s","lookup":"%s","local":"%s"}\n' "$key" "$lookup" "$local_state" ;;
    orders.lookup)
        key=$(printf '%s\n' "$HARNESS_UPSTREAM" | cut -d '"' -f 4)
        awk -v key="$key" '
            $1 == key { n++; order = $2; state = $3 }
            END {
                if (n != 1) { order = state = "unknown" }
                printf "HARNESS_RESULT={\"matches\":\"%d\",\"state\":\"%s\",\"order\":\"%s/%s\"}\n", n, state, key, order
            }' ../orders ;;
    cancellation.receipt)
        order=$(printf '%s\n' "$HARNESS_UPSTREAM" | cut -d '"' -f 4)
        awk -v order="$order" '
            $1 == order && $2 == "settled" { n++; fee = $3; currency = $4 }
            END {
                if (n != 1 || fee == "" || currency == "") { fee = currency = "unknown" }
                printf "HARNESS_RESULT={\"fee\":\"%s\",\"currency\":\"%s\"}\n", fee, currency
            }' ../receipts ;;
    *) exit 2 ;;
esac
"#;

#[test]
fn timed_out_reservation_requires_one_original_match_and_proven_cancellation_fees() {
    let site = Site::new(
        "desk",
        "After a booking timeout, can we prove cancellation without a charge?",
        &[
            "Reliable lookup and exactly one order for the original reference",
            "Both sides cancelled and a settled receipt for zero in the quoted currency",
        ],
        RECONCILE,
        &[
            read(
                "journal.read",
                "Read original intent and lookup support",
                &["original", "lookup", "local"],
                &[],
            ),
            read(
                "orders.lookup",
                "Look up the matching orders",
                &["matches", "state", "order"],
                &["original"],
            ),
            read(
                "cancellation.receipt",
                "Read the settled cancellation fee in minor units",
                &["fee", "currency"],
                &["order"],
            ),
        ],
    );
    let plan = || {
        json!({
            "context":site.prompt()["context"], "playbooks":["ota"],
            "steps":[
                {"id":"intent","capability":"desk:journal.read"},
                {"id":"find","capability":"desk:orders.lookup","needs":["intent"]},
                {"id":"cost","capability":"desk:cancellation.receipt","needs":["find"]}
            ],
            "checks":[
                {"fact":"intent:lookup","equals":"reliable","covers":["D1"],"reason":"Reconciliation supported"},
                {"fact":"intent:local","equals":"cancelled","covers":["D2"],"reason":"Local state"},
                {"fact":"find:matches","equals":"1","covers":["D1"],"reason":"Exactly one order"},
                {"fact":"find:state","equals":"cancelled","covers":["D2"],"reason":"Remote state"},
                {"fact":"cost:fee","equals":"0","covers":["D2"],"reason":"Explicit zero fee"},
                {"fact":"cost:currency","equals":"EUR","covers":["D2"],"reason":"Quoted currency"}
            ]
        })
    };
    let reference = harness::util::random_hex(8).unwrap();
    let key = format!("team/primary/{reference}");
    let decoys = format!("other/primary/{reference} B cancelled\nteam/other/{reference} C cancelled\nteam/primary/old A cancelled\n");
    let mut calls = String::new();
    let mut run =
        |lookup: &str, local: &str, orders: &str, receipts: &str, expected: &str, ok: bool| {
            site.write("journal", &format!("{key} {lookup} {local}\n"));
            site.write("orders", &format!("{decoys}{orders}"));
            site.write("receipts", &format!("{key}/old settled 0 EUR\n{receipts}"));
            let result = site.run(&plan(), ok);
            calls.push_str(expected);
            assert_eq!(site.calls(), calls);
            result
        };
    let intent = "journal.read\n";
    let find = "journal.read\norders.lookup\n";
    let all = "journal.read\norders.lookup\ncancellation.receipt\n";
    let exact = format!("{key} A cancelled\n");
    let zero = format!("{key}/A settled 0 EUR\n");
    run("unavailable", "cancelled", &exact, &zero, intent, false);
    run("reliable", "pending", &exact, &zero, intent, false);
    for (orders, matches) in [
        (String::new(), "0"),
        (format!("{exact}{key} B cancelled\n"), "2"),
        (format!("{key} A confirmed\n"), "1"),
    ] {
        let blocked = run("reliable", "cancelled", &orders, &zero, find, false);
        assert_eq!(blocked["facts"]["find:matches"], matches);
    }
    for receipt in [
        "",
        "pending 0 EUR",
        "settled",
        "settled 0 USD",
        "settled 75 EUR",
    ] {
        let receipt = format!("{key}/A {receipt}\n");
        run("reliable", "cancelled", &exact, &receipt, all, false);
    }
    let result = run("reliable", "cancelled", &exact, &zero, all, true);
    assert_eq!(result["facts"]["find:order"], format!("{key}/A"));
    assert_eq!(result["facts"]["cost:fee"], "0");
}
