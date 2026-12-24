"""The T06 offline pipeline: probe the fixture corpus per period, classify, dedup, bias, cluster.

`run_period(period)` returns a deterministic bundle:
  * `pages`: page records (page_record/v1) for the period, with probe_page_class filled;
  * `observations`: render observations (observation/v1) for rendered ok pages;
  * `accounting`: separate fixed_panel / rotating_new blocks (sampling.account);
  * `dedup`: before/after template dedup (dedup.dedup_report);
  * `bias`: trigger-bias estimate for the period (bias.trigger_bias);
  * `cost`: visual cost accounting for the period (cost.summarize);
  * `summary`: a small JSON-serialisable summary (counts the CLI prints).
`run_all()` returns p1 and p2 bundles, the pooled dedup, pooled bias, the unnamed clusters and
the T01 bridge observations; the whole thing is deterministic (no wall clock, no network).
"""
from __future__ import annotations

import os

from common import (
    FIXTURE_DIR, RenderError, canonical_short, load_plan, read_json,
)
import bias as bias_mod
import cluster as cluster_mod
import cost as cost_mod
import dedup as dedup_mod
import probe as probe_mod
import sampling as sampling_mod
import t01_bridge

GLASS_CLASSES = ("full_page_glass", "partial_glass", "modal_local_glass")


def load_fixture(html_dir=None):
    """Load the fixture manifest + HTML text; returns (manifest, html_by_page, html_bytes_by_page)."""
    html_dir = html_dir or FIXTURE_DIR
    manifest = probe_mod.load_fixture_manifest(html_dir)
    html_by_page = {}
    html_bytes_by_page = {}
    for item in manifest["pages"]:
        path = os.path.join(html_dir, item["file"])
        if not os.path.isfile(path):
            raise RenderError("missing_fixture_html", "no HTML file for %s" % item["page_id"])
        with open(path, "rb") as handle:
            raw = handle.read()
        html_by_page[item["page_id"]] = raw.decode("utf-8")
        html_bytes_by_page[item["page_id"]] = len(raw)
    return manifest, html_by_page, html_bytes_by_page


def probe_period(period, manifest=None, html_by_page=None, descriptor_dir=None, plan=None):
    """Probe every fixture page selected for `period`; build page records + observations.

    A page is selected for a period when `period` is in its `periods`. Unauthorized pages become
    `skipped_unauthorized` (never probed, never rendered). Failure/timeout pages use their
    synthetic outcome (no descriptor). Every other page is probed from its recorded descriptor.
    """
    manifest = manifest or probe_mod.load_fixture_manifest()
    plan = plan or load_plan()[0]
    thresholds = probe_mod.thresholds_from_plan(plan)
    html_by_page = html_by_page or {}
    records = []
    observations = []
    for item in manifest["pages"]:
        if period not in (item.get("periods") or []):
            continue
        descriptor = None
        if item.get("authorized") is not False and not item.get("synthetic_outcome"):
            descriptor = probe_mod.load_descriptor(item["page_id"], descriptor_dir)
            if descriptor is None:
                raise RenderError("missing_descriptor", "fixture page %s has no recorded descriptor" % item["page_id"])
        record = sampling_mod.page_record_from_fixture(item, period, descriptor=descriptor,
                                                       manifest_device=manifest.get("device"), thresholds=thresholds)
        if record is None:
            continue
        html = None
        if record["render_status"] == "ok":
            html = html_by_page.get(item["page_id"])
            if html is None:
                path = os.path.join(FIXTURE_DIR, item["file"])
                with open(path, encoding="utf-8") as handle:
                    html = handle.read()
            record["html_bytes"] = len(html.encode("utf-8"))
            observation = probe_mod.probe_page(html, descriptor, page_id=item["page_id"], thresholds=thresholds)
            observation["page_version"] = item.get("page_version")
            observation["file_digest"] = item.get("file_digest")
            observation["strata"] = {"category": item["category"], "region": item["region"], "site_age": item["site_age"]}
            observation["scenario"] = item.get("scenario")
            observation["expected_class"] = item.get("expected_class")
            observation["observation_digest"] = canonical_short({k: v for k, v in observation.items() if k != "observation_digest"})
            record["probe_page_class"] = observation["page_class"]
            record["descriptor_digest"] = descriptor.get("descriptor_digest")
            record["page_version"] = item.get("page_version")
            observations.append(observation)
        records.append(record)
    records.sort(key=lambda r: r["page_id"])
    observations.sort(key=lambda o: o["page_id"])
    return records, observations


def class_counts(records):
    counts = {name: 0 for name in probe_mod.PRIORITY}
    for r in records:
        if r["render_status"] == "ok" and r.get("probe_page_class"):
            counts[r["probe_page_class"]] += 1
    return counts


def summary_block(records, dedup):
    account = sampling_mod.account(records)
    ok = account["rotating_new"]["rendered_ok"] + account["fixed_panel"]["rendered_ok"]
    attempted = account["rotating_new"]["rendered_attempted"] + account["fixed_panel"]["rendered_attempted"]
    failures = account["rotating_new"]["failures"] + account["fixed_panel"]["failures"]
    counts = class_counts(records)
    before = dedup["before"]
    after = dedup["after"]
    return {
        "selected": account["rotating_new"]["selected"] + account["fixed_panel"]["selected"],
        "rendered_attempted": attempted,
        "rendered_ok": ok,
        "failures": failures,
        "unauthorized_skipped": account["rotating_new"]["unauthorized_skipped"] + account["fixed_panel"]["unauthorized_skipped"],
        "counts": counts,
        "works": after["total"],
        "collapsed_pages": dedup["collapsed_pages"],
        "after": {
            "full_page_glass": after["full_page_glass"]["count"],
            "partial_glass": after["partial_glass"]["count"],
            "modal_local_glass": after["modal_local_glass"]["count"],
            "css_only_not_rendered": after["css_only_not_rendered"]["count"],
            "not_glass": after["not_glass"]["count"],
            "total": after["total"],
        },
    }


def run_period(period, plan=None, manifest=None, html_by_page=None, descriptor_dir=None):
    plan = plan or load_plan()[0]
    manifest = manifest or probe_mod.load_fixture_manifest()
    if html_by_page is None:
        manifest, html_by_page, _ = load_fixture()
    records, observations = probe_period(period, manifest=manifest, html_by_page=html_by_page, descriptor_dir=descriptor_dir, plan=plan)
    obs_by_page = {o["page_id"]: o for o in observations}
    dedup = dedup_mod.dedup_report(records, html_by_page)
    account = sampling_mod.account(records)
    bias = bias_mod.trigger_bias(records, plan, period=period)
    # cost: captured_with taken from the descriptors of ok pages
    captured_with = None
    for r in records:
        if r.get("captured_with"):
            captured_with = r["captured_with"]
            break
    cost = cost_mod.summarize(records, dedup_report=dedup, period=period, captured_with=captured_with)
    bundle = {
        "period": period,
        "pages": records,
        "observations": observations,
        "accounting": account,
        "dedup": dedup,
        "bias": bias,
        "cost": cost,
        "summary": summary_block(records, dedup),
    }
    bundle["run_digest"] = canonical_short({
        "period": period,
        "pages": [{k: v for k, v in r.items()} for r in records],
        "dedup": dedup["dedup_digest"],
        "bias": bias["bias_digest"],
        "cost": cost["cost_digest"],
    })
    return bundle


def run_all(plan=None, manifest=None, html_by_page=None, descriptor_dir=None, periods=("p1", "p2")):
    """Both periods, pooled dedup/bias, unnamed clusters, T01 bridge records, overall cost."""
    plan = plan or load_plan()[0]
    if manifest is None or html_by_page is None:
        manifest, html_by_page, html_bytes = load_fixture()
    periods = list(periods)
    per_period = {p: run_period(p, plan=plan, manifest=manifest, html_by_page=html_by_page, descriptor_dir=descriptor_dir) for p in periods}
    all_records = []
    all_obs = []
    for p in periods:
        all_records.extend(per_period[p]["pages"])
        all_obs.extend(per_period[p]["observations"])
    all_records.sort(key=lambda r: (r["period"], r["page_id"]))
    all_obs.sort(key=lambda o: (o["page_id"],))
    obs_by_page = {o["page_id"]: o for o in all_obs}
    pooled_dedup = dedup_mod.dedup_report(all_records, html_by_page)
    pooled_account = sampling_mod.account(all_records)
    pooled_bias = bias_mod.trigger_bias(all_records, plan, period=None)
    clusters = cluster_mod.cluster_works(all_records, obs_by_page, html_by_page, plan, periods=tuple(periods))
    captured_with = None
    for r in all_records:
        if r.get("captured_with"):
            captured_with = r["captured_with"]
            break
    pooled_cost = cost_mod.summarize(all_records, dedup_report=pooled_dedup, period=None, captured_with=captured_with)
    # T01 bridge: observations per period from the rendered_ok page counts + deduped work counts
    bridge_observations = []
    for p in periods:
        s = per_period[p]["summary"]
        block = {"rendered_attempted": s["rendered_attempted"], "rendered_ok": s["rendered_ok"],
                 "failures": s["failures"], "counts": class_counts(per_period[p]["pages"])}
        bridge_observations.extend(t01_bridge.observations_from_summary(block, deduped=False, period=p))
    # pooled deduped-works observations (one observation per pooled deduped class block)
    deduped_counts = {name: pooled_dedup["after"][name]["count"] for name in probe_mod.PRIORITY}
    pooled_attempted = pooled_account["rotating_new"]["rendered_attempted"] + pooled_account["fixed_panel"]["rendered_attempted"]
    pooled_failures = pooled_account["rotating_new"]["failures"] + pooled_account["fixed_panel"]["failures"]
    deduped_block = {"rendered_attempted": pooled_attempted,
                     "rendered_ok": pooled_dedup["after"]["total"], "failures": pooled_failures, "counts": deduped_counts}
    bridge_observations.extend(t01_bridge.observations_from_summary(deduped_block, deduped=True, period="pooled"))
    out = {
        "periods": per_period,
        "pooled_dedup": pooled_dedup,
        "pooled_accounting": pooled_account,
        "pooled_bias": pooled_bias,
        "clusters": clusters,
        "pooled_cost": pooled_cost,
        "t01_observations": bridge_observations,
        "t01_source": t01_bridge.source_record(),
    }
    out["run_digest"] = canonical_short({
        "periods": {p: per_period[p]["run_digest"] for p in periods},
        "pooled_dedup": pooled_dedup["dedup_digest"],
        "pooled_bias": pooled_bias["bias_digest"],
        "clusters": clusters["cluster_digest"],
        "pooled_cost": pooled_cost["cost_digest"],
        "t01_observations": [o["content_digest"] for o in bridge_observations],
    })
    return out


def assertable_last_line(result, tests_summary=None):
    """The one-line summary replay.sh and the Rust test assert."""
    p1 = result["periods"]["p1"]["summary"]
    pooled = result["pooled_dedup"]["after"]
    clusters = result["clusters"]
    unnamed = sum(1 for c in clusters["clusters"] if c["name"] is None and c["status"] == "pending_human_review")
    parts = []
    if tests_summary:
        parts.append("tests=%s" % tests_summary)
    parts.extend([
        "pages=%d" % p1["rendered_ok"],
        "works=%d" % p1["works"],
        "full=%d" % pooled["full_page_glass"]["count"],
        "partial=%d" % pooled["partial_glass"]["count"],
        "modal=%d" % pooled["modal_local_glass"]["count"],
        "css_only=%d" % pooled["css_only_not_rendered"]["count"],
        "unnamed_clusters=%d" % unnamed,
        "bias=%s" % result["pooled_bias"]["flag"],
    ])
    return "taste-render-ok " + " ".join(parts)
