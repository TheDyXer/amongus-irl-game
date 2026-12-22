"""Builds the game on the home server and starts it. Needs paramiko.

  python scripts/deploy.py             # upload the last commit and .env, build, start
  python scripts/deploy.py --check     # log in and run `hostname` only
  python scripts/deploy.py --dry-run   # list the bundle, no connection

The login is a private JSON file: {"host", "port", "user", "password"}. The server's host key must
already be in ~/.ssh/known_hosts. Everything lands in ~/amongus-irl on the server.
"""
import argparse
import io
import ipaddress
import json
import re
import shlex
import sys
import time
import urllib.request
from contextlib import contextmanager
from pathlib import Path

import bundle

ACCESS_FILE = bundle.ROOT / '.runtime' / 'server-access.json'
ENV_FILE = bundle.ROOT / '.env'
BUNDLE_NAME = 'deploy-bundle.tar.gz'
BUILD_LIMIT = 15 * 60
EXAMPLE_RANGES = [ipaddress.IPv4Network(f'{start}.0/24') for start in ('192.0.2', '198.51.100', '203.0.113')]


def refuse(why):
    sys.exit(f'Refusing: {why} No connection was made.')


def load_access(path):
    try:
        data = json.loads(path.read_text(encoding='utf-8-sig'))
        access = {'hostname': data['host'], 'port': int(data.get('port', 22)),
                  'username': data['user'], 'password': data['password']}
    except FileNotFoundError:
        refuse(f'the access file {path} is missing.')
    except (OSError, ValueError, KeyError, TypeError, AttributeError) as error:
        refuse(f'the access file {path} is not valid ({type(error).__name__}).')
    if not all(isinstance(access[key], str) and access[key] for key in ('hostname', 'username', 'password')):
        refuse(f'the access file {path} needs host, user and password as text.')
    return access


def load_env(path):
    """The file's bytes, after a check that the build on the server will accept its LAN range."""
    try:
        data = path.read_bytes()
        lines = data.decode().splitlines()
    except FileNotFoundError:
        refuse(f'{path} is missing; copy .env.example and fill it in.')
    except UnicodeDecodeError:
        refuse(f'{path} is not UTF-8 text; save it as UTF-8.')
    prefix = 'AUI_LAN_CIDR='
    values = [line.removeprefix(prefix).strip('"\'') for line in lines if line.startswith(prefix)]
    try:
        # As build.sh and the game server read it: host bits are fine, a netmask is not.
        if not re.fullmatch(r'[0-9.]+/[0-9]{1,2}', values[-1]):
            raise ValueError
        lan = ipaddress.IPv4Interface(values[-1]).network
    except (IndexError, ValueError):
        refuse(f'{path} needs AUI_LAN_CIDR as address/prefix, see .env.example.')
    if any(lan.subnet_of(example) for example in EXAMPLE_RANGES):
        refuse(f'AUI_LAN_CIDR in {path} is an example range; put in your real home network.')
    return data


@contextmanager
def session(access):
    import paramiko  # here, so that a dry run works without it

    client = paramiko.SSHClient()
    try:
        client.load_system_host_keys(str(Path.home() / '.ssh' / 'known_hosts'))
        client.set_missing_host_key_policy(paramiko.RejectPolicy())
        client.connect(**access, allow_agent=False, look_for_keys=False, timeout=10)
        yield client
    except (paramiko.SSHException, OSError) as error:
        sys.exit(f'The connection failed: {type(error).__name__}: {error}')
    finally:
        client.close()


def run(client, command, password=None):
    stdin, stdout, stderr = client.exec_command(command, timeout=60)
    if password is not None:
        stdin.write(password + '\n')
        stdin.flush()
    # Otherwise sudo waits for a second try after a wrong password.
    stdin.channel.shutdown_write()
    output, errors = stdout.read().decode(), stderr.read().decode()
    if stdout.channel.recv_exit_status() != 0:
        sys.exit(f'The server refused: {errors.strip() or "no reason given"}')
    return output


def follow_build(client, folder):
    """Prints the build log as it grows; true when the build went well."""
    seen = 0
    deadline = time.monotonic() + BUILD_LIMIT
    with client.open_sftp() as sftp:
        sftp.get_channel().settimeout(60)
        while time.monotonic() < deadline:
            time.sleep(2)
            # The state before the log, so that the last lines are not lost.
            try:
                with sftp.open(f'{folder}/.runtime-build-status.json') as file:
                    state = json.loads(file.read())['state']
            except (FileNotFoundError, ValueError):
                state = 'starting'
            with sftp.open(f'{folder}/.runtime-build.log') as file:
                file.seek(seen)
                new = file.read()
            seen += len(new)
            sys.stdout.buffer.write(new)
            sys.stdout.buffer.flush()
            if state in ('done', 'failed'):
                return state == 'done'
    sys.exit(f'No result after {BUILD_LIMIT // 60} minutes. The build may still run: '
             'see ~/amongus-irl/.runtime-build.log on the server.')


def deploy(access, env):
    changes = bundle.uncommitted()
    if changes:
        refuse(f'these files are not committed, and only commits are deployed:\n{changes}\n')
    data, files = bundle.build()
    print(f'Bundle: {len(files)} files, {len(data):,} bytes', flush=True)
    with session(access) as client:
        home = run(client, 'printf %s "$HOME"')
        if not home.startswith('/'):
            sys.exit('The server did not name a home folder.')
        folder = f'{home}/amongus-irl'
        go = f'cd {shlex.quote(folder)}'
        run(client, f'mkdir -p {shlex.quote(folder)} && {go} && '
                    '{ flock -n .runtime-build.lock true || { echo "a build is already running" >&2; exit 1; }; }')
        with client.open_sftp() as sftp:
            for name, content in ((BUNDLE_NAME, data), ('.env', env)):
                with sftp.open(f'{folder}/{name}', 'wb') as file:
                    file.chmod(0o600)  # before the content, so that nobody else can read it
                    file.write(content)
        # The old source goes first: a file deleted in the repo must not stay in the build. The log
        # will hold the setup token, so it is made here, for this login only. The source must be readable
        # for all, because the image keeps its modes and the game runs as another user.
        run(client, f'{go} && rm -rf {" ".join(bundle.PATHS)} .runtime-build-status.json .runtime-build.log '
                    f'&& umask 022 && tar -xzf {BUNDLE_NAME} && rm {BUNDLE_NAME} && umask 077 && : > .runtime-build.log')
        # In the background, so that a lost connection does not stop the build.
        build = 'nohup sh deploy/build.sh > .runtime-build.log 2>&1 < /dev/null &'
        run(client, f"{go} && sudo -S -p '' sh -c {shlex.quote(build)}", access['password'])
        if not follow_build(client, folder):
            sys.exit('The build failed, see the log above.')
    url = f'http://{access["hostname"]}:8740/api/health'
    try:
        with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(url, timeout=10) as response:
            print(f'{url}: {response.read().decode()}')
    except OSError as error:
        sys.exit(f'The game runs on the server, but {url} does not answer here: {error}')


def dry_run():
    data, files = bundle.build()
    for name, size in files:
        print(f'{size:>9,}  {name}')
    print(f'{len(files)} files, {sum(size for _, size in files):,} bytes, {len(data):,} compressed')
    changes = bundle.uncommitted()
    if changes:
        print(f'Not committed, so not in the bundle (a deploy would refuse):\n{changes}')
    print('Dry run: no connection was made.')


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--access', type=Path, default=ACCESS_FILE, help='the private access file')
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument('--dry-run', action='store_true')
    mode.add_argument('--check', action='store_true')
    args = parser.parse_args(argv)
    if args.dry_run:
        return dry_run()
    access = load_access(args.access)
    if args.check:
        with session(access) as client:
            print(run(client, 'hostname').strip())
        return
    deploy(access, load_env(ENV_FILE))


if __name__ == '__main__':
    main()
