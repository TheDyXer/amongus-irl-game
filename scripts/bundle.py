"""The deploy bundle: what the image build needs, from the last commit only."""
import io
import subprocess
import tarfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PATHS = ['Cargo.toml', 'Cargo.lock', '.cargo', 'server', 'tools', 'frontend',
         'Dockerfile', 'compose.yaml', '.dockerignore', 'deploy']
SPEC = ['--', *PATHS, ':(exclude)server/tests', ':(exclude,glob)frontend/**/*.test.ts']


def git(*args):
    return subprocess.run(['git', *args], cwd=ROOT, check=True, capture_output=True, timeout=60).stdout


def build():
    """The .tar.gz as bytes, and its files as (name, size)."""
    data = git('archive', '--format=tar.gz', 'HEAD', *SPEC)
    with tarfile.open(fileobj=io.BytesIO(data)) as tar:
        return data, [(member.name, member.size) for member in tar if member.isfile()]


def uncommitted():
    """Changed or new files that belong in the bundle but are not in it, one per line."""
    return git('status', '--porcelain', *SPEC).decode().rstrip()
