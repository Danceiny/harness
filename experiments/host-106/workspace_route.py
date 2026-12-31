"""Offline workspace dispatch replay (#539). No network or real task execution."""
from dataclasses import dataclass, replace
from pathlib import PurePosixPath
from typing import Optional

from router import (Job, Limits, Platform, Worker,
                    PREFLIGHT_MS, VERIFY_MS, build_manifest, decide, local_result_digest,
                    preflight_bytes, remote_worker_run, run_local, sha256_hex)


@dataclass(frozen=True)
class Environment:
    platform: Platform
    dependencies: str
    abi: str


@dataclass(frozen=True)
class Target:
    worker: Worker
    prepare_ms: int
    observed: Environment


@dataclass(frozen=True)
class Request:
    job: Job
    inputs: tuple
    required: Environment
    remote_allowed: bool = False
    idempotent: bool = False


@dataclass(frozen=True)
class Receipt:
    attempt: str
    worker: str
    job: str
    environment: Environment
    manifest: str
    output: str


@dataclass(frozen=True)
class Outcome:
    state: str
    reason: str
    elapsed_ms: int
    receipt: Optional[Receipt] = None
    local_retry_digest: Optional[str] = None


def portable(inputs):
    seen = set()
    for item in inputs:
        path = PurePosixPath(item.path)
        if (not path.name or str(path) != item.path or path.is_absolute()
                or '..' in path.parts or '\\' in item.path or ':' in item.path
                or item.path in seen or item.classification != 'public'):
            return False
        if ('node_modules' in item.path.lower().split('/') or
                item.path.lower().endswith(('.node', '.so', '.dylib', '.dll', '.a', '.o'))):
            return False
        seen.add(item.path)
    return bool(seen)


def execute(target, request, attempt):
    """Receiver rechecks the actual installation before invoking the stand-in."""
    if target.observed != request.required:
        return None
    result = remote_worker_run(target.worker, request.job, request.inputs)
    if not result.ok or not result.executed:
        raise ConnectionError('no confirmed result')
    receipt = Receipt(attempt, target.worker.name, request.job.name, target.observed,
                      result.received_manifest_digest, result.reported_output_digest)
    return receipt, result.output_bytes


def dispatch(request, local, targets, boundary, budget, *, attempt, proven=False,
             limits=None, receiver=execute):
    """One request. An unknown remote attempt is never relabeled as successful."""
    limits = limits or Limits()
    job = request.job
    env = request.required
    def stay(reason):
        return Outcome('local', reason, job.local_ms)

    if request.remote_allowed is not True or job.local_only or proven is not True:
        return stay('local-only')
    if not attempt or not all((env.dependencies, env.abi, env.platform.toolchain,
                               env.platform.os, env.platform.arch)):
        return stay('missing-identity')
    if not portable(request.inputs):
        return stay('nonportable-input')
    eligible = {}
    priced = []
    for target in targets:
        worker = target.worker
        if worker.kind != 'remote' or not worker.available or worker.platform != env.platform:
            continue
        if not worker.name or worker.name in eligible:
            return stay('ambiguous-target')
        if any(type(cost) is not int or cost < 0 for cost in
               (worker.queue_ms, worker.rtt_ms, target.prepare_ms, worker.unexpected_ms)):
            return stay('unknown-cost')
        if worker.bandwidth_bytes_per_ms <= 0 or worker.speed <= 0:
            return stay('unknown-cost')
        eligible[worker.name] = target
        # Reuse HOST-106's bidirectional transfer and spending limits. Keep
        # the original worker unchanged for execution and reporting.
        priced.append(replace(worker, queue_ms=worker.queue_ms + target.prepare_ms))
    decision = decide(job, request.inputs, boundary, local, priced, limits, budget, proven)
    if not decision.attempt:
        return stay(decision.refusal)
    target = eligible[decision.worker.name]
    worker = target.worker
    manifest = build_manifest(request.inputs)
    expected = Receipt(attempt, worker.name, job.name, env, manifest['digest'],
                       local_result_digest(job, request.inputs, local))
    budget.requests_used += 1
    elapsed = PREFLIGHT_MS + worker.queue_ms + target.prepare_ms
    if target.observed != env:
        budget.remote_ms += elapsed
        return Outcome('local', 'environment-drift', elapsed + job.local_ms)

    sent, returned = preflight_bytes(request.inputs, job)
    budget.bytes_sent += sent
    elapsed += (worker.transfer_out_ms(sent) + worker.compute_ms(job)
                + worker.unexpected_ms + worker.transfer_back_ms(returned) + VERIFY_MS)
    budget.remote_ms += elapsed
    try:
        response = receiver(target, request, attempt)
    except (ConnectionError, TimeoutError):
        # Charge the estimated attempt conservatively; this is not proof
        # that the remote worker stopped or that its side effects disappeared.
        retry = (run_local(job, request.inputs, local)
                 if request.idempotent is True else None)
        return Outcome('unknown', 'disconnected', elapsed + (job.local_ms if retry else 0),
                       local_retry_digest=retry.output_digest if retry else None)
    if response is None:
        return Outcome('rejected', 'unconfirmed-environment', elapsed)
    receipt, output = response
    if receipt != expected or not isinstance(output, bytes) or sha256_hex(output) != expected.output:
        return Outcome('rejected', 'evidence-mismatch', elapsed)
    if limits.max_seconds and budget.remote_ms > limits.max_seconds * 1000:
        return Outcome('rejected', 'runtime-budget', elapsed)
    return Outcome('remote', 'verified', elapsed, receipt)
