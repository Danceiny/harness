import unittest
from dataclasses import replace
from unittest.mock import Mock, patch

from router import Budget, DataBoundary, InputFile, Job, Limits, Platform, Worker, estimate_ms, run_local
from workspace_route import Environment, Request, Target, dispatch, execute


class RouteTest(unittest.TestCase):
    def setUp(self):
        self.platform = Platform('linux', 'arm64', 'node26')
        self.env = Environment(self.platform, 'lock-1', 'abi-1')
        self.request = Request(Job('build', 1200, 100),
                               (InputFile('src/app.js', b'example'),), self.env, True)
        self.target = Target(Worker('one', self.platform, 'remote', queue_ms=30, rtt_ms=10),
                             100, self.env)
        self.budget = Budget()

    def route(self, request=None, targets=None, **kw):
        options = dict(attempt='a1', proven=True)
        options.update(kw)
        return dispatch(request or self.request, self.platform, targets or [self.target],
                        DataBoundary(('src/*',)), self.budget, **options)

    def test_full_cost_changes_choice(self):
        second = replace(self.target, worker=replace(self.target.worker, name='two', queue_ms=70),
                         prepare_ms=5)
        result = self.route(targets=[self.target, second])
        self.assertEqual(result.state, 'remote')
        self.assertEqual(result.receipt.worker, 'two')
        self.assertEqual(result.elapsed_ms, 5 + estimate_ms(second.worker, self.request.job,
                                                           self.request.inputs))
        self.assertEqual(self.budget.remote_ms, result.elapsed_ms)
        self.assertEqual(self.route(targets=[replace(second, prepare_ms=1200)]).state, 'local')
        self.assertEqual(self.route(limits=Limits(max_requests=1)).state, 'local')

    def test_no_dispatch_without_proof_or_permission(self):
        receiver = Mock()
        for req in [replace(self.request, remote_allowed=False),
                    replace(self.request, job=replace(self.request.job, local_only=True)),
                    replace(self.request, required=replace(self.env, abi=''))]:
            self.assertEqual(self.route(req, receiver=receiver).state, 'local')
        self.assertEqual(self.route(proven=False, receiver=receiver).state, 'local')
        for path in ['src/a.node', 'src/node_modules/a.js', 'src/x.so', 'src/../x',
                     'src/.env', 'outside/a.js']:
            req = replace(self.request, inputs=(InputFile(path, b'x'),))
            self.assertEqual(self.route(req, receiver=receiver).state, 'local')
        receiver.assert_not_called()
        self.assertEqual(self.budget.requests_used, 0)

    def test_receiver_rechecks(self):
        with patch('workspace_route.remote_worker_run') as worker:
            for env in [replace(self.env, abi='other'), replace(self.env, dependencies='other'),
                        replace(self.env, platform=replace(self.platform, toolchain='node22'))]:
                target = replace(self.target, observed=env)
                self.assertIsNone(execute(target, self.request, 'a1'))
                self.assertEqual(self.route(targets=[target]).reason, 'environment-drift')
            worker.assert_not_called()
            self.assertEqual(self.budget.bytes_sent, 0)

    def test_disconnect_is_unknown(self):
        for safe in (False, True):
            with patch('workspace_route.run_local', wraps=run_local) as local:
                result = self.route(replace(self.request, idempotent=safe),
                                    receiver=Mock(side_effect=ConnectionError))
                self.assertEqual(result.state, 'unknown')
                self.assertIsNone(result.receipt)
                self.assertEqual(local.call_count, int(safe))
                self.assertEqual(bool(result.local_retry_digest), safe)

    def test_foreign_or_stale_evidence(self):
        receipt, output = execute(self.target, self.request, 'a1')
        for field in ['worker', 'job', 'manifest', 'output', 'attempt', 'environment']:
            forged = replace(receipt, **{field: 'wrong'})
            self.assertEqual(self.route(receiver=Mock(return_value=(forged, output))).state,
                             'rejected')
        self.assertEqual(self.route(receiver=Mock(return_value=(receipt, b'bad'))).state,
                         'rejected')


if __name__ == '__main__':
    unittest.main()
