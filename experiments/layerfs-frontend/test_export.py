from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

from export import export


class ExportTest(TestCase):
    def test_only_pinned_blobs(self):
        with TemporaryDirectory() as temp, patch('export.subprocess.check_output') as git:
            root = Path(temp)
            git.side_effect = [b'parent', b'160000 commit pin\tweb\0', b'pin',
                               b'100644 blob a\tpackage.json\0'
                               b'100644 blob b\tpackage-lock.json\0', b'{}', b'{}']
            export(root, 'web', root/'out', ['package.json', 'package-lock.json'])
            self.assertEqual((root/'out/package.json').read_bytes(), b'{}')
            self.assertIn('pin', git.call_args_list[3].args[0])

    def test_refuse_mismatch_or_unsafe_input(self):
        with TemporaryDirectory() as temp, patch('export.subprocess.check_output') as git:
            root = Path(temp)
            for i, (head, row) in enumerate([
                    (b'wrong', b''), (b'pin', b'100644 blob a\t.env.local\0'),
                    (b'pin', b'120000 blob a\tlink\0')]):
                git.side_effect = [b'parent', b'160000 commit pin\tweb\0', head, row]
                with self.assertRaises(ValueError):
                    export(root, 'web', root/str(i), ['web'])
