"""Reject unapproved image metadata before any fixture container is launched."""
from pathlib import Path
import importlib.util
import json
import tempfile
import unittest
from unittest.mock import patch

path=Path(__file__).resolve().parents[1]/'examples/database/postgres_fixture.py'
spec=importlib.util.spec_from_file_location('owned_postgres_fixture',path)
fixture=importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixture)


class ImageAdmission(unittest.TestCase):
    def refused_before_create(self,metadata):
        with tempfile.TemporaryDirectory() as directory:
            target=Path(directory)/'new-fixture'
            with patch.object(fixture,'docker',side_effect=['linux',json.dumps(metadata)]),patch.object(fixture.subprocess,'run') as launch:
                with self.assertRaises(ValueError):fixture.create(target)
                launch.assert_not_called()
                self.assertFalse((target/'ownership.json').exists())

    def test_other_digest_cannot_be_admitted_by_image_id(self):
        self.refused_before_create({'RepoDigests':['postgres@sha256:'+'a'*64],'Id':'sha256:'+'b'*64})

    def test_missing_digest_refuses_before_container_creation(self):
        self.refused_before_create({'RepoDigests':None,'Id':'sha256:'+'b'*64})

    def test_digest_text_cannot_replace_an_exact_digest_list(self):
        self.refused_before_create({'RepoDigests':fixture.IMAGE+'-other','Id':'sha256:'+'b'*64})

    def test_expected_digest_does_not_allow_an_invalid_execution_identity(self):
        self.refused_before_create({'RepoDigests':[fixture.IMAGE],'Id':'--privileged'})


if __name__=='__main__':unittest.main()
