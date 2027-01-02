//! A read-only work order check. All four rows are synthetic and live outside
//! the checkout. The provider independently identifies board7 in its slot.
use super::*;

const OBSERVE: &str = r#"
missing() {
    echo "HARNESS_BLOCKED=missing or malformed $1 record"
    exit 1
}
read -r ticket target requested extra < ../order || missing order
test -n "$requested" && test -z "$extra" || missing order
case "$HARNESS_CAPABILITY" in
    work.order)
        printf 'HARNESS_RESULT={"ticket":"%s","target":"%s","requested":"%s"}\n' "$ticket" "$target" "$requested"
        exit 0 ;;
    device.health)
        expected=$(printf '{"requested":"%s","target":"%s","ticket":"%s"}' "$requested" "$target" "$ticket")
        test "$HARNESS_UPSTREAM" = "$expected" || missing order ;;
    *) exit 2 ;;
esac

read -r job upgraded_device upgraded extra < ../upgrade || missing upgrade
test -n "$upgraded" && test -z "$extra" || missing upgrade
read -r live_device running connection extra < ../runtime || missing runtime
test -n "$connection" && test -z "$extra" || missing runtime
read -r tested_device checked result extra < ../selftest || missing selftest
test -n "$result" && test -z "$extra" || missing selftest
case "$upgraded$checked" in *[!0-9]*) missing timestamp ;; esac

same=no
if test "$job" = "$ticket" && test "$upgraded_device" = "$target" &&
   test "$live_device" = "$target" && test "$tested_device" = "$target"; then same=yes; fi
version=no
if test "$running" = "$requested"; then version=yes; fi
fresh=no
if test "$checked" -gt "$upgraded"; then fresh=yes; fi
printf 'HARNESS_RESULT={"job":"%s","upgraded_device":"%s","live_device":"%s","tested_device":"%s","same":"%s","running":"%s","version":"%s","upgraded":"%s","checked":"%s","fresh":"%s","result":"%s","connection":"%s"}\n' \
    "$job" "$upgraded_device" "$live_device" "$tested_device" "$same" "$running" "$version" "$upgraded" "$checked" "$fresh" "$result" "$connection"
"#;

#[test]
fn a_device_work_order_needs_the_booted_version_a_later_self_test_and_live_connectivity() {
    let order_fields = ["ticket", "target", "requested"];
    let site = Site::new(
        "board7",
        "Check WO17 on board7 without flashing the device",
        &[
            "The order, upgrade, running device and self-test refer to the same device",
            "The active firmware matches the requested release",
            "The device passed its self-test strictly after the upgrade",
            "The device is online",
        ],
        OBSERVE,
        &[
            read(
                "work.order",
                "Read the requested device and release",
                &order_fields,
                &[],
            ),
            read(
                "device.health",
                "Compare the upgrade log, running image, connectivity and self-test with the order",
                &[
                    "job",
                    "upgraded_device",
                    "live_device",
                    "tested_device",
                    "same",
                    "running",
                    "version",
                    "upgraded",
                    "checked",
                    "fresh",
                    "result",
                    "connection",
                ],
                &order_fields,
            ),
        ],
    );
    let plan = || {
        json!({
            "context":site.prompt()["context"], "playbooks":["enterprise","embedded"],
            "steps":[{"id":"order","capability":"board7:work.order"},
                     {"id":"health","capability":"board7:device.health","needs":["order"]}],
            "checks":[
                {"fact":"order:ticket","equals":"WO17","covers":["D1"],"reason":"Requested work order"},
                {"fact":"order:target","equals":"board7","covers":["D1"],"reason":"Target in the identified slot"},
                {"fact":"health:same","equals":"yes","covers":["D1"],"reason":"Same order and device across all records"},
                {"fact":"health:version","equals":"yes","covers":["D2"],"reason":"Requested firmware is running"},
                {"fact":"health:fresh","equals":"yes","covers":["D3"],"reason":"Test follows the upgrade"},
                {"fact":"health:result","equals":"pass","covers":["D3"],"reason":"Passing self-test"},
                {"fact":"health:connection","equals":"online","covers":["D4"],"reason":"Live connection"}
            ]
        })
    };

    let mut write = plan();
    write["steps"][1]["capability"] = json!("board7:flash");
    let unavailable = site.run(&write, false);
    assert!(unavailable["reason"]
        .as_str()
        .unwrap()
        .contains("board7:flash unavailable"));
    assert!(site.calls().is_empty());

    let rows = [
        ("order", "WO17 board7 r4\n"),
        ("upgrade", "WO17 board7 1700000100\n"),
        ("runtime", "board7 r4 online\n"),
        ("selftest", "board7 1700000101 pass\n"),
    ];
    for (file, row) in rows {
        site.write(file, row);
    }

    // A wrong order target stops the graph before any telemetry request.
    site.write("order", "WO17 board8 r4\n");
    let wrong = site.run(&plan(), false);
    assert_eq!(wrong["facts"]["order:target"], "board8");
    assert_eq!(site.calls(), "work.order\n");
    site.write("order", rows[0].1);

    // Each of these sources is readable. A successful read of contradictory
    // evidence must still block the workflow on the corresponding predicate.
    for (file, row, fact) in [
        ("upgrade", "WO18 board7 1700000100\n", "health:same"),
        ("runtime", "board8 r4 online\n", "health:same"),
        ("selftest", "board8 1700000101 pass\n", "health:same"),
        ("runtime", "board7 r3 online\n", "health:version"),
        ("order", "WO17 board7 r5\n", "health:version"),
        ("selftest", "board7 1700000099 pass\n", "health:fresh"),
        ("selftest", "board7 1700000100 pass\n", "health:fresh"),
        ("selftest", "board7 1700000101 fail\n", "health:result"),
        ("runtime", "board7 r4 offline\n", "health:connection"),
    ] {
        site.write(file, row);
        let blocked = site.run(&plan(), false);
        assert_eq!(blocked["steps"]["health"]["status"], "pass", "{blocked}");
        assert!(
            blocked["reason"].as_str().unwrap().contains(fact),
            "{blocked}"
        );
        site.write(file, rows.iter().find(|(key, _)| *key == file).unwrap().1);
    }

    site.write("selftest", "");
    let missing = site.run(&plan(), false);
    assert_eq!(missing["steps"]["health"]["status"], "fail", "{missing}");
    assert!(missing["facts"].get("health:result").is_none());
    site.write("selftest", rows[3].1);
    let good = site.run(&plan(), true);
    let facts = &good["facts"];
    assert_eq!(facts["order:requested"], "r4");
    assert_eq!(facts["health:running"], facts["order:requested"]);
    assert_eq!(facts["health:upgraded"], "1700000100");
    assert_eq!(facts["health:checked"], "1700000101");
    assert_eq!(facts["health:result"], "pass");
    assert_eq!(facts["health:connection"], "online");
    assert!(site
        .calls()
        .lines()
        .all(|id| matches!(id, "work.order" | "device.health")));
    for (file, row) in rows {
        assert_eq!(fs::read_to_string(site.0.path().join(file)).unwrap(), row);
    }
}
