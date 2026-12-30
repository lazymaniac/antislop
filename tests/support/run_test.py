#!/usr/bin/env python3
"""Cargo runner: establish immutable in-process test environment before launch."""
from pathlib import Path
import os
import shlex
import sys
import threading
sys.dont_write_bytecode = True
from resources import default_diagnostics, external, process, prune_diagnostics, resources


# Repository-local overrides from git rev-parse --local-env-vars, plus
# namespace and discovery selectors. Clear them before libtest starts so
# both in-process Core and fixture children resolve Git from their cwd.
GIT_SELECTORS = (
    'GIT_ALTERNATE_OBJECT_DIRECTORIES', 'GIT_OBJECT_DIRECTORY',
    'GIT_DIR', 'GIT_WORK_TREE', 'GIT_IMPLICIT_WORK_TREE', 'GIT_COMMON_DIR',
    'GIT_GRAFT_FILE', 'GIT_INDEX_FILE', 'GIT_SHALLOW_FILE', 'GIT_NAMESPACE',
    'GIT_NO_REPLACE_OBJECTS', 'GIT_REPLACE_REF_BASE', 'GIT_PREFIX',
    'GIT_CEILING_DIRECTORIES', 'GIT_DISCOVERY_ACROSS_FILESYSTEM',
    'GIT_CONFIG', 'GIT_CONFIG_PARAMETERS', 'GIT_CONFIG_COUNT',
)


# Agent CLIs a developer machine may have installed. A test that forgets its
# fixture would start the real one, spend its quota and leave it running.
AGENTS = ('agy', 'claude', 'codex', 'gemini', 'omlx', 'opencode', 'pi')
# These tests are run by hand, and some of them need the real CLIs.
BY_HAND = ('--ignored', '--include-ignored')


def hide_agents(env, diagnostic):
    """Shadow the installed agent CLIs with ones that only report their use."""
    directory = Path(env['ANTISLOP_TEST_ROOT']) / 'no-agents'
    directory.mkdir(mode=0o700)
    for name in AGENTS:
        stub = directory / name
        stub.write_text(f'#!/bin/sh\necho "$0 $*" >> {shlex.quote(str(diagnostic / "agents.log"))}\n'
                        f'echo "{name} is not available in tests; use a fixture CLI" >&2\nexit 127\n')
        stub.chmod(0o700)
    env['PATH'] = os.pathsep.join(filter(None, [str(directory), env.get('PATH')]))


def main():
    # Whoever names another directory decides how long its runs stay.
    if 'ANTISLOP_TEST_DIAGNOSTICS' not in os.environ:
        # Beside the tests: a large backlog takes minutes and must not delay them.
        root = external(default_diagnostics(), strict=False)
        threading.Thread(target=prune_diagnostics, args=(root,), daemon=True).start()
    with resources() as (active, diagnostic, env):
        for name in GIT_SELECTORS:
            env.pop(name, None)
        # Skip machine and user config, including any inherited hooksPath.
        # Git finds no author by itself on every machine, and names the first
        # branch `master` on some.
        config = Path(env['ANTISLOP_TEST_ROOT']) / 'gitconfig'
        config.write_text('[user]\n\tname = Antislop Test\n'
                          '\temail = antislop-test@example.invalid\n'
                          '[init]\n\tdefaultBranch = main\n')
        env.update(GIT_CONFIG_GLOBAL=str(config), GIT_CONFIG_SYSTEM='/dev/null')
        # git init copies hooks from an inherited GIT_TEMPLATE_DIR into each
        # fixture and the first fixture commit executes them. Force an owned
        # empty template so inherited hooks can never run.
        template = Path(env['ANTISLOP_TEST_ROOT']) / 'git-template'
        template.mkdir(mode=0o700, exist_ok=True)
        env['GIT_TEMPLATE_DIR'] = str(template)
        if not any(argument in BY_HAND for argument in sys.argv[2:]):
            hide_agents(env, diagnostic)
        print(f'test diagnostics: {diagnostic}', file=sys.stderr, flush=True)
        external_cwd = env.pop('ANTISLOP_TEST_EXTERNAL_CWD', None)
        if external_cwd not in (None, '1'):
            raise ValueError('ANTISLOP_TEST_EXTERNAL_CWD accepts only 1 or unset')
        cwd = active if external_cwd == '1' else None
        with (diagnostic / 'command.log').open('w') as record:
            record.write(repr(sys.argv[1:]) + f'\ncwd={cwd or Path.cwd()}\n')
        with (diagnostic / 'output.log').open('wb') as log:
            with process(sys.argv[1:], env=env, cwd=cwd, stdout=-1, stderr=-2) as child:
                while chunk := child.stdout.read1(65536):
                    log.write(chunk)
                    log.flush()
                    sys.stdout.buffer.write(chunk)
                    sys.stdout.buffer.flush()
                status = child.wait()
        with (diagnostic / 'command.log').open('a') as record:
            record.write(f'exit={status}\n')
        return status if status >= 0 else 128 - status


if __name__ == '__main__':
    sys.exit(main())
