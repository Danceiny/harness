import concurrent.futures
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import bench
import reuse


class WorkspaceTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.state = self.root / 'state'
        settings = patch.dict(os.environ, HOME=str(self.root), GIT_CONFIG_GLOBAL='/dev/null',
                              GIT_CONFIG_SYSTEM='/dev/null', GIT_AUTHOR_NAME='test',
                              GIT_COMMITTER_NAME='test', GIT_AUTHOR_EMAIL='test@example.invalid',
                              GIT_COMMITTER_EMAIL='test@example.invalid', NODE_ENV='development')
        settings.start()
        self.addCleanup(settings.stop)
        # Process-start costs belong to the real replay, not every negative case.
        runtime = patch('reuse._runtime', return_value=['test-platform', 'test-abi'])
        runtime.start()
        self.addCleanup(runtime.stop)
        src = self.root / 'fixture'
        src.mkdir()
        (src / 'input').write_text('hello')
        (src / 'package.json').write_text(json.dumps({
            'name': 'test', 'version': '1.0.0',
            'scripts': {'build': 'mkdir dist && cp input dist/result'}
        }))
        (src / 'package-lock.json').write_text(json.dumps({
            'name': 'test', 'version': '1.0.0', 'lockfileVersion': 3,
            'packages': {'': {'name': 'test', 'version': '1.0.0'}}
        }))
        base = bench.setup(self.root, src)
        for name in ('a', 'b'):
            bench.git(base, 'worktree', 'add', '-q', '--detach', self.root / name, 'HEAD')
            bench.git(self.root / name, 'submodule', 'update', '-q', '--init', 'frontend')
        self.reference = self.root / 'reference'
        self.reference.mkdir()
        (self.reference / 'result').write_text('hello')
        self.opts = dict(domain='reviewed', expected=reuse.fingerprint(self.reference),
                         deterministic=True)

    def check(self, task, workspace='b', **kwargs):
        opts = {**self.opts, **kwargs}
        return reuse.run(self.root / workspace, self.state, self.root / task, task, **opts)

    def test_offline_build_and_clear(self):
        self.assertIn('--include=dev', reuse.BUILD_INSTALL)
        cold = self.check('cold', 'a')
        self.assertFalse(cold['hit'])
        self.assertEqual(cold['reason'], 'cold')
        (self.root / 'cold/result').write_text('private')
        warm = self.check('warm')
        self.assertTrue(warm['hit'])
        self.assertEqual(warm['origin'], cold['id'])
        self.assertEqual((self.root / 'warm/result').read_text(), 'hello')
        self.assertEqual(warm['digest'], cold['digest'])
        (self.state / 'npm/sentinel').touch()
        fresh = self.check('fresh', clear=True)
        self.assertEqual(fresh['reason'], 'evicted')
        self.assertTrue((self.state / 'npm/sentinel').exists())
        self.assertTrue((self.state / (cold['id'] + '.json')).exists())
        self.assertEqual(self.check('later')['origin'], fresh['id'])

    def fake(self, source, output, packages, env):
        output.mkdir()
        (output / 'result').write_text('hello')

    def test_rejections_execute(self):
        with patch('reuse.build', side_effect=self.fake) as build, \
                patch('reuse._runtime', side_effect=lambda: ['v1']):
            self.check('cold', 'a')
            for name, options in [('online', dict(online=True)), ('unknown', dict(domain='')),
                                  ('undeclared', dict(deterministic=False)),
                                  ('missing', dict(expected='')), ('domain', dict(domain='other'))]:
                self.assertFalse(self.check(name, **options)['hit'])
            with patch.dict(os.environ, NODE_ENV='production'):
                self.assertFalse(self.check('env')['hit'])
            with patch('reuse._runtime', side_effect=lambda: ['v2']):
                self.assertFalse(self.check('tool')['hit'])
            with patch('reuse._runtime', side_effect=OSError):
                self.assertFalse(self.check('missing-tool')['hit'])
            for index, path in enumerate(('extra', 'frontend/extra', 'frontend/input')):
                file = self.root / 'b' / path
                file.write_text('other')
                self.assertEqual(self.check(f'dirty{index}')['reason'], 'unknown-or-dirty')
                if path.endswith('input'):
                    file.write_text('hello')
                else:
                    file.unlink()
            self.assertEqual(build.call_count, 12)
            self.assertTrue(self.check('clean')['hit'])

    def test_racing_builders_and_corrupt_entries(self):
        with patch('reuse.build', side_effect=self.fake) as build:
            with concurrent.futures.ThreadPoolExecutor(2) as pool:
                rows = list(pool.map(lambda name: self.check('task-' + name, name), ('a', 'b')))
            self.assertEqual(build.call_count, 1)
            self.assertEqual(rows[0]['origin'], rows[1]['origin'])
            entry = self.state / rows[0]['key']
            (entry / 'dist/result').write_text('corrupt')
            repaired = self.check('repaired')
            self.assertEqual(repaired['reason'], 'invalid-entry')
            (self.state / (repaired['id'] + '.json')).unlink()
            self.assertEqual(self.check('lost')['reason'], 'invalid-entry')

    def test_untrusted_paths_and_failed_producer(self):
        with self.assertRaises(ValueError):
            self.check('a/output')
        with self.assertRaises(ValueError):
            self.check('b/output')
        with self.assertRaises(ValueError):
            reuse.run(self.root / 'b', self.root / 'a/state', self.root / 'out', 'a')
        self.assertFalse((self.root / 'a/state').exists())
        with patch('reuse.build', side_effect=RuntimeError('build failed')):
            with self.assertRaisesRegex(RuntimeError, 'build failed'):
                self.check('failed')
        self.assertEqual(list(self.state.glob('*.json')), [])
        with patch('reuse.build', side_effect=self.fake):
            self.assertFalse(self.check('retry')['hit'])
            with self.assertRaises(ValueError):
                self.check('clear', clear=True, online=True)
            self.assertTrue(self.check('warm')['hit'])

    def test_failed_or_changing_input_never_publishes(self):
        def drift(*args):
            self.fake(*args)
            (self.root / 'b/extra').touch()

        with patch('reuse.build', side_effect=drift):
            with self.assertRaisesRegex(RuntimeError, 'inputs changed'):
                self.check('drift')
        (self.root / 'b/extra').unlink()
        with patch('reuse.build', side_effect=self.fake):
            with self.assertRaisesRegex(RuntimeError, 'output differs'):
                self.check('wrong', expected='wrong')
            self.assertFalse(self.check('retry')['hit'])
