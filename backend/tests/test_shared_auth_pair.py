"""Fixação por artefato; os bytes fictícios nunca são carregados como uma DLL."""
import importlib.util
import json
from pathlib import Path

import pytest


def _pair(server):
    manifest = json.loads(server.with_suffix(".auth.json").read_bytes())
    return server.parent / manifest["library"], manifest["library_sha256"]


def _publisher():
    path = Path(__file__).resolve().parents[2] / "scripts/pin-auth-pair.py"
    spec = importlib.util.spec_from_file_location("pin_auth_pair_test", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.publish


def test_pair_uses_only_chosen_worktree_and_preserves_open_immutable_library(tmp_path):
    publish = _publisher()
    first, second = tmp_path / "first", tmp_path / "second"
    for directory in (first, second):
        directory.mkdir()
        (directory / "hangar-server.exe").write_bytes(directory.name.encode())
        (directory / "hangar_auth.dll").write_bytes(("library-" + directory.name).encode())
        publish(directory / "hangar-server.exe", directory / "hangar_auth.dll")
    library, digest = _pair(first / "hangar-server.exe")
    assert library.parent.name == digest and library.is_relative_to(first)
    with library.open("rb") as old:
        (first / "hangar_auth.dll").write_bytes(b"new-library")
        (first / "hangar-server.exe").write_bytes(b"new-server")
        publish(first / "hangar-server.exe", first / "hangar_auth.dll")
        new_library, new_digest = _pair(first / "hangar-server.exe")
        assert new_digest != digest and new_library != library
        assert old.read() == b"library-first" and library.read_bytes() == b"library-first"
    (first / "hangar-server.auth.json").unlink()
    with pytest.raises(FileNotFoundError):
        _pair(first / "hangar-server.exe")
    assert _pair(second / "hangar-server.exe")[0].is_relative_to(second)
