//! Read-only activity reconciliation. The audience defines the denominator,
//! even for a member absent from both the exposure and dispatch logs.
use super::*;

// The mock uses one string binding per step. Fixture identifiers have no
// commas, semicolons or quotes. Each upstream row carries its full join key.
const ACTIVITY_RUNNER: &str = r#"
binding() { printf '%s\n' "$1" | cut -d '"' -f 4; }
case "$HARNESS_CAPABILITY" in
    feed.exposure)
        awk -v activity="$(binding "$HARNESS_INPUTS")" '
            $1 != activity { next }
            { key = $1 "," $2 "," $3 "," $4 }
            FILENAME == ARGV[1] { raw[key]++; next }
            !seen[key]++ {
                audience = audience sep key
                views = views sep $2 "=" (raw[key]+0) "/" (raw[key] > 0 ? 1 : 0)
                sep = ";"
            }
            END { printf "HARNESS_RESULT={\"audience\":\"%s\",\"views\":\"%s\"}\n", audience, views }
        ' ../exposures ../audience ;;
    im.dispatch)
        awk -v audience="$(binding "$HARNESS_UPSTREAM")" '
            {
                key = $1 "," $2 "," $3 "," $4
                record = $5 "," $6
                if (key in sent && sent[key] != record) record = "ambiguous,-"
                sent[key] = record
            }
            END {
                n = split(audience, targets, ";")
                for (i=1; i<=n; i++) {
                    key = targets[i]
                    state = key in sent ? sent[key] : "missing,-"
                    dispatch = dispatch sep key "," state
                    sep = ";"
                }
                printf "HARNESS_RESULT={\"dispatch\":\"%s\"}\n", dispatch
            }
        ' ../dispatch ;;
    im.receipts)
        awk -v dispatch="$(binding "$HARNESS_UPSTREAM")" '
            { receipt[$1 "," $2 "," $3 "," $4 "," $5, $6] = 1 }
            END {
                n = split(dispatch, targets, ";")
                for (i=1; i<=n; i++) {
                    split(targets[i], row, ",")
                    key = row[1] "," row[2] "," row[3] "," row[4] "," row[6]
                    status = "未知"
                    if (row[5] == "suppressed") status = "未发"
                    if (row[5] == "sent") {
                        delivered = receipt[key,"delivered"] + 0
                        rejected = receipt[key,"rejected"] + 0
                        if (delivered && !rejected) status = "已送达"
                        if (rejected && !delivered) status = "未送达"
                    }
                    report = report sep row[2] "=" status
                    sep = ";"
                }
                printf "HARNESS_RESULT={\"report\":\"%s\"}\n", report
            }
        ' ../receipts ;;
    *) exit 2 ;;
esac
"#;

// Activity, member, device, logical notification key. Exposure logs append
// the feed page. A replay on a second page must not count as another member.
const AUDIENCE: &str = "fair ann d1 k1
fair ben d2 k1
fair cy d3 k3
fair dee d4 k4
fair eli d5 k5
fair fay d6 k6
tour gus d7 k7
";
const EXPOSURES: &str = "fair ann d1 k1 page1
fair ann d1 k1 page2
fair ben d2 k1 page1
fair cy d3 k3 page1
fair dee d4 k4 page2
tour eli d5 k5 page1
fair eli d5 old page1
fair eli d9 k5 page1
fair fay d6 k6 page2
fair outsider d7 k7 page1
";

// Dispatch rows append a decision and a message ID. The independent device
// log appends the message ID and a receipt stage. Dee has only near matches.
// Eli has no matching dispatch and Fay has only an intermediate acknowledgement.
const DISPATCH: &str = "fair ann d1 k1 sent m1
fair ben d2 k1 suppressed -
fair cy d3 k3 sent m3
fair dee d4 k4 sent m4
tour eli d5 k5 suppressed -
fair eli d9 k5 suppressed -
fair eli d5 old suppressed -
fair fay d6 k6 sent m6
fair outsider d7 k7 sent m7
";
const RECEIPTS: &str = "fair ann d1 k1 m1 delivered
fair cy d3 k3 m3 rejected
tour dee d4 k4 m4 delivered
fair dee d9 k4 m4 delivered
fair dee d4 old m4 delivered
fair dee d4 k4 m0 delivered
fair other d4 k4 m4 delivered
fair fay d6 k6 m6 accepted
fair outsider d7 k7 m7 delivered
";

#[test]
fn activity_reconciles_each_target_and_a_late_device_receipt_without_resending() {
    let mut feed = read(
        "feed.exposure",
        "Read target keys and raw/distinct views",
        &["audience", "views"],
        &[],
    );
    feed["inputs"] = json!({"activity":"Activity identifier"});
    let site = Site::new(
        "community",
        "Which fair participants saw the announcement and received its notification?",
        &[
            "Count views per target before and after deduplication",
            "Separate suppressed sends, rejection, delivery and missing evidence per recipient",
        ],
        ACTIVITY_RUNNER,
        &[
            feed,
            read(
                "im.dispatch",
                "Read send decisions and message IDs",
                &["dispatch"],
                &["audience"],
            ),
            read(
                "im.receipts",
                "Read device delivery receipts",
                &["report"],
                &["dispatch"],
            ),
        ],
    );
    for (name, rows) in [
        ("audience", AUDIENCE),
        ("exposures", EXPOSURES),
        ("dispatch", DISPATCH),
        ("receipts", RECEIPTS),
    ] {
        site.write(name, rows);
    }
    let check = |expected: &str| {
        let plan = json!({
            "context":site.prompt()["context"], "playbooks":["feed","im"],
            "steps":[
                {"id":"feed","capability":"community:feed.exposure","inputs":{"activity":"fair"}},
                {"id":"sendlog","capability":"community:im.dispatch","needs":["feed"]},
                {"id":"devices","capability":"community:im.receipts","needs":["sendlog"]}
            ],
            "checks":[
                {"fact":"feed:views","covers":["D1"],"reason":"raw/distinct exposures by target",
                 "equals":"ann=2/1;ben=1/1;cy=1/1;dee=1/1;eli=0/0;fay=1/1"},
                {"fact":"devices:report","covers":["D2"],"reason":"per-device outcome for this message",
                 "equals":expected}
            ]
        });
        let run = site.run(&plan, true);
        assert_eq!(run["facts"]["devices:report"], expected);
        assert_eq!(
            fs::read_to_string(site.0.path().join("dispatch")).unwrap(),
            DISPATCH
        );
        run
    };
    let first = check("ann=已送达;ben=未发;cy=未送达;dee=未知;eli=未知;fay=未知");
    assert_eq!(
        first["facts"]["sendlog:dispatch"],
        concat!(
            "fair,ann,d1,k1,sent,m1;fair,ben,d2,k1,suppressed,-;fair,cy,d3,k3,sent,m3;",
            "fair,dee,d4,k4,sent,m4;fair,eli,d5,k5,missing,-;fair,fay,d6,k6,sent,m6"
        )
    );

    // A delayed receipt changes only Dee's outcome, with no new dispatch.
    site.write(
        "receipts",
        &format!("{RECEIPTS}fair dee d4 k4 m4 delivered\n"),
    );
    let later = check("ann=已送达;ben=未发;cy=未送达;dee=已送达;eli=未知;fay=未知");
    assert_ne!(
        first["steps"]["devices"]["evidence"],
        later["steps"]["devices"]["evidence"]
    );
    assert_eq!(
        site.calls(),
        "feed.exposure\nim.dispatch\nim.receipts\n".repeat(2)
    );
}
