"""python -m unittest discover scripts   (no connection)"""
import contextlib
import io
import json
import re
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import bundle
import check_deploy
import deploy

# In parts, because this file is checked for addresses as well.
LAN = 'AUI_LAN_CIDR=10' + '.0.0.'
LOGIN = {'host': 'server.game.example', 'user': 'someone', 'password': 'not-a-real-one'}
# Written out, so that a change of bundle.PATHS shows up here.
TOP_LEVEL = {'Cargo.toml', 'Cargo.lock', '.cargo', 'server', 'tools', 'frontend',
             'Dockerfile', 'compose.yaml', '.dockerignore', 'deploy'}


class Deploy(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.access = Path(folder.name) / 'access.json'
        self.env = Path(folder.name) / '.env'
        self.session = mock.Mock(side_effect=AssertionError('tried to connect'))
        for name, value in (('ENV_FILE', self.env), ('session', self.session)):
            patch = mock.patch.object(deploy, name, value)
            patch.start()
            self.addCleanup(patch.stop)

    def refusal(self, *flags):
        with self.assertRaises(SystemExit) as stopped:
            deploy.main(['--access', str(self.access), *flags])
        # A text makes the exit code 1.
        self.assertRegex(stopped.exception.code, '^Refusing: ')
        self.assertNotIn(LOGIN['password'], stopped.exception.code)
        self.session.assert_not_called()
        return stopped.exception.code

    def test_access_file(self):
        self.env.write_text(f'{LAN}0/24\n')
        self.assertIn('is missing', self.refusal())
        self.assertIn('is missing', self.refusal('--check'))
        for content in ('{', '[]', '{}', json.dumps(LOGIN | {'password': ''}), json.dumps(LOGIN | {'port': 'x'})):
            self.access.write_text(content)
            self.assertIn('access file', self.refusal())

    def test_env_file(self):
        self.access.write_text(json.dumps(LOGIN))
        self.assertIn('.env is missing', self.refusal())
        for content in ('', f'#{LAN}0/24', 'AUI_LAN_CIDR=', 'AUI_LAN_CIDR=any', f'{LAN}1', f'{LAN}0/255.255' + '.255.0',
                        f'{LAN}0/33', f'{LAN}0/024', f'{LAN}0/', f'{LAN}256/24', f'{LAN}0/24 # home',
                        f'{LAN}0/24\nAUI_LAN_CIDR='):
            with self.subTest(content):
                self.env.write_text(content)
                self.assertIn('needs AUI_LAN_CIDR', self.refusal())
        for content in (f'{LAN}5/24', f'{LAN}0/8', 'AUI_LAN_CIDR="' + LAN.split('=')[1] + '0/24"\r\n'):
            with self.subTest(content):
                self.env.write_bytes(content.encode())
                self.assertEqual(deploy.load_env(self.env), content.encode())

    def test_env_file_with_an_example_range(self):
        self.access.write_text(json.dumps(LOGIN))
        self.env.write_bytes((bundle.ROOT / '.env.example').read_bytes())
        self.assertIn('real home network', self.refusal())
        for cidr in ('192.0.2.5/32', '198.51.100.0/24', '203.0.113.0/25'):
            self.env.write_text(f'AUI_LAN_CIDR={cidr}\n')
            self.assertIn('real home network', self.refusal())

    def test_env_file_not_utf8(self):
        self.access.write_text(json.dumps(LOGIN))
        self.env.write_text(f'{LAN}0/24\n', encoding='utf-16')
        self.assertIn('UTF-8', self.refusal())

    def test_uncommitted_change(self):
        self.access.write_text(json.dumps(LOGIN))
        self.env.write_text(f'{LAN}0/24\n')
        with mock.patch.object(bundle, 'uncommitted', return_value=' M Dockerfile'):
            self.assertIn('not committed', self.refusal())

    def test_dry_run_and_bundle(self):
        with contextlib.redirect_stdout(io.StringIO()) as output:
            deploy.main(['--access', str(self.access), '--dry-run'])
        self.session.assert_not_called()
        names = [name for name, _ in bundle.build()[1]]
        for name in names:
            self.assertIn(f'  {name}\n', output.getvalue())
            self.assertIn(name.split('/')[0], TOP_LEVEL)
            self.assertFalse(name.startswith('server/tests/') or name.endswith('.test.ts'), name)
        for name in ('Dockerfile', 'compose.yaml', 'deploy/build.sh', 'Cargo.lock', 'frontend/package-lock.json',
                     'server/src/main.rs'):
            self.assertIn(name, names)


class CheckDeploy(unittest.TestCase):
    def test_every_setting_counts(self):
        text = (bundle.ROOT / 'compose.yaml').read_text()
        self.assertEqual(list(check_deploy.check_compose(text)), [])
        required = 'name: a|build:|image:|network_mode|restart|env_file|AUI_|- data:/|no-new|cap_drop|mem_limit|test:|driver|options'
        lines = text.splitlines()
        removed = [index for index, line in enumerate(lines) if re.search(required, line)]
        self.assertEqual(len(removed), 19)
        for index in removed:
            changed = '\n'.join(lines[:index] + lines[index + 1:])
            self.assertTrue(list(check_deploy.check_compose(changed)), lines[index])
        self.assertTrue(list(check_deploy.check_compose(text + '# game.example\n')))

    def test_no_extra_setting(self):
        text = (bundle.ROOT / 'compose.yaml').read_text()
        for extra in ('privileged: true', 'cap_add: [ALL]'):
            changed = text.replace('    network_mode:', f'    {extra}\n    network_mode:')
            self.assertTrue(list(check_deploy.check_compose(changed)), extra)

    def test_firewall_rule(self):
        text = (bundle.ROOT / 'deploy' / 'build.sh').read_text()
        self.assertEqual(list(check_deploy.check_build_script(text)), [])
        for old, new in (('from "$cidr"', 'from any'), ('  ufw allow', '  # ufw allow'),
                         ('  ufw allow', '  ufw allow 22\n  ufw allow')):
            self.assertIn(old, text)
            self.assertTrue(list(check_deploy.check_build_script(text.replace(old, new))), new)

    def test_data_copy_comes_before_the_start(self):
        text = (bundle.ROOT / 'deploy' / 'build.sh').read_text()
        self.assertEqual(list(check_deploy.check_build_script(text)), [])
        self.assertTrue(list(check_deploy.check_build_script(text.replace('docker cp ', 'true '))), 'no copy')
        start = next(line for line in text.splitlines() if line.startswith('docker compose up '))
        early = text.replace(start + '\n', '', 1).replace('docker compose build\n', f'docker compose build\n{start}\n', 1)
        self.assertTrue(list(check_deploy.check_build_script(early)), 'started before the copy')

    def test_dockerfile(self):
        text = (bundle.ROOT / 'Dockerfile').read_text()
        self.assertEqual(list(check_deploy.check_dockerfile(text)), [])
        packages = check_deploy.CERTIFICATES
        for old, new in (('USER 10001:10001', ''), ('USER 10001:10001', 'USER root'), ('FROM rust', 'FROM python'),
                         (packages, ''), (' ca-certificates ', ' ca-certificates curl '),
                         (packages, f'{packages}\nRUN apt-get install -y curl'),
                         ('RUN npm ci', 'RUN apt-get update\nRUN npm ci')):
            self.assertIn(old, text)
            self.assertTrue(list(check_deploy.check_dockerfile(text.replace(old, new))), new)

    def test_private(self):
        self.assertEqual(list(check_deploy.check_private('0.0.0.0:8740 127.0.0.1 192.0.2.0/24 198.51.100.7')), [])
        # Built here, because this file is checked as well.
        for start in ('10', '192'):
            self.assertTrue(list(check_deploy.check_private(f'http://{start}' + '.168.1.9:80')))
        self.assertTrue(list(check_deploy.check_private(check_deploy.FORBIDDEN_KEY)))


if __name__ == '__main__':
    unittest.main()
