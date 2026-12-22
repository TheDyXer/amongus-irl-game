"""Checks the deploy files without a network: exits 1 and lists what is wrong. Needs PyYAML."""
import re
import sys
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[1]
STAGES = ['node:22-bookworm-slim', 'rust:1-bookworm', 'debian:bookworm-slim']
APP = {
    'build': '.',
    'image': 'amongus-irl:local',
    'network_mode': 'host',
    'restart': 'unless-stopped',
    'env_file': '.env',
    'environment': {
        'AUI_RELAY_MODE': 'real',
        'AUI_DATA_DIR': '/app/data',
        'AUI_STATIC_DIR': '/app/static',
        'AUI_LAN_BIND': '0.0.0.0:8740',
        'AUI_PUBLIC_BIND': '127.0.0.1:8741',
        'AUI_VAPID_SUBJECT': '${AUI_VAPID_SUBJECT:-}',
    },
    'volumes': ['data:/app/data'],
    'security_opt': ['no-new-privileges:true'],
    'cap_drop': ['ALL'],
    'mem_limit': '256m',
    'logging': {'driver': 'json-file', 'options': {'max-size': '5m', 'max-file': '3'}},
}
# The only packages that the image gets.
CERTIFICATES = ('RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates '
                '&& rm -rf /var/lib/apt/lists/*')
FIREWALL_RULE = 'ufw allow from "$cidr" to any port 8740 proto tcp comment \'amongus-irl\''
HEALTH = ['CMD', '/app/aui-server', 'health']
ADDRESS = re.compile(r'(?<![\d.])\d{1,3}(?:\.\d{1,3}){3}(?![\d.])')
ALLOWED_ADDRESS = re.compile(r'(0\.0\.0\.0|127\.0\.0\.1|(192\.0\.2|198\.51\.100|203\.0\.113)\.\d+)')
HOST_NAME = re.compile(r'\b[a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,}\b', re.IGNORECASE)
# In two parts, because this file is checked as well.
FORBIDDEN_KEY = 'deploy' + '_dir'


def check_dockerfile(text):
    lines = [line.split() for line in text.splitlines() if line.strip()]
    stages = [words[1] for words in lines if words[0] == 'FROM']
    if stages != STAGES:
        yield f'the stages are {stages}, expected {STAGES}'
    user = None
    for words in lines:
        if words[0] == 'FROM':
            user = None
        elif words[0] == 'USER':
            user = words[1]
    if user != '10001:10001':
        yield f'the last stage runs as {user or "root"}, expected 10001:10001'
    before, _, last = text.rpartition('\nFROM ')
    packages = [line for line in last.splitlines() if 'apt' in line]
    if packages != [CERTIFICATES] or 'apt' in before:
        yield f'the packages of the last stage are {packages}, expected only {CERTIFICATES}'


def check_compose(text):
    compose = yaml.safe_load(text)
    if compose.get('name') != 'amongus-irl':
        yield 'the project name is not amongus-irl'
    app = compose.get('services', {}).get('app', {})
    for key, expected in APP.items():
        if app.get(key) != expected:
            yield f'{key} is {app.get(key)}, expected {expected}'
    for key in app.keys() - APP.keys() - {'healthcheck'}:
        yield f'{key} is not expected'
    if app.get('healthcheck', {}).get('test') != HEALTH:
        yield f'the health check is not {HEALTH}'
    for name in HOST_NAME.findall(text):
        yield f'host name {name}'


def check_build_script(text):
    if 'set -eu' not in text.splitlines():
        yield 'set -eu is missing'
    lines = [line.strip() for line in text.splitlines()]
    rules = [line for line in lines if 'ufw allow' in line and not line.startswith('#')]
    if rules != [FIREWALL_RULE]:
        yield f'the firewall rules are {rules}, expected only {FIREWALL_RULE}'
    if '8741' in text:
        yield 'port 8741 must stay closed'
    if not 0 <= text.find('docker cp ') < text.find('docker compose up '):
        yield 'the data must be copied (docker cp) before the new server starts'


def check_private(text):
    for address in ADDRESS.findall(text):
        if not ALLOWED_ADDRESS.fullmatch(address):
            yield f'address {address}'
    if FORBIDDEN_KEY in text:
        yield f'the key {FORBIDDEN_KEY}'


CHECKS = {'Dockerfile': check_dockerfile, 'compose.yaml': check_compose, 'deploy/build.sh': check_build_script}


def main():
    names = set(CHECKS) | {'.env.example'}
    names |= {path.relative_to(ROOT).as_posix() for path in (*ROOT.glob('deploy/*'), *ROOT.glob('scripts/*.py'))}
    problems = []
    for name in sorted(names):
        try:
            text = (ROOT / name).read_bytes().decode()
        except FileNotFoundError:
            problems.append(f'{name}: missing')
            continue
        if '\r' in text:
            problems.append(f'{name}: CR line endings')
        for check in (CHECKS.get(name), check_private):
            problems += [f'{name}: {problem}' for problem in (check(text) if check else ())]
    print('\n'.join(problems) or f'Deploy files OK: {", ".join(sorted(names))}')
    return 1 if problems else 0


if __name__ == '__main__':
    sys.exit(main())
