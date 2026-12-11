#!/usr/bin/env python3
"""Cargo runner: establish immutable in-process test environment before launch."""
from pathlib import Path
import sys
sys.dont_write_bytecode = True
from resources import resources, process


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


def main():
    with resources() as (active, diagnostic, env):
        for name in GIT_SELECTORS:
            env.pop(name, None)
        # Skip machine and user config, including any inherited hooksPath.
        env.update(GIT_CONFIG_GLOBAL='/dev/null', GIT_CONFIG_SYSTEM='/dev/null')
        # git init copies hooks from an inherited GIT_TEMPLATE_DIR into each
        # fixture and the first fixture commit executes them. Force an owned
        # empty template so inherited hooks can never run.
        template = Path(env['ANTISLOP_TEST_ROOT']) / 'git-template'
        template.mkdir(mode=0o700, exist_ok=True)
        env['GIT_TEMPLATE_DIR'] = str(template)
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
